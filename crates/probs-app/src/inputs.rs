//! Live inputs (M7-05, M7-06, M7-07): cameras and capture cards, screens
//! and windows, NDI sources.
//!
//! An input runs while its element is placed in a scene of any screen, so
//! its picture is there the moment its scene is taken. Its pictures go to
//! the render thread only while that scene is on a program, in a preview,
//! fading out or in the canvas editor; otherwise every new picture would
//! redraw every screen. Opening a device can take a second, so it happens
//! on a thread of its own. An input that fails or goes away is tried again
//! every two seconds, so a replugged camera comes back by itself.
//!
//! The pickers' lists (cameras, windows, NDI sources) are refreshed in the
//! background ([`Devices`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use probs_core::Snapshot;
use probs_core::clock;
use probs_core::ids::{SceneId, ScreenId, SourceId, ThemeId};
use probs_core::live::LiveState;
use probs_core::model::{Project, SourceKind};
use probs_media::VideoFrame;
use probs_media::live::{
    CameraDevice, Cameras, Capture, CaptureMode, FrameSink, OpenError, ScreenTarget, Screens,
    WindowInfo,
};
use probs_ndi_sys::{LoadError, Ndi, Received};
use probs_platform_macos::permissions::{self, Permission, Status};
use probs_render::thread::{Editor, RenderMessage};

/// How long a failed or lost input waits before it is tried again.
const RETRY: Duration = Duration::from_secs(2);
/// A camera or NDI source without a picture for this long has no signal.
const NO_SIGNAL_MS: u64 = 3000;
/// How often the pickers' lists are refreshed.
const REFRESH: Duration = Duration::from_secs(2);
/// Windows are listed while a picker asked for them in this time.
const WINDOWS_WANTED_MS: u64 = 10_000;

/// What the UI shows about an input element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InputStatus {
    Starting,
    Live {
        width: u32,
        height: u32,
    },
    /// Connected, but no picture arrives.
    NoSignal,
    /// ProBS may not capture yet: the user is asked, or said no.
    NeedsPermission(Permission),
    NotConnected,
    /// The NDI Runtime is not installed.
    NoNdiRuntime,
    /// Not placed in any scene, so not running.
    Unused,
    Failed(String),
}

pub(crate) type InputStatuses = Arc<Mutex<HashMap<SourceId, InputStatus>>>;

/// Whether this kind of element is a live input.
pub(crate) fn is_input(kind: &SourceKind) -> bool {
    matches!(
        kind,
        SourceKind::Camera { .. }
            | SourceKind::ScreenCapture { .. }
            | SourceKind::NdiIn { .. }
            | SourceKind::DeckLinkIn { .. }
    )
}

/// Where an input's pictures go: kept as the latest, and sent on to the
/// render thread while shown.
struct Feed {
    source: SourceId,
    render: Sender<RenderMessage>,
    shown: AtomicBool,
    latest: Mutex<Option<VideoFrame>>,
    /// When the last picture came (shared clock ms), 0 before the first.
    last_ms: AtomicU64,
}

impl Feed {
    fn deliver(&self, frame: VideoFrame) {
        self.last_ms
            .store(clock::now_ms().max(1), Ordering::Relaxed);
        if self.shown.load(Ordering::Relaxed) {
            self.send(&frame);
        }
        *self.latest.lock().unwrap_or_else(PoisonError::into_inner) = Some(frame);
    }

    fn send(&self, frame: &VideoFrame) {
        let _ = self.render.send(RenderMessage::VideoFrame {
            source: self.source,
            theme: ThemeId::DEFAULT,
            width: frame.width,
            height: frame.height,
            bgra: Arc::clone(&frame.bgra),
        });
    }

    fn show(&self, shown: bool) {
        let was = self.shown.swap(shown, Ordering::Relaxed);
        if shown && !was {
            let latest = self
                .latest
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if let Some(frame) = latest {
                self.send(&frame);
            }
        }
    }

