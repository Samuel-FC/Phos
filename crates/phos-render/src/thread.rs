//! The render thread and its per-screen frame scheduler (M2-02, M2-03).
//!
//! One thread owns the [`Renderer`]. Every screen has its own deadline at its
//! canvas frame rate. A screen is drawn when it is due *and* something it
//! shows changed (a command, a running transition, a new image), so a still
//! service costs almost nothing. The program and preview textures are shared
//! with the UI as texture views ([`Monitors`]); wgpu orders the submissions of
//! both threads on the one queue, so the UI never samples a half-drawn frame.
//! The thread never waits on the UI.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use phos_core::clock;
use phos_core::ids::{OutputId, SceneId, ScreenId, SlideId, SourceId, ThemeId};
use phos_core::model::{Mode, SourceKind};
use phos_core::{EngineHandle, Snapshot};

use crate::{Renderer, TexId};

/// The textures of one screen, for the UI monitors. The views read the
/// stored sRGB bytes as they are (gamma-encoded), as egui expects.
#[derive(Clone)]
pub struct MonitorViews {
    pub size: [u32; 2],
    pub program: wgpu::TextureView,
    pub preview: wgpu::TextureView,
    /// Changes whenever the textures are recreated (e.g. a new canvas size).
    pub generation: u64,
}

/// Per-screen render statistics, shown in the UI.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScreenStats {
    /// The canvas frame rate.
    pub target_fps: f64,
    /// Frames actually drawn in the last second (0 when nothing changes).
    pub fps: f64,
    /// CPU time to build and submit the last frame.
    pub frame_ms: f64,
    /// Submit-to-done time of the last frame on the GPU.
    pub gpu_ms: f64,
    /// Frames that started more than one frame late, since launch.
    pub dropped: u64,
}

/// What the canvas editor edits: one scene of one screen, or one slide of a
/// slideshow (FB-10).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EditTarget {
    Scene(ScreenId, SceneId),
    Slide(SourceId, SlideId),
}

/// The canvas editor's texture: what it edits, drawn whatever is live (no
/// transitions, no panic).
#[derive(Clone)]
pub struct EditorView {
    pub target: EditTarget,
    pub size: [u32; 2],
    pub view: wgpu::TextureView,
    /// Changes whenever the texture is recreated.
    pub generation: u64,
}

/// The slides of the slideshow open in the Inspector, small, for its slide
/// tiles (FB-10b).
#[derive(Clone)]
pub struct SlideThumbs {
    pub source: SourceId,
    /// Each slide's picture (read as stored, like [`EditorView`]), in slide
    /// order: the first [`MAX_SLIDE_THUMBS`] slides.
    pub slides: Vec<(SlideId, wgpu::TextureView)>,
    /// Changes whenever the textures are recreated.
    pub generation: u64,
}

/// Slides past this many show as rows without a picture.
pub const MAX_SLIDE_THUMBS: usize = 60;
/// A slide tile's picture width in pixels (a tile is about 120 points wide).
const SLIDE_THUMB_WIDTH: u32 = 256;
/// Images and text arriving redraw the tiles at most this often.
const SLIDE_THUMB_EVERY: Duration = Duration::from_millis(250);

/// A slide tile's picture size for a slideshow of `size`.
fn slide_thumb_size(size: phos_core::model::Size) -> [u32; 2] {
    let (w, h) = (size.width.max(1), size.height.max(1));
    let height = (u64::from(SLIDE_THUMB_WIDTH) * u64::from(h) / u64::from(w)).clamp(1, 512);
    [SLIDE_THUMB_WIDTH, height as u32]
}

/// A screen's program scaled down, for the API (M6-03): sRGB RGBA rows.
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A screen's program at full size (sRGB RGBA rows), read back after it
/// was drawn, for outputs fed from the CPU (NDI, M7-04).
pub struct TapFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}

/// Read-backs a tap may have on their way back from the GPU; more and the
/// frame is skipped (the GPU or the reader is behind).
const TAP_IN_FLIGHT: usize = 3;

/// The largest thumbnail width: thumbnails are for buttons and remotes.
pub const MAX_THUMBNAIL_WIDTH: u32 = 1280;

pub type Monitors = Arc<Mutex<HashMap<ScreenId, MonitorViews>>>;
pub type Editor = Arc<Mutex<Option<EditorView>>>;
pub type SlideThumbsShared = Arc<Mutex<Option<SlideThumbs>>>;
pub type Stats = Arc<Mutex<HashMap<ScreenId, ScreenStats>>>;

