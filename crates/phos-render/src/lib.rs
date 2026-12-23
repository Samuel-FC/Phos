//! GPU compositor for every Phos canvas.
//!
//! Owns the wgpu queue on the render thread. Each frame it loads the latest
//! `Arc<Snapshot>` from `phos-core` lock-free, composites the layers of every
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
pub mod surface;
pub mod text;
pub mod thread;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

use phos_core::clock;
use phos_core::ids::{ItemId, SceneId, SlideId, SourceId, ThemeId};
use phos_core::live::{LiveState, Panic, ScreenLive, SlideStep, slide_index};
use phos_core::model::{
    BlendMode, Project, SceneItem, Screen, Source, SourceKind, TransitionKind, VideoEnd,
};
use phos_core::props::{PropValue, PropertyBag, keys};
use phos_core::slideshow::{Slide, Slideshow};
use phos_core::timers::{self, TimeFormat};

pub use compositor::{Blend, CANVAS_FORMAT, Compositor, Content, Layer, TexId, linear};
use text::{TextRenderer, TextStyle};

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

/// Text is shaped and rasterised on its own thread, where the fonts load
/// too, so a ticking timer or a changing message never holds up a frame:
/// until its new texture arrives, a layer keeps its previous text.
struct TextWorker {
    jobs: Sender<TextKey>,
    done: Receiver<TextDone>,
}