    fn size(&self) -> Option<(u32, u32)> {
        self.latest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|f| (f.width, f.height))
    }

    fn sink(self: &Arc<Self>) -> FrameSink {
        let feed = Arc::clone(self);
        Arc::new(move |frame| feed.deliver(frame))
    }
}

enum State {
    Opening(Receiver<Result<Box<dyn Capture>, InputStatus>>),
    Running(Box<dyn Capture>),
    Waiting { until: Instant, why: InputStatus },
}

struct Running {
    kind: SourceKind,
    feed: Arc<Feed>,
    state: State,
    /// When it last started capturing (shared clock ms).
    since_ms: u64,
}

/// The live inputs, followed by the media thread.
pub(crate) struct Inputs {
    cameras: Arc<dyn Cameras>,
    screens: Arc<dyn Screens>,
    render: Sender<RenderMessage>,
    editor: Editor,
    statuses: InputStatuses,
    running: HashMap<SourceId, Running>,
    /// Permissions asked for in this run (macOS asks only once anyway).
    asked: HashSet<Permission>,
}

impl Inputs {
    pub(crate) fn new(
        cameras: Arc<dyn Cameras>,
        screens: Arc<dyn Screens>,
        render: Sender<RenderMessage>,
        editor: Editor,
        statuses: InputStatuses,
    ) -> Self {
        Self {
            cameras,
            screens,
            render,
            editor,
            statuses,
            running: HashMap::new(),
            asked: HashSet::new(),
        }
    }

    /// Starts and stops inputs to match the project and shows the ones on
    /// screen. Returns whether a status changed (the UI repaints then).
    pub(crate) fn follow(&mut self, snap: &Snapshot) -> bool {
        let placed = placed_inputs(&snap.project);
        let editor = self
            .editor
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|e| (e.screen, e.scene));
        let shown = shown_sources(&snap.project, &snap.live, editor);