/// Messages to the render thread.
pub enum RenderMessage {
    /// Decoded pixels of an image file (sRGB RGBA, straight alpha).
    Image {
        path: PathBuf,
        width: u32,
        height: u32,
        rgba: Arc<Vec<u8>>,
    },
    /// The image can no longer be shown.
    ImageGone(PathBuf),
    /// Something outside the snapshot changed: redraw everything.
    Invalidate,
    /// Show a screen's program on a surface (an output window), configured
    /// by the caller (who has the adapter). Use an sRGB format.
    AttachOutput {
        output: OutputId,
        screen: ScreenId,
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
    },
    /// The output's window changed size (in pixels).
    ResizeOutput {
        output: OutputId,
        width: u32,
        height: u32,
    },
    DetachOutput(OutputId),
    /// Draw this scene or slide for the canvas editor, or stop.
    Editor(Option<EditTarget>),
    /// Draw this slideshow's slides small, for its slide tiles, or stop
    /// (FB-10b).
    SlideThumbs(Option<SourceId>),
    /// A new frame of a video source (sRGB BGRA rows): of its file for
    /// `theme` (FB-20; [`ThemeId::DEFAULT`]: its own file, or a live input).
    VideoFrame {
        source: SourceId,
        theme: ThemeId,
        width: u32,
        height: u32,
        bgra: Arc<Vec<u8>>,
    },
    /// The length of a video source's file for a theme (FB-29: its end
    /// fade and the video countdown).
    VideoLength {
        source: SourceId,
        theme: ThemeId,
        duration_ms: u64,
    },
    /// The video source's file for a theme is no longer played.
    VideoGone(SourceId, ThemeId),
    /// Send `output` every frame of the screen's program as it is drawn
    /// (and the current one at once). A frame the receiver has no room for
    /// is skipped: the render thread never waits. With a `size` other than
    /// the screen's, the program is scaled to fit it (on the GPU), black
    /// around it where the shapes differ; or with `top_left` (FB-43) placed
    /// pixel for pixel at the top left, black to the right and below.
    Tap {
        output: OutputId,
        screen: ScreenId,
        sink: Sender<TapFrame>,
        size: Option<[u32; 2]>,
        top_left: bool,
    },
    Untap(OutputId),
    /// A screen's program at most `width` pixels wide (never larger than the
    /// screen). The reply is `None` for an unknown screen. The copy is read
    /// back without waiting, so the outputs keep their pace.
    Thumbnail {
        screen: ScreenId,
        width: u32,
        reply: Sender<Option<Thumbnail>>,
    },
    /// A slide of a slideshow `width` pixels wide, for the remote (FB-47).
    /// It waits up to [`SLIDE_IMAGE_WAIT`] for the slide's images to be
    /// decoded (the app asks for them). The reply is `None` for an unknown
    /// slide.
    SlideThumbnail {
        source: SourceId,
        slide: SlideId,
        width: u32,
        reply: Sender<Option<Thumbnail>>,
    },
}

/// How long a slide thumbnail waits for its images before it is drawn
/// without them.
pub const SLIDE_IMAGE_WAIT: Duration = Duration::from_secs(4);

/// A slide thumbnail waiting for its images.
struct SlideRequest {
    source: SourceId,
    slide: SlideId,
    width: u32,
    reply: Sender<Option<Thumbnail>>,
    since: Instant,
}

/// A thumbnail on its way back from the GPU.
struct PendingThumbnail {
    buffer: wgpu::Buffer,
    size: [u32; 2],
    /// Bytes per row in the buffer (a multiple of 256).
    padded: u32,
    mapped: Mapped,
    reply: Sender<Option<Thumbnail>>,
}

/// Says when a read-back buffer can be read.
type Mapped = std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>;

/// An output reading a screen's program back.
struct Tap {
    screen: ScreenId,
    sink: Sender<TapFrame>,
    /// The size to read at, when not the screen's.
    size: Option<[u32; 2]>,
    /// The program 1:1 at the top left of `size`, not scaled to fit it.
    top_left: bool,
    /// The texture the program is scaled into, for `size`.
    scaled: Option<(TexId, [u32; 2])>,
    /// Read the current frame even if nothing was drawn (just tapped).
    fresh: bool,
    /// Buffers ready for reuse, with the size they were made for.
    free: Vec<(wgpu::Buffer, [u32; 2])>,
    pending: std::collections::VecDeque<PendingRead>,
}

struct PendingRead {
    buffer: wgpu::Buffer,
    size: [u32; 2],
    /// Bytes per row in the buffer (a multiple of 256).
    padded: u32,
    mapped: Mapped,
}

/// The scene or slide the canvas editor shows.
struct EditorState {
    target: EditTarget,
    /// The texture and its size, once the canvas is known.
    canvas: Option<(TexId, [u32; 2])>,
    drawn: Option<(u64, u64)>,
    /// When the scene changes by itself (a slideshow).
    wake_ms: u64,
}

/// An output surface the render thread presents to.
struct OutputSurface {
    screen: ScreenId,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// Present even if the screen did not change (just attached or resized).
    fresh: bool,
    /// Its last configure failed (FB-64): done again before drawing.
    stale: bool,
}

impl OutputSurface {
    fn configure(&mut self, device: &wgpu::Device) {
        self.stale = !crate::surface::configure(&self.surface, device, &self.config);
    }
}

/// A running render thread; dropping it stops the thread.
pub struct RenderThread {
    tx: Sender<RenderMessage>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    pub monitors: Monitors,
    pub editor: Editor,
    pub slide_thumbs: SlideThumbsShared,
    pub stats: Stats,
    fonts_ready: Arc<AtomicBool>,
    lost: Arc<Mutex<Vec<OutputId>>>,
}

