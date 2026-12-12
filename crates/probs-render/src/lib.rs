//! GPU compositor for every ProBS canvas.
//!
//! Owns the wgpu queue on the render thread. Each frame it loads the latest
//! `Arc<Snapshot>` from `probs-core` lock-free, composites the layers of every
//! canvas that is due (transforms, crop, opacity, text, transitions) and hands
//! the program texture to the display surface or the readback ring for
//! DeckLink and NDI. It must never wait on the UI thread.
//!
//! - [`compositor`]: layers onto canvases (M2-01).
//! - [`text`]: static text rasterised with system fonts (M2-04).
//! - [`Renderer`]: a scene or a screen's program (with its transition and
//!   panic state) as layers.
//!
//! Design: `docs/ARCHITECTURE.md` §6.

pub mod compositor;
pub mod text;
pub mod thread;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

use probs_core::ids::SceneId;
use probs_core::live::{Panic, ScreenLive};
use probs_core::model::{BlendMode, Project, SceneItem, Screen, SourceKind, TransitionKind};
use probs_core::props::{PropValue, keys};

pub use compositor::{Blend, CANVAS_FORMAT, Compositor, Content, Layer, TexId, linear};
use text::{TextAlign, TextRenderer, TextStyle};

/// Opaque black, the background of every canvas.
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
/// Text textures not used for this many frames are freed.
const TEXT_TTL: u64 = 300;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TextKey {
    text: String,
    family: String,
    size: u32,
    color: [u8; 4],
    align: TextAlign,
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
}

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
        }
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
            Some(id) => self.compositor.update_rgba(*id, width, height, rgba),
            None => self.compositor.texture_from_rgba(width, height, rgba),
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
            if let Some(layer) = self.item_layer(project, item) {
                layers.push(layer);
            }
        }
        layers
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
            blend: match item.blend {
                BlendMode::Normal => Blend::Normal,
                BlendMode::Add => Blend::Add,
                BlendMode::Multiply => Blend::Multiply,
                BlendMode::Screen => Blend::Screen,
            },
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
            SourceKind::Image { path } => {
                let id = *self.images.get(path)?;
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
                let id = self.text_texture(text, &props, t.width, t.height)?;
                Some(base(Content::Texture(id)))
            }
            // Lyrics, Bible, timers, messages and media arrive in later milestones.
            _ => None,
        }
    }

    fn text_texture(
        &mut self,
        text: String,
        props: &probs_core::props::PropertyBag,
        width: f32,
        height: f32,
    ) -> Option<TexId> {
        let family = match props.get(keys::FONT_FAMILY) {
            Some(PropValue::Text(f)) => f.clone(),
            _ => "Inter".to_owned(),
        };
        let size = match props.get(keys::FONT_SIZE) {
            Some(PropValue::Number(n)) => *n as f32,
            _ => 64.0,
        };
        let color = match props.get(keys::COLOR) {
            Some(PropValue::Color(c)) => [c.r, c.g, c.b, c.a],
            _ => [255; 4],
        };
        let align = match props.get(keys::ALIGN) {
            Some(PropValue::Text(a)) => TextAlign::parse(a),
            _ => TextAlign::Center,
        };
        let (w, h) = (
            (width.round() as u32).clamp(1, 8192),
            (height.round() as u32).clamp(1, 8192),
        );
        let key = TextKey {
            text,
            family,
            size: (size * 10.0).round() as u32,
            color,
            align,
            width: w,
            height: h,
        };
        let frame = self.frame;
        if let Some((id, used)) = self.texts.get_mut(&key) {
            *used = frame;
            return Some(*id);
        }
        let style = TextStyle {
            family: key.family.clone(),
            size,
            color,
            align,
        };
        let Fonts::Ready(renderer) = &mut self.fonts else {
            return None;
        };
        let pixels = renderer.rasterize(&key.text, &style, w, h);
        let id = self.compositor.texture_from_rgba(w, h, &pixels);
        self.texts.insert(key, (id, frame));
        Some(id)
    }
}