        let stale: Vec<SourceId> = self
            .running
            .iter()
            .filter(|(id, r)| placed.get(*id) != Some(&r.kind))
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            // Dropping the capture stops it. A changed input keeps its last
            // picture until the new one comes.
            self.running.remove(&id);
            if !placed.contains_key(&id) {
                let _ = self
                    .render
                    .send(RenderMessage::VideoGone(id, ThemeId::DEFAULT));
            }
        }
        let now = Instant::now();
        for (id, kind) in &placed {
            self.running.entry(*id).or_insert_with(|| Running {
                kind: kind.clone(),
                feed: Arc::new(Feed {
                    source: *id,
                    render: self.render.clone(),
                    shown: AtomicBool::new(false),
                    latest: Mutex::new(None),
                    last_ms: AtomicU64::new(0),
                }),
                state: State::Waiting {
                    until: now,
                    why: InputStatus::Starting,
                },
                since_ms: clock::now_ms(),
            });
        }

        let ids: Vec<SourceId> = self.running.keys().copied().collect();
        for id in ids {
            self.advance(id, now);
        }
        for (id, running) in &self.running {
            running.feed.show(shown.contains(id));
        }

        // Statuses: every input element, placed or not.
        let mut statuses: HashMap<SourceId, InputStatus> = snap
            .project
            .sources
            .values()
            .filter(|s| is_input(&s.kind))
            .map(|s| (s.id, InputStatus::Unused))
            .collect();
        for (id, running) in &self.running {
            statuses.insert(*id, status(running));
        }
        let mut shared = self.statuses.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = *shared != statuses;
        *shared = statuses;
        changed
    }

    fn advance(&mut self, id: SourceId, now: Instant) {
        let Some(running) = self.running.get_mut(&id) else {
            return;
        };
        let next = match &mut running.state {
            State::Opening(result) => match result.try_recv() {
                Ok(Ok(capture)) => {
                    running.since_ms = clock::now_ms();
                    Some(State::Running(capture))
                }
                Ok(Err(why)) => Some(State::Waiting {
                    until: now + RETRY,
                    why,
                }),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(State::Waiting {
                    until: now + RETRY,
                    why: InputStatus::Failed("the input stopped".into()),
                }),
            },
            State::Running(capture) if !capture.alive() => Some(State::Waiting {
                until: now + RETRY,
                why: InputStatus::NotConnected,
            }),
            State::Running(_) => None,
            State::Waiting { until, .. } if now < *until => None,
            State::Waiting { .. } => {
                let kind = running.kind.clone();
                let sink = running.feed.sink();
                Some(match self.open(&kind, sink) {
                    Ok(result) => State::Opening(result),
                    Err(why) => State::Waiting {
                        until: now + Duration::from_secs(1),
                        why,
                    },
                })
            }
        };
        if let (Some(next), Some(running)) = (next, self.running.get_mut(&id)) {
            running.state = next;
        }
    }

    /// Starts opening an input on a thread of its own, unless something
    /// stands in its way (a permission, the NDI runtime).
    #[allow(clippy::type_complexity)]
    fn open(
        &mut self,
        kind: &SourceKind,
        sink: FrameSink,
    ) -> Result<Receiver<Result<Box<dyn Capture>, InputStatus>>, InputStatus> {
        type Opener = Box<dyn FnOnce() -> Result<Box<dyn Capture>, OpenError> + Send>;
        let opener: Opener = match kind {
            SourceKind::Camera {
                device_uid,
                name,
                format,
            } => {
                self.permitted(Permission::Camera)?;
                let cameras = Arc::clone(&self.cameras);
                let (uid, name) = (device_uid.clone(), name.clone());
                let mode = format.map(|f| CaptureMode {
                    width: f.width,
                    height: f.height,
                    fps: f.fps,
                });
                Box::new(move || cameras.open(&uid, &name, mode, sink))
            }
            SourceKind::ScreenCapture {
                display_uuid,
                window,
                cursor,
            } => {
                let target = match window {
                    Some(w) => ScreenTarget::Window {
                        app: w.app.clone(),
                        title: w.title.clone(),
                    },
                    None if display_uuid.is_empty() => return Err(InputStatus::NotConnected),
                    None => ScreenTarget::Display(display_uuid.clone()),
                };
                self.permitted(Permission::ScreenRecording)?;
                let screens = Arc::clone(&self.screens);
                let cursor = *cursor;
                Box::new(move || screens.open(&target, cursor, sink))
            }
            SourceKind::NdiIn { name } => {
                if name.is_empty() {
                    return Err(InputStatus::NotConnected);
                }
                let ndi = Ndi::load().map_err(|e| match e {
                    LoadError::Missing(_) => InputStatus::NoNdiRuntime,
                    LoadError::Unusable(why) => InputStatus::Failed(why),
                })?;
                let name = name.clone();
                Box::new(move || NdiInput::open(ndi, &name, sink))
            }
            // DeckLink inputs come with M7-03.
            _ => return Err(InputStatus::NotConnected),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("probs-input-open".into())
            .spawn(move || {
                let result = opener().map_err(|e| match e {
                    OpenError::NotConnected => InputStatus::NotConnected,
                    OpenError::Failed(why) => InputStatus::Failed(why),
                });
                let _ = tx.send(result);
            });
        match spawned {
            Ok(_) => Ok(rx),
            Err(e) => Err(InputStatus::Failed(e.to_string())),
        }
    }

    /// Whether ProBS may capture; asks once if the user has not answered.
    fn permitted(&mut self, permission: Permission) -> Result<(), InputStatus> {
        match permissions::status(permission) {
            Status::Granted => Ok(()),
            Status::NotDetermined | Status::Denied => {
                if self.asked.insert(permission) {
                    permissions::request(permission);
                }
                Err(InputStatus::NeedsPermission(permission))
            }
            Status::Restricted => Err(InputStatus::NeedsPermission(permission)),
        }
    }
}