impl RenderThread {
    /// Starts rendering the engine's screens. `on_frame` is called (from the
    /// render thread) after frames were drawn, at most ~60 times a second;
    /// the UI uses it to repaint its monitors.
    pub fn start(
        device: wgpu::Device,
        queue: wgpu::Queue,
        engine: EngineHandle,
        on_frame: Box<dyn Fn() + Send>,
    ) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let stop = Arc::new(AtomicBool::new(false));
        let monitors: Monitors = Arc::default();
        let editor: Editor = Arc::default();
        let slide_thumbs: SlideThumbsShared = Arc::default();
        let stats: Stats = Arc::default();
        let fonts_ready = Arc::new(AtomicBool::new(false));
        let lost: Arc<Mutex<Vec<OutputId>>> = Arc::default();
        let state = Loop {
            renderer: Renderer::new(&device, &queue),
            engine,
            screens: HashMap::new(),
            monitors: Arc::clone(&monitors),
            stats: Arc::clone(&stats),
            on_frame,
            last_notify: Instant::now(),
            invalidated: true,
            generation: 0,
            fonts_ready: Arc::clone(&fonts_ready),
            outputs: HashMap::new(),
            lost: Arc::clone(&lost),
            editor: None,
            editor_view: Arc::clone(&editor),
            slide_thumbs: None,
            slide_thumbs_view: Arc::clone(&slide_thumbs),
            slide_thumbs_made: 0,
            thumbnails: Vec::new(),
            slide_requests: Vec::new(),
            taps: HashMap::new(),
        };
        let thread_stop = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("phos-render".into())
            .spawn(move || state.run(&rx, &thread_stop))
            .ok();
        Self {
            tx,
            stop,
            thread,
            monitors,
            editor,
            slide_thumbs,
            stats,
            fonts_ready,
            lost,
        }
    }

    /// Outputs whose surface was lost and dropped: the caller should detach
    /// them and attach a new surface.
    pub fn take_lost(&self) -> Vec<OutputId> {
        std::mem::take(&mut *self.lost.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn sender(&self) -> Sender<RenderMessage> {
        self.tx.clone()
    }

    /// Whether text can be drawn yet (system fonts load in the background).
    pub fn fonts_ready(&self) -> bool {
        self.fonts_ready.load(Ordering::Relaxed)
    }
}

impl Drop for RenderThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.tx.send(RenderMessage::Invalidate);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct ScreenState {
    size: [u32; 2],
    program: TexId,
    preview: TexId,
    next_due: Instant,
    /// What was drawn last: (revision, image generation), and whether a
    /// transition was still running then.
    drawn: Option<(u64, u64, bool)>,
    /// When what was drawn changes by itself (a slideshow).
    wake_ms: u64,
    frames: Vec<Instant>,
    stats: ScreenStats,
    gpu_done: Arc<Mutex<Option<f64>>>,
}

/// The slide tiles being drawn (FB-10b).
struct SlideThumbState {
    source: SourceId,
    size: [u32; 2],
    targets: Vec<(SlideId, TexId)>,
    /// What was drawn last: (revision, image generation), and when.
    drawn: Option<(u64, u64, Instant)>,
}

struct Loop {
    renderer: Renderer,
    engine: EngineHandle,
    screens: HashMap<ScreenId, ScreenState>,
    monitors: Monitors,
    stats: Stats,
    on_frame: Box<dyn Fn() + Send>,
    last_notify: Instant,
    invalidated: bool,
    /// Bumped when images or fonts change, so screens redraw.
    generation: u64,
    fonts_ready: Arc<AtomicBool>,
    outputs: HashMap<OutputId, OutputSurface>,
    lost: Arc<Mutex<Vec<OutputId>>>,
    editor: Option<EditorState>,
    editor_view: Editor,
    slide_thumbs: Option<SlideThumbState>,
    slide_thumbs_view: SlideThumbsShared,
    /// Counts the slide tile texture sets made, for their generation.
    slide_thumbs_made: u64,
    thumbnails: Vec<PendingThumbnail>,
    slide_requests: Vec<SlideRequest>,
    taps: HashMap<OutputId, Tap>,
}

impl Loop {
    fn run(mut self, rx: &Receiver<RenderMessage>, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            // New text (or the fonts) arrived from the text thread: redraw.
            if self.renderer.poll_text() {
                self.generation += 1;
                if self.renderer.fonts_loaded() {
                    self.fonts_ready.store(true, Ordering::Relaxed);
                }
            }
            let snap = self.engine.snapshot();
            self.sync_screens(&snap);
            let mut drew = self.render_due(&snap);
            drew |= self.render_editor(&snap);
            drew |= self.render_slide_thumbs(&snap);
            self.render_slide_requests(&snap);
            if drew && self.last_notify.elapsed() >= Duration::from_millis(15) {
                self.last_notify = Instant::now();
                (self.on_frame)();
            }
            self.renderer.end_frame();
            if !self.thumbnails.is_empty() || self.taps.values().any(|t| !t.pending.is_empty()) {
                let _ = self.renderer.compositor.device().poll(wgpu::PollType::Poll);
            }
            self.finish_thumbnails();
            self.finish_taps();
            // Sleep until the next screen is due, waking early for messages.
            let next = self
                .screens
                .values()
                .map(|s| s.next_due)
                .min()
                .unwrap_or_else(|| Instant::now() + Duration::from_millis(20));
            // A thumbnail or tap on its way back is checked for every 2 ms,
            // a slide waiting for its images every 20.
            let reading =
                !self.thumbnails.is_empty() || self.taps.values().any(|t| !t.pending.is_empty());
            let longest = if reading { 2 } else { 20 };
            let timeout = next
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(longest));
            if let Ok(message) = rx.recv_timeout(timeout) {
                self.handle(message);
                while let Ok(message) = rx.try_recv() {
                    self.handle(message);
                }
            }
        }
    }

    fn handle(&mut self, message: RenderMessage) {
        match message {
            RenderMessage::Tap {
                output,
                screen,
                sink,
                size,
                top_left,
            } => {
                let old = self.taps.insert(
                    output,
                    Tap {
                        screen,
                        sink,
                        size: size.filter(|[w, h]| *w > 0 && *h > 0),
                        top_left,
                        scaled: None,
                        fresh: true,
                        free: Vec::new(),
                        pending: std::collections::VecDeque::new(),
                    },
                );
                if let Some((target, _)) = old.and_then(|t| t.scaled) {
                    self.renderer.compositor.release(target);
                }
                // Not a change to draw: the tap reads what is there.
                return;
            }
            RenderMessage::Untap(output) => {
                if let Some((target, _)) = self.taps.remove(&output).and_then(|t| t.scaled) {
                    self.renderer.compositor.release(target);
                }
                return;
            }
            RenderMessage::Thumbnail {
                screen,
                width,
                reply,
            } => match self.start_thumbnail(screen, width) {
                Some((buffer, size, padded, mapped)) => self.thumbnails.push(PendingThumbnail {
                    buffer,
                    size,
                    padded,
                    mapped,
                    reply,
                }),
                None => {
                    let _ = reply.send(None);
                }
            },
            RenderMessage::SlideThumbnail {
                source,
                slide,
                width,
                reply,
            } => self.slide_requests.push(SlideRequest {
                source,
                slide,
                width,
                reply,
                since: Instant::now(),
            }),
            RenderMessage::Image {
                path,
                width,
                height,
                rgba,
            } => self.renderer.set_image(&path, width, height, &rgba),
            RenderMessage::ImageGone(path) => self.renderer.remove_image(&path),
            RenderMessage::Invalidate => self.invalidated = true,
            RenderMessage::AttachOutput {
                output,
                screen,
                surface,
                config,
            } => {
                let mut attached = OutputSurface {
                    screen,
                    surface,
                    config,
                    fresh: true,
                    stale: true,
                };
                attached.configure(self.renderer.compositor.device());
                self.outputs.insert(output, attached);
            }
            RenderMessage::ResizeOutput {
                output,
                width,
                height,
            } => {
                if let Some(o) = self.outputs.get_mut(&output)
                    && width > 0
                    && height > 0
                {
                    o.config.width = width;
                    o.config.height = height;
                    o.configure(self.renderer.compositor.device());
                    o.fresh = true;
                }
            }
            RenderMessage::DetachOutput(output) => {
                self.outputs.remove(&output);
            }
            RenderMessage::VideoFrame {
                source,
                theme,
                width,
                height,
                bgra,
            } => self
                .renderer
                .set_video_frame(source, theme, width, height, &bgra),
            RenderMessage::VideoLength {
                source,
                theme,
                duration_ms,
            } => self.renderer.set_video_length(source, theme, duration_ms),
            RenderMessage::VideoGone(source, theme) => self.renderer.remove_video(source, theme),
            RenderMessage::SlideThumbs(wanted) => {
                if self.slide_thumbs.as_ref().map(|t| t.source) != wanted {
                    if let Some(old) = self.slide_thumbs.take() {
                        for (_, target) in old.targets {
                            self.renderer.compositor.release(target);
                        }
                    }
                    *self
                        .slide_thumbs_view
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = None;
                    self.slide_thumbs = wanted.map(|source| SlideThumbState {
                        source,
                        size: [0, 0],
                        targets: Vec::new(),
                        drawn: None,
                    });
                }
            }
            RenderMessage::Editor(wanted) => {
                let current = self.editor.as_ref().map(|e| e.target);
                if current != wanted {
                    if let Some((old, _)) = self.editor.take().and_then(|e| e.canvas) {
                        self.renderer.compositor.release(old);
                    }
                    *self
                        .editor_view
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = None;
                    self.editor = wanted.map(|target| EditorState {
                        target,
                        canvas: None,
                        drawn: None,
                        wake_ms: u64::MAX,
                    });
                }
            }
        }
        self.generation += 1;
    }

    /// Creates, resizes and drops the screens' textures to match the project.
    fn sync_screens(&mut self, snap: &Snapshot) {
        let wanted: HashSet<ScreenId> = snap.project.screens.iter().map(|s| s.id).collect();
        let gone: Vec<ScreenId> = self
            .screens
            .keys()
            .filter(|id| !wanted.contains(id))
            .copied()
            .collect();
        let mut changed = !gone.is_empty();
        for id in gone {
            if let Some(s) = self.screens.remove(&id) {
                self.renderer.compositor.release(s.program);
                self.renderer.compositor.release(s.preview);
            }
        }
        for screen in &snap.project.screens {
            let size = [screen.canvas.width, screen.canvas.height];
            if self.screens.get(&screen.id).is_some_and(|s| s.size == size) {
                continue;
            }
            if let Some(old) = self.screens.remove(&screen.id) {
                self.renderer.compositor.release(old.program);
                self.renderer.compositor.release(old.preview);
            }
            let program = self.renderer.compositor.render_target(size[0], size[1]);
            let preview = self.renderer.compositor.render_target(size[0], size[1]);
            self.screens.insert(
                screen.id,
                ScreenState {
                    size,
                    program,
                    preview,
                    next_due: Instant::now(),
                    drawn: None,
                    wake_ms: u64::MAX,
                    frames: Vec::new(),
                    stats: ScreenStats::default(),
                    gpu_done: Arc::default(),
                },
            );
            changed = true;
        }
        if changed {
            self.publish_monitors();
        }
    }

    fn publish_monitors(&mut self) {
        let mut monitors = self.monitors.lock().unwrap_or_else(PoisonError::into_inner);
        monitors.clear();
        for (id, s) in &self.screens {
            let (Some(program), Some(preview)) = (
                self.renderer.compositor.gamma_view(s.program),
                self.renderer.compositor.gamma_view(s.preview),
            ) else {
                continue;
            };
            monitors.insert(
                *id,
                MonitorViews {
                    size: s.size,
                    program,
                    preview,
                    generation: s.program.raw(),
                },
            );
        }
    }

    /// Draws every screen that is due and changed. Returns whether any was drawn.
    fn render_due(&mut self, snap: &Snapshot) -> bool {
        let now = Instant::now();
        let now_ms = clock::now_ms();
        let invalidated = std::mem::take(&mut self.invalidated);
        self.renderer.set_live(now_ms, &snap.live);
        let mut drew = false;
        let mut stats = Vec::new();
        let mut drawn = Vec::new();
        for screen in &snap.project.screens {
            let fps = screen.fps.as_f64();
            let period = Duration::from_secs_f64(1.0 / fps);
            let generation = self.generation;
            let Some(state) = self.screens.get_mut(&screen.id) else {
                continue;
            };
            state.stats.target_fps = fps;
            if state.next_due > now {
                continue;
            }
            let late = now.duration_since(state.next_due);
            state.next_due = now + period;

            let live = snap.live.screen(screen.id);
            let transitioning = live.transition.is_some_and(|t| t.progress(now_ms) < 1.0);
            let key = (snap.revision, generation, transitioning);
            let up_to_date = state.drawn == Some(key)
                && !transitioning
                && !invalidated
                && now_ms < state.wake_ms;
            if up_to_date {
                continue;
            }
            // Drawing more than one frame late: count the frames skipped.
            if state.drawn.is_some() && late > period {
                state.stats.dropped += (late.as_secs_f64() / period.as_secs_f64()) as u64;
            }
            let (program, preview) = (state.program, state.preview);
            let started = Instant::now();
            self.renderer.begin_draw();
            let mut encoder = self.renderer.compositor.device().create_command_encoder(
                &wgpu::CommandEncoderDescriptor {
                    label: Some("phos frame"),
                },
            );
            self.renderer.render_program(
                &mut encoder,
                program,
                &snap.project,
                screen,
                &live,
                now_ms,
            );
            if snap.project.mode_of(screen) == Mode::Studio {
                // A cued scene shows as it will look after the take: in the
                // theme it puts on air (FB-20).
                let theme = snap.project.theme_of(live.preview, snap.live.theme);
                self.renderer.render_scene_in(
                    &mut encoder,
                    preview,
                    &snap.project,
                    screen,
                    live.preview,
                    theme,
                );
            }
            self.renderer.compositor.queue().submit([encoder.finish()]);
            let submitted = Instant::now();
            let Some(state) = self.screens.get_mut(&screen.id) else {
                continue;
            };
            let gpu_done = Arc::clone(&state.gpu_done);
            self.renderer
                .compositor
                .queue()
                .on_submitted_work_done(move || {
                    let ms = submitted.elapsed().as_secs_f64() * 1000.0;
                    *gpu_done.lock().unwrap_or_else(PoisonError::into_inner) = Some(ms);
                });
            state.drawn = Some(key);
            state.wake_ms = self.renderer.wake_ms();
            state.stats.frame_ms = started.elapsed().as_secs_f64() * 1000.0;
            if let Some(ms) = *state
                .gpu_done
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
            {
                state.stats.gpu_ms = ms;
            }
            state.frames.push(now);
            state
                .frames
                .retain(|t| now.duration_since(*t) < Duration::from_secs(1));
            drew = true;
            drawn.push(screen.id);
        }
        for (id, state) in &mut self.screens {
            state
                .frames
                .retain(|t| now.duration_since(*t) < Duration::from_secs(1));
            state.stats.fps = state.frames.len() as f64;
            stats.push((*id, state.stats));
        }
        let mut shared = self.stats.lock().unwrap_or_else(PoisonError::into_inner);
        shared.clear();
        shared.extend(stats);
        drop(shared);
        self.present_outputs(&drawn);
        self.read_taps(&drawn);
        drew
    }

    /// Starts reading back the program of every tapped screen drawn this
    /// round (or just tapped).
    fn read_taps(&mut self, drawn: &[ScreenId]) {
        let mut encoder = None;
        let mut started = Vec::new();
        for (id, tap) in &mut self.taps {
            if !tap.fresh && !drawn.contains(&tap.screen) {
                continue;
            }
            let Some(screen) = self.screens.get(&tap.screen) else {
                continue;
            };
            if tap.pending.len() >= TAP_IN_FLIGHT {
                continue;
            }
            let program = [screen.size[0].max(1), screen.size[1].max(1)];
            let compositor = &mut self.renderer.compositor;
            let encoder = encoder.get_or_insert_with(|| {
                compositor
                    .device()
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("phos taps"),
                    })
            });
            let (source, [w, h]) = match tap.size {
                Some(size) if size != program => {
                    let target = match tap.scaled {
                        Some((target, at)) if at == size => target,
                        old => {
                            if let Some((old, _)) = old {
                                compositor.release(old);
                            }
                            let target = compositor.render_target(size[0], size[1]);
                            tap.scaled = Some((target, size));
                            target
                        }
                    };
                    let Some(view) = compositor.view(target).cloned() else {
                        continue;
                    };
                    let rect = if tap.top_left {
                        [0.0, 0.0, program[0] as f32, program[1] as f32]
                    } else {
                        fit(program, size)
                    };
                    compositor.draw(
                        encoder,
                        &view,
                        crate::CANVAS_FORMAT,
                        size,
                        Some([0.0, 0.0, 0.0, 1.0]),
                        &[crate::Layer::texture(screen.program, rect)],
                    );
                    (target, size)
                }
                _ => (screen.program, program),
            };
            let Some(texture) = compositor.texture(source) else {
                continue;
            };
            tap.fresh = false;
            let padded = (w * 4).div_ceil(256) * 256;
            tap.free.retain(|(_, size)| *size == [w, h]);
            let buffer = tap.free.pop().map_or_else(
                || {
                    compositor.device().create_buffer(&wgpu::BufferDescriptor {
                        label: Some("phos tap"),
                        size: u64::from(padded) * u64::from(h),
                        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                        mapped_at_creation: false,
                    })
                },
                |(buffer, _)| buffer,
            );
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: None,
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            started.push((*id, buffer, [w, h], padded));
        }
        let Some(encoder) = encoder else {
            return;
        };
        self.renderer.compositor.queue().submit([encoder.finish()]);
        for (id, buffer, size, padded) in started {
            let (tx, mapped) = std::sync::mpsc::channel();
            buffer.map_async(wgpu::MapMode::Read, .., move |r| {
                let _ = tx.send(r);
            });
            if let Some(tap) = self.taps.get_mut(&id) {
                tap.pending.push_back(PendingRead {
                    buffer,
                    size,
                    padded,
                    mapped,
                });
            }
        }
    }

    /// Hands the read-backs the GPU has finished to their outputs, in
    /// order, without waiting for any.
    fn finish_taps(&mut self) {
        for tap in self.taps.values_mut() {
            while let Some(front) = tap.pending.front() {
                let done = match front.mapped.try_recv() {
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Ok(result) => result.is_ok(),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
                };
                let Some(read) = tap.pending.pop_front() else {
                    break;
                };
                if done {
                    let frame = read.buffer.get_mapped_range(..).ok().map(|data| {
                        let [w, h] = read.size;
                        let row = (w * 4) as usize;
                        let rgba = if row == read.padded as usize {
                            data[..row * h as usize].to_vec()
                        } else {
                            let mut rgba = Vec::with_capacity(row * h as usize);
                            for line in data.chunks(read.padded as usize).take(h as usize) {
                                rgba.extend_from_slice(&line[..row]);
                            }
                            rgba
                        };
                        TapFrame {
                            width: w,
                            height: h,
                            rgba: Arc::new(rgba),
                        }
                    });
                    if let Some(frame) = frame {
                        // A full receiver skips this frame.
                        let _ = tap.sink.try_send(frame);
                    }
                    read.buffer.unmap();
                    tap.free.push((read.buffer, read.size));
                }
            }
        }
    }

    /// Draws the canvas editor's scene or slide when it changed. Its texture
    /// follows the screen's canvas size, or the slideshow's slide size.
    fn render_editor(&mut self, snap: &Snapshot) -> bool {
        let Some(editor) = self.editor.as_mut() else {
            return false;
        };
        let size = match editor.target {
            EditTarget::Scene(screen, _) => {
                let Some(screen) = snap.project.screen(screen) else {
                    return false;
                };
                [screen.canvas.width, screen.canvas.height]
            }
            EditTarget::Slide(source, _) => {
                match snap.project.sources.get(&source).map(|s| &s.kind) {
                    Some(SourceKind::Slideshow(show)) => [show.size.width, show.size.height],
                    _ => return false,
                }
            }
        };
        let size = [size[0].max(1), size[1].max(1)];
        let target = match editor.canvas {
            Some((target, current)) if current == size => target,
            old => {
                if let Some((old, _)) = old {
                    self.renderer.compositor.release(old);
                }
                let target = self.renderer.compositor.render_target(size[0], size[1]);
                editor.canvas = Some((target, size));
                editor.drawn = None;
                let view = self
                    .renderer
                    .compositor
                    .gamma_view(target)
                    .map(|view| EditorView {
                        target: editor.target,
                        size,
                        view,
                        generation: target.raw(),
                    });
                *self
                    .editor_view
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = view;
                target
            }
        };
        let key = (snap.revision, self.generation);
        let now_ms = clock::now_ms();
        if editor.drawn == Some(key) && now_ms < editor.wake_ms {
            return false;
        }
        editor.drawn = Some(key);
        let edited = editor.target;
        self.renderer.set_live(now_ms, &snap.live);
        self.renderer.begin_draw();
        let mut encoder = self.renderer.compositor.device().create_command_encoder(
            &wgpu::CommandEncoderDescriptor {
                label: Some("phos editor"),
            },
        );
        match edited {
            EditTarget::Scene(screen, scene) => {
                if let Some(screen) = snap.project.screen(screen) {
                    self.renderer.render_scene(
                        &mut encoder,
                        target,
                        &snap.project,
                        screen,
                        Some(scene),
                    );
                }
            }
            EditTarget::Slide(source, slide) => {
                self.renderer
                    .render_slide(&mut encoder, target, &snap.project, source, slide);
            }
        }
        self.renderer.compositor.queue().submit([encoder.finish()]);
        if let Some(editor) = self.editor.as_mut() {
            editor.wake_ms = self.renderer.wake_ms();
        }
        true
    }

    /// Draws the slide tiles of the slideshow open in the Inspector when it
    /// changed (FB-10b), keeping a small texture per slide.
    fn render_slide_thumbs(&mut self, snap: &Snapshot) -> bool {
        let Some(thumbs) = self.slide_thumbs.as_mut() else {
            return false;
        };
        let Some(SourceKind::Slideshow(show)) =
            snap.project.sources.get(&thumbs.source).map(|s| &s.kind)
        else {
            return false;
        };
        let size = slide_thumb_size(show.size);
        let slides: Vec<SlideId> = show
            .slides
            .iter()
            .take(MAX_SLIDE_THUMBS)
            .map(|s| s.id)
            .collect();
        let same = thumbs.size == size
            && thumbs
                .targets
                .iter()
                .map(|(id, _)| *id)
                .eq(slides.iter().copied());
        if !same {
            // Keep the textures of slides still there at the same size.
            let mut old: HashMap<SlideId, TexId> = thumbs.targets.drain(..).collect();
            if thumbs.size != size {
                for target in old.drain().map(|(_, t)| t) {
                    self.renderer.compositor.release(target);
                }
            }
            thumbs.targets = slides
                .iter()
                .map(|id| {
                    let target = old.remove(id).unwrap_or_else(|| {
                        self.renderer.compositor.render_target(size[0], size[1])
                    });
                    (*id, target)
                })
                .collect();
            for target in old.into_values() {
                self.renderer.compositor.release(target);
            }
            thumbs.size = size;
            thumbs.drawn = None;
            self.slide_thumbs_made += 1;
            let views = thumbs
                .targets
                .iter()
                .filter_map(|(id, target)| {
                    Some((*id, self.renderer.compositor.gamma_view(*target)?))
                })
                .collect();
            *self
                .slide_thumbs_view
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(SlideThumbs {
                source: thumbs.source,
                slides: views,
                generation: self.slide_thumbs_made,
            });
        }
        // Redraw when the project changed; images and text arriving (which
        // bump the generation, as every video frame does) at most every
        // SLIDE_THUMB_EVERY.
        match thumbs.drawn {
            Some((revision, generation, _))
                if revision == snap.revision && generation == self.generation =>
            {
                return false;
            }
            Some((revision, _, at))
                if revision == snap.revision && at.elapsed() < SLIDE_THUMB_EVERY =>
            {
                return false;
            }
            _ => {}
        }
        thumbs.drawn = Some((snap.revision, self.generation, Instant::now()));
        let (source, targets) = (thumbs.source, thumbs.targets.clone());
        self.renderer.set_live(clock::now_ms(), &snap.live);
        self.renderer.begin_draw();
        let mut encoder = self.renderer.compositor.device().create_command_encoder(
            &wgpu::CommandEncoderDescriptor {
                label: Some("phos slide tiles"),
            },
        );
        for (slide, target) in targets {
            self.renderer
                .render_slide_thumb(&mut encoder, target, &snap.project, source, slide);
        }
        self.renderer.compositor.queue().submit([encoder.finish()]);
        true
    }

    /// Shows the program of every screen drawn this round on its outputs,
    /// letterboxed to keep the canvas aspect.
    fn present_outputs(&mut self, drawn: &[ScreenId]) {
        let device = self.renderer.compositor.device().clone();
        let queue = self.renderer.compositor.queue().clone();
        let mut lost = Vec::new();
        for (id, output) in &mut self.outputs {
            if !output.fresh && !drawn.contains(&output.screen) {
                continue;
            }
            let Some(screen) = self.screens.get(&output.screen) else {
                continue;
            };
            if output.stale {
                output.configure(&device);
                if output.stale {
                    output.fresh = true;
                    continue;
                }
            }
            let frame = match output.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(frame) => frame,
                wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                    output.configure(&device);
                    frame
                }
                wgpu::CurrentSurfaceTexture::Outdated => {
                    output.configure(&device);
                    continue;
                }
                wgpu::CurrentSurfaceTexture::Lost => {
                    lost.push(*id);
                    continue;
                }
                _ => continue,
            };
            output.fresh = false;
            let view = frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            let size = [output.config.width, output.config.height];
            let rect = fit(screen.size, size);
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("phos output"),
            });
            self.renderer.compositor.draw(
                &mut encoder,
                &view,
                output.config.format,
                size,
                Some([0.0, 0.0, 0.0, 1.0]),
                &[crate::Layer::texture(screen.program, rect)],
            );
            queue.submit([encoder.finish()]);
            queue.present(frame);
        }
        if !lost.is_empty() {
            for id in &lost {
                self.outputs.remove(id);
            }
            self.lost
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend(lost);
        }
    }
}

