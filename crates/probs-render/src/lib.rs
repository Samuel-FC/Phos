//! GPU compositor for every ProBS canvas.
//!
//! Owns the wgpu queue on the render thread. Each frame it loads the latest
//! `Arc<Snapshot>` from `probs-core` lock-free, composites the layers of every
//! canvas that is due (transforms, crop, opacity, text, transitions) and hands
//! the program texture to the display surface or the readback ring for
//! DeckLink and NDI. It must never wait on the UI thread.
//!
//! - [`compositor`]: layers onto canvases (M2-01).
//! - [`text`]: styled text rasterised with system fonts (M2-04, M3-04).
//!   Timers, the clock and stage messages are text too (M3-02/03), and a
//!   stage message crossfades when it changes (M3-05).
//! - [`Renderer`]: a scene or a screen's program (with its transition and
//!   panic state) as layers.
//!
//! Design: `docs/ARCHITECTURE.md` §6.

pub mod compositor;
pub mod text;
pub mod thread;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use probs_core::clock;
use probs_core::ids::{SceneId, SourceId};
use probs_core::live::{LiveState, Panic, ScreenLive, slide_index};
use probs_core::model::{BlendMode, Project, SceneItem, Screen, SourceKind, TransitionKind};
use probs_core::props::{PropValue, PropertyBag, keys};
use probs_core::timers::{self, ClockFormat, TimerFormat};

pub use compositor::{Blend, CANVAS_FORMAT, Compositor, Content, Layer, TexId, linear};
use text::{TextRenderer, TextStyle};

/// The files of a slideshow: its folder's listing, or its own list.
pub fn slide_files<'a>(
    folder: Option<&Path>,
    files: &'a [PathBuf],
    folders: &'a HashMap<PathBuf, Arc<Vec<PathBuf>>>,
) -> &'a [PathBuf] {
    match folder {
        Some(folder) => folders.get(folder).map_or(&[], |f| f.as_slice()),
        None => files,
    }
}

fn blend(mode: BlendMode) -> Blend {
    match mode {
        BlendMode::Normal => Blend::Normal,
        BlendMode::Add => Blend::Add,
        BlendMode::Multiply => Blend::Multiply,
        BlendMode::Screen => Blend::Screen,
    }
}

/// Opaque black, the background of every canvas.
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
/// Text textures not used for this many frames are freed.
const TEXT_TTL: u64 = 300;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TextKey {
    text: String,
    style: TextStyle,
    width: u32,
    height: u32,
}

/// System fonts take a moment to load, so they load on their own thread and
/// text appears once they are ready; drawing never waits for them.
enum Fonts {
    Loading(Receiver<TextRenderer>),
    Ready(Box<TextRenderer>),
    Failed,
}

/// Turns ProBS scenes into pixels.
pub struct Renderer {
    pub compositor: Compositor,
    fonts: Fonts,
    texts: HashMap<TextKey, (TexId, u64)>,
    images: HashMap<PathBuf, TexId>,
    /// Two scene buffers per canvas size, for transitions.
    scratch: HashMap<[u32; 2], [TexId; 2]>,
    frame: u64,
    /// The current frame of each playing video source.
    videos: HashMap<SourceId, TexId>,
    /// The images of each slideshow folder, in show order.
    slide_folders: HashMap<PathBuf, Arc<Vec<PathBuf>>>,
    /// What is live (slideshows, timers, the stage message), and the time
    /// the frame is drawn for: [`clock::now_ms`] and the local time of day.
    live: LiveState,
    now_ms: u64,
    wall_ms: u64,
    /// The last slide each slideshow showed, kept up while the next one
    /// still loads.
    shown_slides: HashMap<SourceId, PathBuf>,
    /// When what was drawn since [`Renderer::begin_draw`] changes by itself
    /// next (a slide change or a dissolve); `u64::MAX`: never.
    wake_ms: u64,
}

/// How many slides ahead of the current one are decoded in advance.
const SLIDES_AHEAD: i64 = 2;