fn status(running: &Running) -> InputStatus {
    match &running.state {
        State::Opening(_) => InputStatus::Starting,
        State::Waiting { why, .. } => why.clone(),
        State::Running(_) => {
            let now = clock::now_ms();
            let last = running.feed.last_ms.load(Ordering::Relaxed);
            // A screen only sends a picture when it changes.
            let steady = !matches!(running.kind, SourceKind::ScreenCapture { .. });
            let quiet_since = if last == 0 { running.since_ms } else { last };
            match running.feed.size() {
                _ if steady && now.saturating_sub(quiet_since) > NO_SIGNAL_MS => {
                    InputStatus::NoSignal
                }
                Some((width, height)) => InputStatus::Live { width, height },
                None => InputStatus::Starting,
            }
        }
    }
}

/// The input elements placed in a scene of any screen.
fn placed_inputs(project: &Project) -> BTreeMap<SourceId, SourceKind> {
    let mut placed = BTreeMap::new();
    for screen in &project.screens {
        for instance in screen.instances.values() {
            for item in &instance.items {
                if let Some(source) = project.sources.get(&item.source)
                    && is_input(&source.kind)
                {
                    placed.insert(source.id, source.kind.clone());
                }
            }
        }
    }
    placed
}

/// The elements of the scenes on a program, in a preview, fading out, or
/// in the canvas editor.
fn shown_sources(
    project: &Project,
    live: &LiveState,
    editor: Option<(ScreenId, SceneId)>,
) -> HashSet<SourceId> {
    let now = clock::now_ms();
    let mut shown = HashSet::new();
    for screen in &project.screens {
        let slot = live.screen(screen.id);
        let from = slot
            .transition
            .filter(|t| t.progress(now) < 1.0)
            .and_then(|t| t.from);
        let edited = editor
            .filter(|(s, _)| *s == screen.id)
            .map(|(_, scene)| scene);
        for scene in [slot.program, slot.preview, from, edited]
            .into_iter()
            .flatten()
        {
            if let Some(instance) = screen.instances.get(&scene) {
                shown.extend(
                    instance
                        .items
                        .iter()
                        .filter(|i| i.visible)
                        .map(|i| i.source),
                );
            }
        }
    }
    shown
}

