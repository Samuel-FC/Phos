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
use probs_core::clock;
use probs_core::ids::ScreenId;
use probs_core::model::Mode;
use probs_core::{EngineHandle, Snapshot};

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

pub type Monitors = Arc<Mutex<HashMap<ScreenId, MonitorViews>>>;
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
}

/// A running render thread; dropping it stops the thread.
pub struct RenderThread {
    tx: Sender<RenderMessage>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    pub monitors: Monitors,
    pub stats: Stats,
    fonts_ready: Arc<AtomicBool>,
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
        let stats: Stats = Arc::default();
        let fonts_ready = Arc::new(AtomicBool::new(false));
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
        };
        let thread_stop = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("probs-render".into())
            .spawn(move || state.run(&rx, &thread_stop))
            .ok();
        Self {
            tx,
            stop,
            thread,
            monitors,
            stats,
            fonts_ready,
        }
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
    frames: Vec<Instant>,
    stats: ScreenStats,
    gpu_done: Arc<Mutex<Option<f64>>>,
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
}

impl Loop {
    fn run(mut self, rx: &Receiver<RenderMessage>, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            if !self.fonts_ready.load(Ordering::Relaxed) && self.renderer.poll_fonts() {
                self.fonts_ready.store(true, Ordering::Relaxed);
                self.generation += 1;
            }
            let snap = self.engine.snapshot();
            self.sync_screens(&snap);
            let drew = self.render_due(&snap);
            if drew && self.last_notify.elapsed() >= Duration::from_millis(15) {
                self.last_notify = Instant::now();
                (self.on_frame)();
            }
            self.renderer.end_frame();
            // Sleep until the next screen is due, waking early for messages.
            let next = self
                .screens
                .values()
                .map(|s| s.next_due)
                .min()
                .unwrap_or_else(|| Instant::now() + Duration::from_millis(20));
            let timeout = next
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(20));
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
            RenderMessage::Image {
                path,
                width,
                height,
                rgba,
            } => self.renderer.set_image(&path, width, height, &rgba),
            RenderMessage::ImageGone(path) => self.renderer.remove_image(&path),
            RenderMessage::Invalidate => self.invalidated = true,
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
                self.renderer.compositor.remove(s.program);
                self.renderer.compositor.remove(s.preview);
            }
        }
        for screen in &snap.project.screens {
            let size = [screen.canvas.width, screen.canvas.height];
            if self.screens.get(&screen.id).is_some_and(|s| s.size == size) {
                continue;
            }
            if let Some(old) = self.screens.remove(&screen.id) {
                self.renderer.compositor.remove(old.program);
                self.renderer.compositor.remove(old.preview);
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
        let mut drew = false;
        let mut stats = Vec::new();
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
            let up_to_date = state.drawn == Some(key) && !transitioning && !invalidated;
            if up_to_date {
                continue;
            }
            // Drawing more than one frame late: count the frames skipped.
            if state.drawn.is_some() && late > period {
                state.stats.dropped += (late.as_secs_f64() / period.as_secs_f64()) as u64;
            }
            let (program, preview) = (state.program, state.preview);
            let started = Instant::now();
            let mut encoder = self.renderer.compositor.device().create_command_encoder(
                &wgpu::CommandEncoderDescriptor {
                    label: Some("probs frame"),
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
                self.renderer.render_scene(
                    &mut encoder,
                    preview,
                    &snap.project,
                    screen,
                    live.preview,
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
        drew
    }
}