impl Renderer {
    /// A renderer. System fonts start loading in the background.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("probs-fonts".into())
            .spawn(move || {
                let _ = tx.send(TextRenderer::new());
            });
        Self {
            compositor: Compositor::new(device, queue),
            fonts: match spawned {
                Ok(_) => Fonts::Loading(rx),
                Err(_) => Fonts::Failed,
            },
            texts: HashMap::new(),
            images: HashMap::new(),
            scratch: HashMap::new(),
            frame: 0,
            videos: HashMap::new(),
            slide_folders: HashMap::new(),
            live: LiveState::default(),
            now_ms: 0,
            wall_ms: 0,
            shown_slides: HashMap::new(),
            wake_ms: u64::MAX,
        }
    }

    /// Shows a new frame of a video source (sRGB BGRA rows).
    pub fn set_video_frame(&mut self, source: SourceId, width: u32, height: u32, bgra: &[u8]) {
        let id = match self.videos.get(&source) {
            Some(id) => self.compositor.update_video(*id, width, height, bgra),
            None => self.compositor.video_from_bgra(width, height, bgra),
        };
        self.videos.insert(source, id);
    }

    /// The video is no longer played: its frame goes.
    pub fn remove_video(&mut self, source: SourceId) {
        if let Some(id) = self.videos.remove(&source) {
            self.compositor.remove(id);
        }
    }

    /// Sets the listing of a slideshow folder.
    pub fn set_slide_folder(&mut self, folder: PathBuf, files: Arc<Vec<PathBuf>>) {
        self.slide_folders.insert(folder, files);
    }

    /// The time and live state the next draws are for.
    pub fn set_live(&mut self, now_ms: u64, live: &LiveState) {
        self.set_live_at(now_ms, clock::wall_ms(), live);
    }

    /// [`Renderer::set_live`] at a given local time of day (tests).
    pub fn set_live_at(&mut self, now_ms: u64, wall_ms: u64, live: &LiveState) {
        self.now_ms = now_ms;
        self.wall_ms = wall_ms;
        if self.live != *live {
            self.live = live.clone();
        }
    }

    /// Asks for a redraw at `at_ms` ([`clock::now_ms`] time).
    fn wake_at(&mut self, at_ms: u64) {
        self.wake_ms = self.wake_ms.min(at_ms);
    }

    /// Starts tracking when the next draw changes by itself.
    pub fn begin_draw(&mut self) {
        self.wake_ms = u64::MAX;
    }

    /// When what was drawn since [`Renderer::begin_draw`] changes by itself
    /// (`u64::MAX`: never).
    pub fn wake_ms(&self) -> u64 {
        self.wake_ms
    }

    /// The image files a project needs now: its images, and for each
    /// slideshow the slides around the one shown (the previous, for the
    /// dissolve, and the next ones, decoded before they are due).
    pub fn wanted_images(
        project: &Project,
        live: &LiveState,
        folders: &HashMap<PathBuf, Arc<Vec<PathBuf>>>,
        now_ms: u64,
    ) -> BTreeSet<PathBuf> {
        let mut wanted: BTreeSet<PathBuf> = Self::image_paths(project).into_iter().collect();
        for source in project.sources.values() {
            let SourceKind::Slideshow {
                folder,
                files,
                interval_ms,
                fade_ms,
            } = &source.kind
            else {
                continue;
            };
            let files = slide_files(folder.as_deref(), files, folders);
            let pos = live.slideshow(source.id).at(now_ms, *interval_ms, *fade_ms);
            let around = (pos.current - 1..=pos.current + SLIDES_AHEAD).chain(pos.previous);
            for n in around {
                if let Some(i) = slide_index(n, files.len()) {
                    wanted.insert(files[i].clone());
                }
            }
        }
        wanted
    }

    /// The folders of the project's slideshows.
    pub fn slide_folders(project: &Project) -> BTreeSet<PathBuf> {
        project
            .sources
            .values()
            .filter_map(|s| match &s.kind {
                SourceKind::Slideshow {
                    folder: Some(folder),
                    ..
                } => Some(folder.clone()),
                _ => None,
            })
            .collect()
    }

    /// Whether the system fonts are loaded. Returns `true` once they are, so
    /// the caller can redraw the text that was skipped until then.
    pub fn poll_fonts(&mut self) -> bool {
        if let Fonts::Loading(rx) = &self.fonts {
            match rx.try_recv() {
                Ok(text) => self.fonts = Fonts::Ready(Box::new(text)),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.fonts = Fonts::Failed,
            }
        }
        matches!(self.fonts, Fonts::Ready(_))
    }

    /// Waits until the system fonts are loaded (tests, thumbnails).
    /// Whether system fonts are loaded and there is at least one.
    pub fn has_fonts(&self) -> bool {
        matches!(&self.fonts, Fonts::Ready(r) if r.has_fonts())
    }

    pub fn wait_for_fonts(&mut self) {
        if let Fonts::Loading(rx) = &self.fonts {
            self.fonts = match rx.recv() {
                Ok(text) => Fonts::Ready(Box::new(text)),
                Err(_) => Fonts::Failed,
            };
        }
    }

    /// Sets (or replaces) the decoded pixels of an image file.
    pub fn set_image(&mut self, path: &Path, width: u32, height: u32, rgba: &[u8]) {
        let id = match self.images.get(path) {
            Some(id) => self.compositor.update_image(*id, width, height, rgba),
            None => self.compositor.image_from_rgba(width, height, rgba),
        };
        self.images.insert(path.to_path_buf(), id);
    }

    pub fn remove_image(&mut self, path: &Path) {
        if let Some(id) = self.images.remove(path) {
            self.compositor.remove(id);
        }
    }

    pub fn has_image(&self, path: &Path) -> bool {
        self.images.contains_key(path)
    }

    /// Draws one scene of a screen into `target` (a render target of the
    /// screen's canvas size). `None` draws black.
    pub fn render_scene(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: TexId,
        project: &Project,
        screen: &Screen,
        scene: Option<SceneId>,
    ) {
        let layers = self.scene_layers(project, screen, scene);
        self.compositor.draw_into(encoder, target, BLACK, &layers);
    }

    /// Draws what a screen shows on air at `now_ms`: its program, mid-
    /// transition if one runs, or black/the logo while a panic is active.
    pub fn render_program(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: TexId,
        project: &Project,
        screen: &Screen,
        live: &ScreenLive,
        now_ms: u64,
    ) {
        if let Some(panic) = live.panic {
            let layers = match panic {
                Panic::Black => Vec::new(),
                Panic::Logo => self.logo_layers(project, screen),
            };
            self.compositor.draw_into(encoder, target, BLACK, &layers);
            return;
        }
        let transition = live
            .transition
            .filter(|t| t.progress(now_ms) < 1.0 && t.spec.kind != TransitionKind::Cut);
        let Some(transition) = transition else {
            self.render_scene(encoder, target, project, screen, live.program);
            return;
        };
        let p = transition.progress(now_ms);
        let size = [screen.canvas.width, screen.canvas.height];
        let [a, b] = self.scratch(size);
        let canvas = [0.0, 0.0, size[0] as f32, size[1] as f32];
        let layers = match transition.spec.kind {
            TransitionKind::Dip => {
                let (scene, opacity) = if p < 0.5 {
                    (transition.from, 1.0 - 2.0 * p)
                } else {
                    (live.program, 2.0 * p - 1.0)
                };
                self.render_scene(encoder, a, project, screen, scene);
                let c = transition.spec.color;
                vec![
                    Layer::solid(canvas, [c.r, c.g, c.b, 255]),
                    Layer {
                        opacity,
                        ..Layer::texture(a, canvas)
                    },
                ]
            }
            // Fade (Cut was handled above): an exact crossfade by adding
            // both scenes, each opaque on black, weighted by progress.
            _ => {
                self.render_scene(encoder, a, project, screen, transition.from);
                self.render_scene(encoder, b, project, screen, live.program);
                vec![
                    Layer {
                        opacity: 1.0 - p,
                        blend: Blend::Add,
                        ..Layer::texture(a, canvas)
                    },
                    Layer {
                        opacity: p,
                        blend: Blend::Add,
                        ..Layer::texture(b, canvas)
                    },
                ]
            }
        };
        self.compositor
            .draw_into(encoder, target, [0.0, 0.0, 0.0, 1.0], &layers);
    }

    /// Call once per frame after rendering: frees text no longer shown.
    pub fn end_frame(&mut self) {
        self.frame += 1;
        let frame = self.frame;
        let stale: Vec<TextKey> = self
            .texts
            .iter()
            .filter(|(_, (_, used))| frame.saturating_sub(*used) > TEXT_TTL)
            .map(|(k, _)| k.clone())
            .collect();
        for key in stale {
            if let Some((id, _)) = self.texts.remove(&key) {
                self.compositor.remove(id);
            }
        }
    }

    /// The image files the given project shows, for the media loader.
    pub fn image_paths(project: &Project) -> Vec<PathBuf> {
        project
            .sources
            .values()
            .filter_map(|s| match &s.kind {
                SourceKind::Image { path } => Some(path.clone()),
                _ => None,
            })
            .collect()
    }

    fn scratch(&mut self, size: [u32; 2]) -> [TexId; 2] {
        if let Some(ids) = self.scratch.get(&size) {
            return *ids;
        }
        let ids = [
            self.compositor.render_target(size[0], size[1]),
            self.compositor.render_target(size[0], size[1]),
        ];
        self.scratch.insert(size, ids);
        ids
    }

    fn logo_layers(&mut self, project: &Project, screen: &Screen) -> Vec<Layer> {
        let Some(SourceKind::Image { path }) = screen
            .logo
            .and_then(|id| project.sources.get(&id))
            .map(|s| &s.kind)
        else {
            return Vec::new();
        };
        let Some(id) = self.images.get(path).copied() else {
            return Vec::new();
        };
        let Some([w, h]) = self.compositor.size(id) else {
            return Vec::new();
        };
        // Fit inside the canvas, centred.
        let (cw, ch) = (screen.canvas.width as f32, screen.canvas.height as f32);
        let scale = (cw / w as f32).min(ch / h as f32);
        let (lw, lh) = (w as f32 * scale, h as f32 * scale);
        vec![Layer::texture(
            id,
            [(cw - lw) / 2.0, (ch - lh) / 2.0, lw, lh],
        )]
    }

    /// The layers of a scene on a screen, bottom first.
    pub fn scene_layers(
        &mut self,
        project: &Project,
        screen: &Screen,
        scene: Option<SceneId>,
    ) -> Vec<Layer> {
        let Some(instance) = scene.and_then(|s| screen.instances.get(&s)) else {
            return Vec::new();
        };
        let mut layers = Vec::with_capacity(instance.items.len());
        for item in instance
            .items
            .iter()
            .filter(|i| i.visible && i.opacity > 0.0)
        {
            match project.sources.get(&item.source).map(|s| &s.kind) {
                Some(SourceKind::Slideshow { .. }) => self.slide_layers(project, item, &mut layers),
                Some(SourceKind::StageMessage) => self.message_layers(project, item, &mut layers),
                _ => layers.extend(self.item_layer(project, item)),
            }
        }
        layers
    }

    /// A slideshow's slide, fitted inside the layer (keeping its aspect), and
    /// while it dissolves in, the slide before it underneath.
    fn slide_layers(&mut self, project: &Project, item: &SceneItem, out: &mut Vec<Layer>) {
        let Some(source) = project.sources.get(&item.source) else {
            return;
        };
        let SourceKind::Slideshow {
            folder,
            files,
            interval_ms,
            fade_ms,
        } = &source.kind
        else {
            return;
        };
        let files = slide_files(folder.as_deref(), files, &self.slide_folders).to_vec();
        let state = self.live.slideshow(source.id);
        let pos = state.at(self.now_ms, *interval_ms, *fade_ms);
        self.wake_ms = self.wake_ms.min(pos.next_change_ms);
        let loaded = |renderer: &Self, n: Option<i64>| {
            let path = &files[slide_index(n?, files.len())?];
            renderer.images.contains_key(path).then(|| path.clone())
        };
        let current = loaded(self, Some(pos.current));
        let previous = loaded(self, pos.previous);
        let current = match current {
            Some(path) => {
                self.shown_slides.insert(source.id, path.clone());
                Some(path)
            }
            // Still loading: keep the last slide up rather than going black.
            None => self
                .shown_slides
                .get(&source.id)
                .filter(|p| self.images.contains_key(*p))
                .cloned(),
        };
        let fade = if previous.is_some() && previous != current {
            pos.fade
        } else {
            1.0
        };
        if let Some(previous) = previous.filter(|_| fade < 1.0) {
            out.extend(self.fitted_image(&previous, item, 1.0));
        }
        if let Some(current) = current {
            out.extend(self.fitted_image(&current, item, fade));
        }
    }

    /// An image fitted inside an item's rectangle, centred.
    fn fitted_image(&self, path: &Path, item: &SceneItem, opacity: f32) -> Option<Layer> {
        let id = *self.images.get(path)?;
        let [w, h] = self.compositor.size(id)?;
        let t = &item.transform;
        let scale = (t.width / w.max(1) as f32).min(t.height / h.max(1) as f32);
        let (lw, lh) = (w as f32 * scale, h as f32 * scale);
        Some(Layer {
            rect: [
                t.x + (t.width - lw) / 2.0,
                t.y + (t.height - lh) / 2.0,
                lw,
                lh,
            ],
            rotation: t.rotation,
            opacity: item.opacity * opacity,
            blend: blend(item.blend),
            ..Layer::texture(id, [0.0; 4])
        })
    }

    fn item_layer(&mut self, project: &Project, item: &SceneItem) -> Option<Layer> {
        let source = project.sources.get(&item.source)?;
        let props = project.effective_props(item);
        let t = &item.transform;
        let rect = [t.x, t.y, t.width, t.height];
        let base = |content| Layer {
            content,
            rect,
            rotation: t.rotation,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 4],
            opacity: item.opacity,
            blend: blend(item.blend),
        };
        match &source.kind {
            SourceKind::Color => {
                let color = match props.get(keys::COLOR) {
                    Some(PropValue::Color(c)) => [c.r, c.g, c.b, c.a],
                    _ => [0, 0, 0, 255],
                };
                Some(Layer {
                    tint: linear(color),
                    ..base(Content::Solid)
                })
            }
            SourceKind::Image { .. } | SourceKind::Video { .. } => {
                let id = match &source.kind {
                    SourceKind::Image { path } => *self.images.get(path)?,
                    _ => *self.videos.get(&item.source)?,
                };
                let [w, h] = self.compositor.size(id)?;
                let (w, h) = (w as f32, h as f32);
                let crop = t.crop;
                let uv = [
                    (crop.left / w).clamp(0.0, 1.0),
                    (crop.top / h).clamp(0.0, 1.0),
                    (1.0 - crop.right / w).clamp(0.0, 1.0),
                    (1.0 - crop.bottom / h).clamp(0.0, 1.0),
                ];
                Some(Layer {
                    uv,
                    ..base(Content::Texture(id))
                })
            }
            SourceKind::Text => {
                let text = match props.get(keys::TEXT) {
                    Some(PropValue::Text(text)) if !text.trim().is_empty() => text.clone(),
                    _ => return None,
                };
                let id =
                    self.text_texture(text, TextStyle::from_props(&props), t.width, t.height)?;
                Some(base(Content::Texture(id)))
            }
            SourceKind::Timer { timer } => {
                let def = project.timers.get(timer)?;
                let reading =
                    timers::read(def, &self.live.timer(*timer), self.now_ms, self.wall_ms);
                if let Some(wait) = reading.next_change_in_ms() {
                    self.wake_at(self.now_ms + wait);
                }
                let format = TimerFormat::parse(text_prop(&props, keys::FORMAT));
                let mut style = TextStyle::from_props(&props);
                if reading.ended
                    && let Some(PropValue::Color(c)) = props.get(keys::OVERRUN_COLOR)
                {
                    style.color = [c.r, c.g, c.b, c.a];
                }
                let text = format.write(reading.seconds());
                let id = self.text_texture(text, style, t.width, t.height)?;
                Some(base(Content::Texture(id)))
            }
            SourceKind::Clock => {
                let format = ClockFormat::parse(text_prop(&props, keys::FORMAT));
                self.wake_at(self.now_ms + format.next_change_in_ms(self.wall_ms));
                let text = format.write(self.wall_ms);
                let id =
                    self.text_texture(text, TextStyle::from_props(&props), t.width, t.height)?;
                Some(base(Content::Texture(id)))
            }
            // Lyrics, Bible and live inputs arrive in later milestones.
            _ => None,
        }
    }

    /// The stage message on air, crossfading from the one before while the
    /// placement's fade runs (M3-05). Timer names in braces show their time.
    fn message_layers(&mut self, project: &Project, item: &SceneItem, out: &mut Vec<Layer>) {
        let props = project.effective_props(item);
        let fade_ms = match props.get(keys::FADE_MS) {
            Some(PropValue::Number(n)) if n.is_finite() => n.clamp(0.0, 60_000.0) as u32,
            _ => 0,
        };
        let message = &self.live.message;
        let p = timers::fade_progress(message.since_ms, self.now_ms, fade_ms);
        let mut texts = Vec::with_capacity(2);
        let mut next: Option<u64> = None;
        let shown = [(&message.previous, 1.0 - p), (&message.current, p)];
        for (content, opacity) in shown {
            let Some(text) = content.as_ref().and_then(|c| c.text(project)) else {
                continue;
            };
            if opacity <= 0.0 || text.trim().is_empty() {
                continue;
            }
            let (text, wait) =
                timers::expand_timers(text, project, &self.live, self.now_ms, self.wall_ms);
            next = match (next, wait) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            texts.push((text, opacity));
        }
        if p < 1.0 {
            self.wake_at(self.now_ms);
        }
        if let Some(wait) = next {
            self.wake_at(self.now_ms + wait);
        }
        let t = &item.transform;
        let style = TextStyle::from_props(&props);
        for (text, opacity) in texts {
            let Some(id) = self.text_texture(text, style.clone(), t.width, t.height) else {
                continue;
            };
            out.push(Layer {
                rect: [t.x, t.y, t.width, t.height],
                rotation: t.rotation,
                opacity: item.opacity * opacity,
                blend: blend(item.blend),
                ..Layer::texture(id, [0.0; 4])
            });
        }
    }

    fn text_texture(
        &mut self,
        text: String,
        style: TextStyle,
        width: f32,
        height: f32,
    ) -> Option<TexId> {
        let (w, h) = (
            (width.round() as u32).clamp(1, 8192),
            (height.round() as u32).clamp(1, 8192),
        );
        let key = TextKey {
            text,
            style,
            width: w,
            height: h,
        };
        let frame = self.frame;
        if let Some((id, used)) = self.texts.get_mut(&key) {
            *used = frame;
            return Some(*id);
        }
        let Fonts::Ready(renderer) = &mut self.fonts else {
            return None;
        };
        let pixels = renderer.rasterize(&key.text, &key.style, w, h);
        let id = self.compositor.texture_from_rgba(w, h, &pixels);
        self.texts.insert(key, (id, frame));
        Some(id)
    }
}

/// A text property, or "" when it is not set.
fn text_prop<'a>(props: &'a PropertyBag, key: &str) -> &'a str {
    match props.get(key) {
        Some(PropValue::Text(t)) => t,
        _ => "",
    }
}