/// An NDI source received on a thread of its own. NDI reconnects by
/// itself when the source comes back, so it never reports itself gone.
struct NdiInput {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl NdiInput {
    fn open(ndi: Arc<Ndi>, name: &str, sink: FrameSink) -> Result<Box<dyn Capture>, OpenError> {
        let receiver = probs_ndi_sys::Receiver::new(ndi, name, "ProBS")
            .ok_or_else(|| OpenError::Failed("NDI could not receive".into()))?;
        let stop = Arc::new(AtomicBool::new(false));
        let running = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("probs-ndi-in".into())
            .spawn(move || {
                while !running.load(Ordering::Relaxed) {
                    if let Received::Video(frame) = receiver.capture(100)
                        && let Some(bgra) = frame.to_bgra()
                    {
                        sink(VideoFrame {
                            pts_ms: 0,
                            width: frame.width(),
                            height: frame.height(),
                            bgra: Arc::new(bgra),
                        });
                    }
                }
            })
            .map_err(|e| OpenError::Failed(e.to_string()))?;
        Ok(Box::new(Self {
            stop,
            thread: Some(thread),
        }))
    }
}

impl Capture for NdiInput {}

impl Drop for NdiInput {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// What the input pickers offer, refreshed in the background.
#[derive(Clone, Debug, Default)]
pub(crate) struct Devices {
    pub(crate) cameras: Vec<CameraDevice>,
    /// The windows that can be captured, once a picker asked; or why not.
    pub(crate) windows: Option<Result<Vec<WindowInfo>, String>>,
    /// The NDI sources seen on the network; `None` without the runtime.
    pub(crate) ndi_sources: Option<Vec<String>>,
}

/// The pickers' lists, kept current by a thread of their own.
pub(crate) struct DeviceLists {
    current: Arc<Mutex<Arc<Devices>>>,
    windows_asked: Arc<AtomicU64>,
}

impl DeviceLists {
    pub(crate) fn start(cameras: Arc<dyn Cameras>, screens: Arc<dyn Screens>) -> Self {
        let current: Arc<Mutex<Arc<Devices>>> = Arc::default();
        let windows_asked = Arc::new(AtomicU64::new(0));
        let shared = Arc::downgrade(&current);
        let asked = Arc::clone(&windows_asked);
        let _ = std::thread::Builder::new()
            .name("probs-devices".into())
            .spawn(move || {
                let mut finder: Option<probs_ndi_sys::Finder> = None;
                loop {
                    let Some(current) = shared.upgrade() else {
                        break;
                    };
                    if finder.is_none()
                        && let Ok(ndi) = Ndi::load()
                    {
                        finder = probs_ndi_sys::Finder::new(ndi);
                    }
                    let previous = current
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .clone();
                    let wanted = clock::now_ms().saturating_sub(asked.load(Ordering::Relaxed))
                        < WINDOWS_WANTED_MS;
                    let windows = if !wanted {
                        previous.windows.clone()
                    } else if permissions::status(Permission::ScreenRecording) == Status::Granted {
                        Some(screens.windows())
                    } else {
                        Some(Err(String::new()))
                    };
                    let devices = Devices {
                        cameras: cameras.list(),
                        windows,
                        ndi_sources: finder.as_ref().map(probs_ndi_sys::Finder::sources),
                    };
                    *current.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(devices);
                    drop(current);
                    std::thread::sleep(REFRESH);
                }
            });
        Self {
            current,
            windows_asked,
        }
    }

    pub(crate) fn get(&self) -> Arc<Devices> {
        self.current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// A picker shows windows: list them for the next while.
    pub(crate) fn want_windows(&self) {
        self.windows_asked.store(clock::now_ms(), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use probs_core::Command;

    #[test]
    fn inputs_run_when_placed_and_show_when_on_screen() {
        let engine = probs_core::Engine::start(
            Project::default(),
            None,
            probs_core::EngineConfig::default(),
        );
        let handle = engine.handle();
        let run = |json: &str| {
            let command: Command = serde_json::from_str(json).expect("a command");
            handle
                .execute(command, probs_core::Origin::Api)
                .expect("applied");
        };
        for json in [
            r#"{"type":"screen.create","name":"Main","width":1920,"height":1080}"#,
            r#"{"type":"scene.create","name":"Camera"}"#,
            r#"{"type":"scene.create","name":"Black"}"#,
            r#"{"type":"source.create","name":"Cam","kind":{"type":"camera","device_uid":"x"}}"#,
        ] {
            run(json);
        }
        let snap = handle.snapshot();
        let id = snap
            .project
            .sources
            .values()
            .find(|s| s.name == "Cam")
            .map(|s| s.id);
        let id = id.expect("created");
        assert!(placed_inputs(&snap.project).is_empty());
        run(r#"{"type":"item.add","screen":"Main","scene":"Camera","source":"Cam"}"#);
        run(r#"{"type":"scene.take","scene":"Black"}"#);
        let snap = handle.snapshot();
        assert!(placed_inputs(&snap.project).contains_key(&id));
        let screen = snap.project.screens[0].id;
        let camera = snap
            .project
            .scenes
            .iter()
            .find(|s| s.name == "Camera")
            .map(|s| s.id);
        assert!(!shown_sources(&snap.project, &snap.live, None).contains(&id));
        let editing = camera.map(|scene| (screen, scene));
        assert!(shown_sources(&snap.project, &snap.live, editing).contains(&id));
        run(r#"{"type":"scene.take","scene":"Camera"}"#);
        let snap = handle.snapshot();
        assert!(shown_sources(&snap.project, &snap.live, None).contains(&id));
    }
}