impl Loop {
    /// Scales the program down on the GPU and starts copying it out.
    /// Halving first (each step averages four pixels) keeps text smooth;
    /// one big bilinear step would skip most pixels.
    fn start_thumbnail(
        &mut self,
        screen: ScreenId,
        width: u32,
    ) -> Option<(wgpu::Buffer, [u32; 2], u32, Mapped)> {
        let state = self.screens.get(&screen)?;
        let [sw, sh] = [state.size[0].max(1), state.size[1].max(1)];
        let w = width.clamp(16, MAX_THUMBNAIL_WIDTH).min(sw);
        let h = u32::try_from((u64::from(w) * u64::from(sh) + u64::from(sw) / 2) / u64::from(sw))
            .unwrap_or(1)
            .max(1);
        let compositor = &mut self.renderer.compositor;
        let mut encoder =
            compositor
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("phos thumbnail"),
                });
        let mut source = state.program;
        let mut size = [sw, sh];
        let mut steps = Vec::new();
        while size != [w, h] {
            let next = if size[0] / 2 >= w {
                [size[0] / 2, (size[1] / 2).max(1)]
            } else {
                [w, h]
            };
            let target = compositor.render_target(next[0], next[1]);
            steps.push(target);
            let view = compositor.view(target)?.clone();
            let rect = [0.0, 0.0, next[0] as f32, next[1] as f32];
            compositor.draw(
                &mut encoder,
                &view,
                crate::CANVAS_FORMAT,
                next,
                Some([0.0, 0.0, 0.0, 1.0]),
                &[crate::Layer::texture(source, rect)],
            );
            source = target;
            size = next;
        }
        read_back(compositor, encoder, source, [w, h], steps)
    }

    /// Draws the slides the remote asked for whose images are in (or that
    /// waited long enough), and starts reading them back (FB-47).
    fn render_slide_requests(&mut self, snap: &Snapshot) {
        for request in std::mem::take(&mut self.slide_requests) {
            let found = match snap.project.sources.get(&request.source).map(|s| &s.kind) {
                Some(SourceKind::Slideshow(show)) => {
                    show.slide(request.slide).map(|slide| (show.size, slide))
                }
                _ => None,
            };
            let Some((size, slide)) = found else {
                let _ = request.reply.send(None);
                continue;
            };
            if !self.renderer.images_loaded(&snap.project, slide)
                && request.since.elapsed() < SLIDE_IMAGE_WAIT
            {
                self.slide_requests.push(request);
                continue;
            }
            let (sw, sh) = (size.width.max(1), size.height.max(1));
            let w = request.width.clamp(16, MAX_THUMBNAIL_WIDTH);
            let h =
                u32::try_from((u64::from(w) * u64::from(sh) + u64::from(sw) / 2) / u64::from(sw))
                    .unwrap_or(1)
                    .clamp(1, MAX_THUMBNAIL_WIDTH * 4);
            self.renderer.set_live(clock::now_ms(), &snap.live);
            self.renderer.begin_draw();
            let target = self.renderer.compositor.render_target(w, h);
            let mut encoder = self.renderer.compositor.device().create_command_encoder(
                &wgpu::CommandEncoderDescriptor {
                    label: Some("phos slide thumbnail"),
                },
            );
            self.renderer.render_slide_thumb(
                &mut encoder,
                target,
                &snap.project,
                request.source,
                request.slide,
            );
            match read_back(
                &mut self.renderer.compositor,
                encoder,
                target,
                [w, h],
                vec![target],
            ) {
                Some((buffer, size, padded, mapped)) => self.thumbnails.push(PendingThumbnail {
                    buffer,
                    size,
                    padded,
                    mapped,
                    reply: request.reply,
                }),
                None => {
                    let _ = request.reply.send(None);
                }
            }
        }
    }
}