enum TextDone {
    /// The fonts are loaded; whether there is any.
    Fonts(bool),
    Text(TextKey, Vec<u8>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fonts {
    Loading,
    /// Loaded; whether there is any font.
    Ready(bool),
    Failed,
}

impl TextWorker {
    fn start() -> Option<Self> {
        let (jobs, job_rx) = std::sync::mpsc::channel::<TextKey>();
        let (done_tx, done) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("phos-text".into())
            .spawn(move || {
                let mut text = TextRenderer::new();
                if done_tx.send(TextDone::Fonts(text.has_fonts())).is_err() {
                    return;
                }
                while let Ok(key) = job_rx.recv() {
                    let pixels = text.rasterize(&key.text, &key.style, key.width, key.height);
                    if done_tx.send(TextDone::Text(key, pixels)).is_err() {
                        return;
                    }
                }
            })
            .ok()?;
        Some(Self { jobs, done })
    }
}

/// Which text of a layer: a stage message has the one fading out (0) and
/// the one shown (1); other layers have one.
type TextSlot = (ItemId, u8);

/// Turns Phos scenes into pixels.
pub struct Renderer {
    pub compositor: Compositor,
    fonts: Fonts,
    worker: Option<TextWorker>,
    texts: HashMap<TextKey, (TexId, u64)>,
    /// Text sent to the worker and not back yet.
    pending: HashSet<TextKey>,
    /// The text each layer showed last, shown again while its new text is
    /// rasterised.
    last_text: HashMap<TextSlot, TextKey>,
    /// Wait for text instead of drawing the previous one (tests).
    sync_text: bool,
    /// Text or fonts arrived since [`Renderer::poll_text`] last looked.
    text_arrived: bool,
    images: HashMap<PathBuf, TexId>,
    /// Two scene buffers per canvas size, for transitions.
    scratch: HashMap<[u32; 2], [TexId; 2]>,
    frame: u64,
    /// The current frame of each playing video source, per theme file
    /// (FB-20; [`ThemeId::DEFAULT`] for its own file and live inputs).
    videos: HashMap<(SourceId, ThemeId), TexId>,
    /// The length of each playing video file (FB-29).
    video_lengths: HashMap<(SourceId, ThemeId), u64>,
    /// While a screen's program is drawn: when the scene being drawn went
    /// on air, and the time drawn for (FB-36: layers that hide after a
    /// while). `None` for previews and the canvas editor.
    on_air: Option<(u64, u64)>,
    /// The theme of the scene being drawn (FB-20).
    theme: ThemeId,
    /// What is live (slideshows, timers, the stage message), and the time
    /// the frame is drawn for: [`clock::now_ms`] and the local time of day.
    live: LiveState,
    now_ms: u64,
    wall_ms: u64,
    /// The last slide each slideshow showed whole, kept up while the
    /// images of the next one still load (up to [`HOLD_LOADING_MS`]).
    shown_slides: HashMap<SourceId, SlideId>,
    /// The canvas each designed slide is drawn into (FB-10), at its
    /// slideshow's size, and the frame it was last used in.
    slide_canvases: HashMap<(SourceId, SlideId), (TexId, u64)>,
    /// The designed slides the layers just built show, drawn into their
    /// canvases before those layers are: slideshow, slide (index), and
    /// when the slide came up.
    pending_slides: Vec<(SourceId, usize, u64)>,
    /// A slide's layers are being built: slideshows on it are skipped.
    in_slide: bool,
    /// When what was drawn since [`Renderer::begin_draw`] changes by itself
    /// next (a slide change or a dissolve); `u64::MAX`: never.
    wake_ms: u64,
}

/// How many slides ahead of the current one are decoded in advance.
const SLIDES_AHEAD: i64 = 2;
/// How long a slideshow keeps its last slide up while the images of the
/// one due still load (a jump to a slide not decoded ahead).
const HOLD_LOADING_MS: u64 = 2000;

impl Renderer {
    /// A renderer. The text thread starts and loads the fonts.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let worker = TextWorker::start();
        Self {
            compositor: Compositor::new(device, queue),
            fonts: if worker.is_some() {
                Fonts::Loading
            } else {
                Fonts::Failed
            },
            worker,
            texts: HashMap::new(),
            pending: HashSet::new(),
            last_text: HashMap::new(),
            sync_text: false,
            text_arrived: false,
            images: HashMap::new(),
            scratch: HashMap::new(),
            frame: 0,
            videos: HashMap::new(),
            video_lengths: HashMap::new(),
            on_air: None,
            theme: ThemeId::DEFAULT,
            live: LiveState::default(),
            now_ms: 0,
            wall_ms: 0,
            shown_slides: HashMap::new(),
            slide_canvases: HashMap::new(),
            pending_slides: Vec::new(),
            in_slide: false,
            wake_ms: u64::MAX,
        }
    }

    /// Shows a new frame of a video source's file for `theme` (sRGB BGRA
    /// rows; [`ThemeId::DEFAULT`]: its own file, or a live input).
    pub fn set_video_frame(
        &mut self,
        source: SourceId,
        theme: ThemeId,
        width: u32,
        height: u32,
        bgra: &[u8],
    ) {
        let key = (source, theme);
        let id = match self.videos.get(&key) {
            Some(id) => self.compositor.update_video(*id, width, height, bgra),
            None => self.compositor.video_from_bgra(width, height, bgra),
        };
        self.videos.insert(key, id);
    }

    /// The length of a video source's file for `theme` (FB-29).
    pub fn set_video_length(&mut self, source: SourceId, theme: ThemeId, duration_ms: u64) {
        self.video_lengths.insert((source, theme), duration_ms);
    }

    /// The video is no longer played: its frame goes.
    pub fn remove_video(&mut self, source: SourceId, theme: ThemeId) {
        self.video_lengths.remove(&(source, theme));
        if let Some(id) = self.videos.remove(&(source, theme)) {
            self.compositor.remove(id);
        }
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
    /// slideshow the images of the slides around the one shown (the
    /// previous, for the dissolve, and the next ones, decoded before they
    /// are due). A slide's own image (a slide-only element) loads only then,
    /// so a folder of hundreds of photos costs a handful of textures.
    pub fn wanted_images(project: &Project, live: &LiveState, now_ms: u64) -> BTreeSet<PathBuf> {
        let mut wanted: BTreeSet<PathBuf> = Self::image_paths(project).into_iter().collect();
        for source in project.sources.values() {
            let SourceKind::Slideshow(show) = &source.kind else {
                continue;
            };
            let steps = show.timeline(live.slide_facts.get(&source.id));
            let pos = live.slideshow(source.id).at(now_ms, &steps);
            let around = (pos.current - 1..=pos.current + SLIDES_AHEAD).chain(pos.previous);
            for n in around {
                if let Some(i) = slide_index(n, steps.len()) {
                    wanted.extend(Self::slide_images(project, &show.slides[steps[i].slide]));
                }
            }
        }
        wanted
    }

    /// The files of a slide's own images (slide-only elements).
    pub fn slide_images(project: &Project, slide: &Slide) -> Vec<PathBuf> {
        slide
            .items()
            .iter()
            .filter_map(|item| match project.sources.get(&item.source) {
                Some(Source {
                    slide_only: true,
                    kind: SourceKind::Image { path },
                    ..
                }) => Some(path.clone()),
                _ => None,
            })
            .collect()
    }

    /// The folders the project's slideshows show.
    pub fn slide_folders(project: &Project) -> BTreeSet<PathBuf> {
        project
            .sources
            .values()
            .filter_map(|source| match &source.kind {
                SourceKind::Slideshow(show) => Some(show.folders().map(Path::to_path_buf)),
                _ => None,
            })
            .flatten()
            .collect()
    }

    /// Takes what the text thread finished. Returns whether anything new
    /// arrived since the last call (fonts or text), so the caller redraws.
    pub fn poll_text(&mut self) -> bool {
        while let Some(worker) = &self.worker {
            match worker.done.try_recv() {
                Ok(done) => self.take_text(done),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.fonts = Fonts::Failed;
                    self.worker = None;
                }
            }
        }
        std::mem::take(&mut self.text_arrived)
    }

    fn take_text(&mut self, done: TextDone) {
        self.text_arrived = true;
        match done {
            TextDone::Fonts(any) => self.fonts = Fonts::Ready(any),
            TextDone::Text(key, pixels) => {
                self.pending.remove(&key);
                let id = self
                    .compositor
                    .texture_from_rgba(key.width, key.height, &pixels);
                if let Some((old, _)) = self.texts.insert(key, (id, self.frame)) {
                    self.compositor.remove(old);
                }
            }
        }
    }

    /// Whether the fonts are loaded (text can show from now on).
    pub fn fonts_loaded(&self) -> bool {
        matches!(self.fonts, Fonts::Ready(_))
    }

    /// Whether the fonts are loaded and there is at least one.
    pub fn has_fonts(&self) -> bool {
        self.fonts == Fonts::Ready(true)
    }

    /// Waits until the fonts are loaded (tests).
    pub fn wait_for_fonts(&mut self) {
        while self.fonts == Fonts::Loading {
            let Some(worker) = &self.worker else {
                return;
            };
            match worker.done.recv() {
                Ok(done) => self.take_text(done),
                Err(_) => {
                    self.fonts = Fonts::Failed;
                    self.worker = None;
                }
            }
        }
    }

    /// Makes drawing wait for new text instead of showing the previous
    /// text meanwhile (tests, which read the pixels right after a draw).
    pub fn set_sync_text(&mut self, sync: bool) {
        self.sync_text = sync;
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
        let theme = self.live.theme;
        self.render_scene_in(encoder, target, project, screen, scene, theme);
    }

    /// [`Renderer::render_scene`] in a given theme (FB-20): a cued scene in
    /// the theme it puts on air, or a scene fading out in the old theme.
    pub fn render_scene_in(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: TexId,
        project: &Project,
        screen: &Screen,
        scene: Option<SceneId>,
        theme: ThemeId,
    ) {
        self.theme = theme;
        let layers = self.scene_layers(project, screen, scene);
        self.draw_slides(encoder, project);
        self.theme = self.live.theme;
        self.compositor.draw_into(encoder, target, BLACK, &layers);
    }

    /// Draws one slide of a slideshow into `target` (a render target of
    /// the slideshow's size): the canvas editor of a slide (FB-10).
    pub fn render_slide(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: TexId,
        project: &Project,
        source: SourceId,
        slide: SlideId,
    ) {
        let items = match project.sources.get(&source).map(|s| &s.kind) {
            Some(SourceKind::Slideshow(show)) => show
                .slide(slide)
                .map(|s| s.items().to_vec())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        // Themes change nothing on a slide (FB-10).
        let theme = std::mem::replace(&mut self.theme, ThemeId::DEFAULT);
        self.in_slide = true;
        let layers = self.items_layers(project, &items);
        self.in_slide = false;
        self.theme = theme;
        self.compositor.draw_into(encoder, target, BLACK, &layers);
    }

    /// Draws a slide small, for the Inspector's slide tiles (FB-10b): a
    /// designed slide's layers, or a folder or images slide's first image
    /// fitted (black while it loads). `target` may be any size: the
    /// slideshow's canvas is stretched over it.
    pub fn render_slide_thumb(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: TexId,
        project: &Project,
        source: SourceId,
        slide: SlideId,
    ) {
        let Some(SourceKind::Slideshow(show)) = project.sources.get(&source).map(|s| &s.kind)
        else {
            return;
        };
        let Some(index) = show.slides.iter().position(|s| s.id == slide) else {
            return;
        };
        let canvas = [show.size.width.max(1), show.size.height.max(1)];
        // Themes change nothing on a slide (FB-10).
        let theme = std::mem::replace(&mut self.theme, ThemeId::DEFAULT);
        self.in_slide = true;
        let layers = self.items_layers(project, show.slides[index].items());
        self.in_slide = false;
        self.theme = theme;
        let Some(view) = self.compositor.view(target).cloned() else {
            return;
        };
        self.compositor
            .draw(encoder, &view, CANVAS_FORMAT, canvas, Some(BLACK), &layers);
    }

    /// The images the slide tiles of `source` show (FB-10b): each slide's
    /// own images, for the image loader.
    pub fn slide_thumb_images(project: &Project, source: SourceId) -> Vec<PathBuf> {
        let Some(SourceKind::Slideshow(show)) = project.sources.get(&source).map(|s| &s.kind)
        else {
            return Vec::new();
        };
        show.slides
            .iter()
            .take(thread::MAX_SLIDE_THUMBS)
            .flat_map(|slide| Self::slide_images(project, slide))
            .collect()
    }

    /// Draws the designed slides the layers built last show into their
    /// canvases (FB-10), before those layers are drawn. A slide's layers
    /// that hide after a while count from when the slide came up.
    fn draw_slides(&mut self, encoder: &mut wgpu::CommandEncoder, project: &Project) {
        let pending = std::mem::take(&mut self.pending_slides);
        let mut drawn = HashSet::new();
        for (source, index, since) in pending {
            if !drawn.insert((source, index)) {
                continue;
            }
            let Some(SourceKind::Slideshow(show)) = project.sources.get(&source).map(|s| &s.kind)
            else {
                continue;
            };
            let Some(slide) = show.slides.get(index) else {
                continue;
            };
            let Some(&(canvas, _)) = self.slide_canvases.get(&(source, slide.id)) else {
                continue;
            };
            let on_air = self.on_air;
            self.on_air = on_air.map(|(_, now)| (since, now));
            // Themes change nothing on a slide.
            let theme = std::mem::replace(&mut self.theme, ThemeId::DEFAULT);
            self.in_slide = true;
            let layers = self.items_layers(project, slide.items());
            self.in_slide = false;
            self.on_air = on_air;
            self.theme = theme;
            // Clear: where the slide has nothing, what is under the
            // slideshow's layer shows through.
            self.compositor
                .draw_into(encoder, canvas, [0.0; 4], &layers);
        }
    }

    /// The canvas a designed slide is drawn into, at `size`; a new one when
    /// the slideshow's size changed.
    fn slide_canvas(&mut self, source: SourceId, slide: SlideId, size: [u32; 2]) -> TexId {
        let frame = self.frame;
        if let Some((id, used)) = self.slide_canvases.get_mut(&(source, slide)) {
            if self.compositor.size(*id) == Some(size) {
                *used = frame;
                return *id;
            }
            self.compositor.release(*id);
        }
        let id = self
            .compositor
            .render_target(size[0].max(1), size[1].max(1));
        self.slide_canvases.insert((source, slide), (id, frame));
        id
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
            self.on_air = Some((live.since_ms, now_ms));
            self.render_scene(encoder, target, project, screen, live.program);
            self.on_air = None;
            return;
        };
        let (from_since, since) = (transition.from_since_ms, live.since_ms);
        let p = transition.progress(now_ms);
        let size = [screen.canvas.width, screen.canvas.height];
        let [a, b] = self.scratch(size);
        let canvas = [0.0, 0.0, size[0] as f32, size[1] as f32];
        // The scene going out keeps the theme it showed (FB-20).
        let theme = self.live.theme;
        let old_theme = transition.from_theme.unwrap_or(theme);
        let layers = match transition.spec.kind {
            TransitionKind::Dip => {
                let (scene, opacity, theme, on_air) = if p < 0.5 {
                    (transition.from, 1.0 - 2.0 * p, old_theme, from_since)
                } else {
                    (live.program, 2.0 * p - 1.0, theme, since)
                };
                self.on_air = Some((on_air, now_ms));
                self.render_scene_in(encoder, a, project, screen, scene, theme);
                self.on_air = None;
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
                self.on_air = Some((from_since, now_ms));
                self.render_scene_in(encoder, a, project, screen, transition.from, old_theme);
                self.on_air = Some((since, now_ms));
                self.render_scene(encoder, b, project, screen, live.program);
                self.on_air = None;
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
        let texts = &self.texts;
        self.last_text.retain(|_, key| texts.contains_key(key));
        // Slide canvases not drawn for a while go (FB-10).
        let compositor = &mut self.compositor;
        self.slide_canvases.retain(|_, (id, used)| {
            let keep = frame.saturating_sub(*used) <= TEXT_TTL;
            if !keep {
                compositor.release(*id);
            }
            keep
        });
    }

    /// The image files the given project shows, for the media loader: every
    /// theme's (FB-20), so a theme change is instant.
    pub fn image_paths(project: &Project) -> Vec<PathBuf> {
        project
            .sources
            .values()
            // A slide's own images load with their slides.
            .filter(|s| !s.slide_only)
            .flat_map(Source::all_kinds)
            .filter_map(|kind| match kind.as_ref() {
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
        let Some(logo) = screen.logo.and_then(|id| project.sources.get(&id)) else {
            return Vec::new();
        };
        let SourceKind::Image { path } = logo.kind_in(self.live.theme).into_owned() else {
            return Vec::new();
        };
        let Some(id) = self.images.get(&path).copied() else {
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
        self.items_layers(project, &instance.items)
    }

    /// The layers of a scene's or a slide's items, bottom first.
    fn items_layers(&mut self, project: &Project, items: &[SceneItem]) -> Vec<Layer> {
        let mut layers = Vec::with_capacity(items.len());
        let theme = self.theme;
        for item in items.iter().filter(|i| {
            i.visible
                && i.opacity > 0.0
                && project
                    .sources
                    .get(&i.source)
                    .is_none_or(|s| s.shows_in(theme))
        }) {
            // FB-36: on air, it fades out a while after its scene went on.
            let level = match (self.on_air, item.hide_after) {
                (Some((since, now)), Some(hide)) => {
                    let on_air = now.saturating_sub(since);
                    if on_air < hide.after_ms {
                        self.wake_at(since + hide.after_ms);
                    } else if on_air < hide.gone_ms() {
                        self.wake_at(now + 16);
                    }
                    hide.level(on_air)
                }
                _ => 1.0,
            };
            if level <= 0.0 {
                continue;
            }
            let start = layers.len();
            match project.sources.get(&item.source).map(|s| &s.kind) {
                Some(SourceKind::Slideshow(_)) if self.in_slide => {}
                Some(SourceKind::Slideshow(_)) => self.slide_layers(project, item, &mut layers),
                Some(SourceKind::StageMessage) => self.message_layers(project, item, &mut layers),
                Some(SourceKind::LyricsCurrent) => {
                    self.lyrics_layers(project, item, false, &mut layers);
                }
                Some(SourceKind::LyricsNext) => {
                    self.lyrics_layers(project, item, true, &mut layers)
                }
                Some(SourceKind::BibleVerse) => {
                    self.bible_layers(project, item, false, &mut layers);
                }
                Some(SourceKind::BibleReference) => {
                    self.bible_layers(project, item, true, &mut layers);
                }
                _ => layers.extend(self.item_layer(project, item)),
            }
            if level < 1.0 {
                for layer in &mut layers[start..] {
                    layer.opacity *= level;
                }
            }
        }
        layers
    }

    /// A slideshow's slide, fitted inside the layer (keeping its aspect),
    /// and while it changes in, the slide before it: under it (a fade) or
    /// through a colour (a dip). A designed slide is drawn into its own
    /// canvas first (FB-10).
    fn slide_layers(&mut self, project: &Project, item: &SceneItem, out: &mut Vec<Layer>) {
        let Some(source) = project.sources.get(&item.source) else {
            return;
        };
        let SourceKind::Slideshow(show) = &source.kind else {
            return;
        };
        let steps = show.timeline(self.live.slide_facts.get(&source.id));
        let pos = self.live.slideshow(source.id).at(self.now_ms, &steps);
        self.wake_at(pos.next_change_ms);
        let step = |n: i64| slide_index(n, steps.len()).map(|i| steps[i]);
        let Some(current_step) = step(pos.current) else {
            return;
        };
        // A slide whose images still load: the last whole slide stays up
        // a moment rather than showing it half.
        let slide = &show.slides[current_step.slide];
        let loading = self.now_ms.saturating_sub(pos.since_ms) < HOLD_LOADING_MS
            && !self.images_loaded(project, slide);
        let held = loading
            .then(|| self.shown_slides.get(&source.id))
            .flatten()
            .and_then(|id| show.slides.iter().position(|s| s.id == *id))
            .filter(|index| *index != current_step.slide);
        let current = match held {
            Some(index) => {
                self.wake_at(self.now_ms + 16);
                let step = SlideStep {
                    slide: index,
                    ..current_step
                };
                self.slide_picture(source.id, show, &step, pos.since_ms)
            }
            None => {
                if !loading {
                    self.shown_slides.insert(source.id, slide.id);
                }
                self.slide_picture(source.id, show, &current_step, pos.since_ms)
            }
        };
        let previous = pos.previous.and_then(step).and_then(|s| {
            let since = pos.since_ms.saturating_sub(s.time_ms);
            self.slide_picture(source.id, show, &s, since)
        });
        let fade = if previous.is_some() && previous != current {
            pos.fade
        } else {
            1.0
        };
        let transition = show.transition_of(&show.slides[current_step.slide]);
        let place = |r: &Self, picture: Option<(TexId, bool)>, opacity: f32| {
            picture.and_then(|(id, premultiplied)| r.fitted(id, premultiplied, item, opacity))
        };
        if fade < 1.0 && transition.kind == TransitionKind::Dip {
            // Into the colour and out again, over the layer's box.
            let c = transition.color;
            let t = &item.transform;
            out.push(Layer {
                rotation: t.rotation,
                opacity: item.opacity,
                blend: blend(item.blend),
                ..Layer::solid([t.x, t.y, t.width, t.height], [c.r, c.g, c.b, 255])
            });
            let (picture, level) = if fade < 0.5 {
                (previous, 1.0 - 2.0 * fade)
            } else {
                (current, 2.0 * fade - 1.0)
            };
            out.extend(place(self, picture, level));
            return;
        }
        if fade < 1.0 {
            out.extend(place(self, previous, 1.0));
        }
        out.extend(place(self, current, fade));
    }

    /// What one step of a slideshow shows: its slide's canvas (drawn before
    /// the layers that show it). With whether the texture is premultiplied.
    fn slide_picture(
        &mut self,
        source: SourceId,
        show: &Slideshow,
        step: &SlideStep,
        since: u64,
    ) -> Option<(TexId, bool)> {
        let slide = show.slides.get(step.slide)?;
        let size = [show.size.width, show.size.height];
        let canvas = self.slide_canvas(source, slide.id, size);
        self.pending_slides.push((source, step.slide, since));
        Some((canvas, true))
    }

    /// Whether every image on `slide` is decoded.
    /// Whether every image of `slide` is decoded.
    pub fn images_loaded(&self, project: &Project, slide: &Slide) -> bool {
        slide.items().iter().all(
            |item| match project.sources.get(&item.source).map(|s| &s.kind) {
                Some(SourceKind::Image { path }) => self.images.contains_key(path),
                _ => true,
            },
        )
    }

    /// A video's end (FB-29): fading to clear lowers its opacity, fading to
    /// black darkens it, over the fade before its cut-off point.
    fn video_end(&mut self, project: &Project, source: &Source, theme: ThemeId, layer: &mut Layer) {
        let SourceKind::Video {
            looping, playback, ..
        } = &source.kind
        else {
            return;
        };
        let Some(duration) = self.video_lengths.get(&(source.id, theme)).copied() else {
            return;
        };
        let state = phos_core::live::media_state(project, &self.live, source.id, self.now_ms);
        let media_ms = state.media_ms(self.now_ms);
        let level = playback.end_level(duration, media_ms, *looping);
        if level < 1.0 {
            match playback.end {
                VideoEnd::FadeBlack => {
                    for c in &mut layer.tint[..3] {
                        *c *= level;
                    }
                }
                _ => layer.opacity *= level,
            }
        }
        // Draw the fade smoothly: video frames stop at the cut-off point.
        if state.playing && level > 0.0 && playback.end != VideoEnd::Hold && !*looping {
            let left = playback.left(duration, media_ms, false);
            if left <= playback.end_fade_ms {
                self.wake_at(self.now_ms + 16);
            } else {
                self.wake_at(self.now_ms + (left - playback.end_fade_ms));
            }
        }
    }

    /// A video countdown's seconds left (FB-29), rounded up: None (blank)
    /// while the video is not on air or its length is not known yet.
    fn countdown_text(&mut self, project: &Project, video: Option<SourceId>) -> Option<i64> {
        // On air on a screen: not merely played or scrubbed in the Inspector.
        // For "any video", the one with the most time left.
        let (left, playing) = phos_core::live::countdown_videos(project, &self.live, video)
            .into_iter()
            .filter_map(|video| self.time_left(project, video))
            .max_by_key(|(left, _)| *left)?;
        if playing {
            let next = match left % 1000 {
                0 => 1000,
                n => n,
            };
            self.wake_at(self.now_ms + next);
        }
        i64::try_from(left.div_ceil(1000)).ok()
    }

    /// A video's time left to its cut-off point, and whether it plays.
    fn time_left(&self, project: &Project, video: SourceId) -> Option<(u64, bool)> {
        let source = project.sources.get(&video)?;
        let SourceKind::Video {
            looping, playback, ..
        } = &source.kind
        else {
            return None;
        };
        let state = phos_core::live::media_state(project, &self.live, video, self.now_ms);
        let theme = source.theme_key(self.live.theme);
        let duration = *self.video_lengths.get(&(video, theme))?;
        let left = playback.left(duration, state.media_ms(self.now_ms), *looping);
        Some((left, state.playing))
    }

    /// A texture fitted inside an item's rectangle, centred.
    fn fitted(
        &self,
        id: TexId,
        premultiplied: bool,
        item: &SceneItem,
        opacity: f32,
    ) -> Option<Layer> {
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
            premultiplied,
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
            premultiplied: false,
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
            // Live video without its input yet (FB-21): black.
            SourceKind::NoInput { .. } => Some(Layer {
                tint: linear([0, 0, 0, 255]),
                ..base(Content::Solid)
            }),
            // Live inputs (M7) arrive like video frames, per element.
            SourceKind::Image { .. }
            | SourceKind::Video { .. }
            | SourceKind::Camera { .. }
            | SourceKind::ScreenCapture { .. }
            | SourceKind::NdiIn { .. }
            | SourceKind::DeckLinkIn { .. } => {
                let theme = source.theme_key(self.theme);
                let id = match source.kind_in(theme).as_ref() {
                    SourceKind::Image { path } => *self.images.get(path)?,
                    _ => *self.videos.get(&(item.source, theme))?,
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
                let mut layer = Layer {
                    uv,
                    ..base(Content::Texture(id))
                };
                // FB-44: the picture fits inside its box (Fit) or fills it,
                // cropped (Fill), keeping its shape; Stretch (or nothing
                // set, as in older projects) stretches it to the box.
                let (cw, ch) = (
                    (w - crop.left - crop.right).max(1.0),
                    (h - crop.top - crop.bottom).max(1.0),
                );
                match props.get(keys::FIT) {
                    Some(PropValue::Text(fit)) if fit == keys::FIT_CONTAIN => {
                        let scale = (t.width / cw).min(t.height / ch);
                        let (lw, lh) = (cw * scale, ch * scale);
                        layer.rect = [
                            t.x + (t.width - lw) / 2.0,
                            t.y + (t.height - lh) / 2.0,
                            lw,
                            lh,
                        ];
                    }
                    Some(PropValue::Text(fit)) if fit == keys::FIT_COVER => {
                        let scale = (t.width / cw).max(t.height / ch).max(f32::EPSILON);
                        let (vw, vh) = (t.width / scale, t.height / scale);
                        let (left, top) = (crop.left + (cw - vw) / 2.0, crop.top + (ch - vh) / 2.0);
                        layer.uv = [
                            (left / w).clamp(0.0, 1.0),
                            (top / h).clamp(0.0, 1.0),
                            ((left + vw) / w).clamp(0.0, 1.0),
                            ((top + vh) / h).clamp(0.0, 1.0),
                        ];
                    }
                    _ => {}
                }
                self.video_end(project, source, theme, &mut layer);
                Some(layer)
            }
            SourceKind::VideoCountdown { video } => {
                let text = self.countdown_text(project, *video)?;
                let format = TimeFormat::parse(text_prop(&props, keys::FORMAT));
                let id = self.text_texture(
                    (item.id, 0),
                    format.duration(text),
                    TextStyle::from_props(&props),
                    t.width,
                    t.height,
                )?;
                Some(base(Content::Texture(id)))
            }
            SourceKind::Text => {
                // FB-38: text from outside (a URL or a push) wins.
                let text = match (self.live.feeds.get(&item.source), props.get(keys::TEXT)) {
                    (Some(fed), _) => fed.clone(),
                    (None, Some(PropValue::Text(text))) => text.clone(),
                    _ => return None,
                };
                if text.trim().is_empty() {
                    return None;
                }
                let id = self.text_texture(
                    (item.id, 0),
                    text,
                    TextStyle::from_props(&props),
                    t.width,
                    t.height,
                )?;
                Some(base(Content::Texture(id)))
            }
            SourceKind::Timer { timer } => {
                let def = project.timers.get(timer)?;
                let reading =
                    timers::read(def, &self.live.timer(*timer), self.now_ms, self.wall_ms);
                if let Some(wait) = reading.next_change_in_ms() {
                    self.wake_at(self.now_ms + wait);
                }
                let format = TimeFormat::parse(text_prop(&props, keys::FORMAT));
                let mut style = TextStyle::from_props(&props);
                if reading.ended
                    && let Some(PropValue::Color(c)) = props.get(keys::OVERRUN_COLOR)
                {
                    style.color = [c.r, c.g, c.b, c.a];
                }
                let text = format.duration(reading.seconds());
                let id = self.text_texture((item.id, 0), text, style, t.width, t.height)?;
                Some(base(Content::Texture(id)))
            }
            SourceKind::Clock => {
                let format = TimeFormat::parse(text_prop(&props, keys::FORMAT));
                self.wake_at(self.now_ms + format.clock_change_in_ms(self.wall_ms));
                let text = format.clock(self.wall_ms);
                let id = self.text_texture(
                    (item.id, 0),
                    text,
                    TextStyle::from_props(&props),
                    t.width,
                    t.height,
                )?;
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
        let message = &self.live.message;
        let p = timers::fade_progress(message.since_ms, self.now_ms, fade_ms(&props));
        let mut texts = Vec::with_capacity(2);
        let mut next: Option<u64> = None;
        let shown = [(&message.previous, 1.0 - p), (&message.current, p)];
        for (slot, (content, opacity)) in (0u8..).zip(shown) {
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
            texts.push((slot, text, opacity));
        }
        if p < 1.0 {
            self.wake_at(self.now_ms);
        }
        if let Some(wait) = next {
            self.wake_at(self.now_ms + wait);
        }
        self.faded_text(item, &props, texts, out);
    }

    /// A Current or Next lyrics element (M4-07): the same song everywhere,
    /// crossfading when its text changes and gone when the lyrics are
    /// cleared.
    fn lyrics_layers(
        &mut self,
        project: &Project,
        item: &SceneItem,
        next: bool,
        out: &mut Vec<Layer>,
    ) {
        let props = project.effective_props(item);
        let first_line =
            next && matches!(props.get(keys::LINES), Some(PropValue::Text(l)) if l == "first_line");
        let pick = |text: &phos_core::songs::LyricsText| {
            let slide = if next { &text.next } else { &text.current };
            slide.as_ref().map(|s| {
                if first_line {
                    s.lines().next().unwrap_or_default().to_owned()
                } else {
                    s.clone()
                }
            })
        };
        let lyrics = &self.live.lyrics;
        let (before, now) = (pick(&lyrics.previous), pick(&lyrics.text()));
        let p = if before == now {
            1.0
        } else {
            timers::fade_progress(lyrics.since_ms, self.now_ms, fade_ms(&props))
        };
        if p < 1.0 {
            self.wake_at(self.now_ms);
        }
        let texts = [(0u8, before, 1.0 - p), (1, now, p)]
            .into_iter()
            .filter_map(|(slot, text, opacity)| {
                text.filter(|t| opacity > 0.0 && !t.trim().is_empty())
                    .map(|t| (slot, t, opacity))
            })
            .collect();
        self.faded_text(item, &props, texts, out);
    }

    /// The verse on air, or its reference, crossfading when it changes.
    fn bible_layers(
        &mut self,
        project: &Project,
        item: &SceneItem,
        reference: bool,
        out: &mut Vec<Layer>,
    ) {
        let props = project.effective_props(item);
        let style = phos_core::bible::RefStyle {
            short: matches!(props.get(keys::BOOK_NAMES), Some(PropValue::Text(b)) if b == "short"),
            translation: matches!(
                props.get(keys::SHOW_TRANSLATION),
                Some(PropValue::Bool(true))
            ),
        };
        let text = |on: Option<phos_core::bible::OnScreen>| {
            on.map(|s| {
                if reference {
                    s.reference(style)
                } else {
                    s.text()
                }
            })
        };
        let bible = &self.live.bible;
        let (before, now) = (text(bible.previous.clone()), text(bible.on_screen()));
        let p = if before == now {
            1.0
        } else {
            timers::fade_progress(bible.since_ms, self.now_ms, fade_ms(&props))
        };
        if p < 1.0 {
            self.wake_at(self.now_ms);
        }
        let texts = [(0u8, before, 1.0 - p), (1, now, p)]
            .into_iter()
            .filter_map(|(slot, text, opacity)| {
                text.filter(|t| opacity > 0.0 && !t.trim().is_empty())
                    .map(|t| (slot, t, opacity))
            })
            .collect();
        self.faded_text(item, &props, texts, out);
    }

    /// Text layers for `item`, each at its own opacity (a crossfade).
    fn faded_text(
        &mut self,
        item: &SceneItem,
        props: &PropertyBag,
        texts: Vec<(u8, String, f32)>,
        out: &mut Vec<Layer>,
    ) {
        let t = &item.transform;
        let style = TextStyle::from_props(props);
        for (slot, text, opacity) in texts {
            let Some(id) =
                self.text_texture((item.id, slot), text, style.clone(), t.width, t.height)
            else {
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

    /// The texture of `text` for a layer's `slot`. New text is rasterised
    /// on the text thread; meanwhile the slot keeps its previous text, and
    /// only a slot with nothing to show waits for it.
    fn text_texture(
        &mut self,
        slot: TextSlot,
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
        if let Some(id) = self.use_text(slot, &key) {
            return Some(id);
        }
        let worker = self.worker.as_ref()?;
        if !self.pending.contains(&key) {
            if worker.jobs.send(key.clone()).is_err() {
                return None;
            }
            self.pending.insert(key.clone());
        }
        let previous = self.last_text.get(&slot).cloned();
        if let Some(id) = previous.and_then(|p| self.use_text(slot, &p))
            && !self.sync_text
        {
            return Some(id);
        }
        // Nothing to show meanwhile: wait, unless the fonts still load.
        if self.fonts_loaded() || self.sync_text {
            self.wait_for_text(&key);
            return self.use_text(slot, &key);
        }
        None
    }

    /// The texture of `key` if it is ready, now shown by `slot`.
    fn use_text(&mut self, slot: TextSlot, key: &TextKey) -> Option<TexId> {
        let frame = self.frame;
        let (id, used) = self.texts.get_mut(key)?;
        *used = frame;
        let id = *id;
        if self.last_text.get(&slot) != Some(key) {
            self.last_text.insert(slot, key.clone());
        }
        Some(id)
    }

    fn wait_for_text(&mut self, key: &TextKey) {
        while self.pending.contains(key) {
            let Some(worker) = &self.worker else {
                return;
            };
            match worker.done.recv() {
                Ok(done) => self.take_text(done),
                Err(_) => {
                    self.fonts = Fonts::Failed;
                    self.worker = None;
                }
            }
        }
    }
}

/// A crossfade's length from the `fade_ms` property (0: cut).
fn fade_ms(props: &PropertyBag) -> u32 {
    match props.get(keys::FADE_MS) {
        Some(PropValue::Number(n)) if n.is_finite() => n.clamp(0.0, 60_000.0) as u32,
        _ => 0,
    }
}

/// A text property, or "" when it is not set.
fn text_prop<'a>(props: &'a PropertyBag, key: &str) -> &'a str {
    match props.get(key) {
        Some(PropValue::Text(t)) => t,
        _ => "",
    }
}