/// Copies `source` (`size` pixels) into a buffer to read on the CPU,
/// submits `encoder` and releases `release` once submitted.
fn read_back(
    compositor: &mut crate::compositor::Compositor,
    mut encoder: wgpu::CommandEncoder,
    source: TexId,
    [w, h]: [u32; 2],
    release: Vec<TexId>,
) -> Option<(wgpu::Buffer, [u32; 2], u32, Mapped)> {
    let padded = (w * 4).div_ceil(256) * 256;
    let buffer = compositor.device().create_buffer(&wgpu::BufferDescriptor {
        label: Some("phos thumbnail"),
        size: u64::from(padded * h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        compositor.texture(source)?.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    compositor.queue().submit([encoder.finish()]);
    // wgpu keeps them until the submission is done.
    for target in release {
        compositor.release(target);
    }
    let (tx, mapped) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |r| {
        let _ = tx.send(r);
    });
    Some((buffer, [w, h], padded, mapped))
}

impl Loop {
    /// Sends the thumbnails the GPU has finished, without waiting for any.
    fn finish_thumbnails(&mut self) {
        self.thumbnails.retain(|pending| {
            let result = match pending.mapped.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => return true,
                Ok(Ok(())) => pending.buffer.get_mapped_range(..).ok().map(|data| {
                    let [w, h] = pending.size;
                    let row = (w * 4) as usize;
                    let mut rgba = Vec::with_capacity(row * h as usize);
                    for y in 0..h as usize {
                        let start = y * pending.padded as usize;
                        rgba.extend_from_slice(&data[start..start + row]);
                    }
                    Thumbnail {
                        width: w,
                        height: h,
                        rgba,
                    }
                }),
                Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
            };
            let _ = pending.reply.send(result);
            false
        });
    }
}

/// The largest rect with the canvas's aspect that fits in `target`, centred.
fn fit(canvas: [u32; 2], target: [u32; 2]) -> [f32; 4] {
    let (cw, ch) = (canvas[0].max(1) as f32, canvas[1].max(1) as f32);
    let (tw, th) = (target[0] as f32, target[1] as f32);
    let scale = (tw / cw).min(th / ch);
    let (w, h) = (cw * scale, ch * scale);
    [(tw - w) / 2.0, (th - h) / 2.0, w, h]
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn canvases_are_letterboxed_on_outputs() {
        assert_eq!(fit([1920, 1080], [1920, 1080]), [0.0, 0.0, 1920.0, 1080.0]);
        assert_eq!(fit([1920, 1080], [3840, 2160]), [0.0, 0.0, 3840.0, 2160.0]);
        // 16:9 on a 16:10 display: bars top and bottom.
        assert_eq!(fit([1920, 1080], [1920, 1200]), [0.0, 60.0, 1920.0, 1080.0]);
        // A wide LED wall on a 16:9 output: bars top and bottom.
        assert_eq!(fit([3840, 1080], [1920, 1080]), [0.0, 270.0, 1920.0, 540.0]);
    }
}
