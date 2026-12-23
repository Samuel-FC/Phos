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
//!
//! Sound (M7-08): every input has a [`LiveVoice`] that the sound side
//! attaches to the buses of the screens it is on air on, when its "Play its
//! sound" is on. An NDI source brings its sound with its pictures; a camera
//! records a Mac sound input (the one with its name, or the one chosen),
//! which needs the Microphone permission.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use phos_core::Snapshot;
use phos_core::clock;
use phos_core::ids::{SourceId, ThemeId};
use phos_core::live::LiveState;
use phos_core::model::{Project, SourceKind};
use phos_media::VideoFrame;
use phos_media::audio::{LiveVoice, Resampler};
use phos_media::live::{
    CameraDevice, Cameras, Capture, CaptureMode, FrameSink, OpenError, ScreenTarget, Screens,
    WindowInfo,
};
use phos_ndi_sys::{LoadError, Ndi, Received};
use phos_platform_macos::audio::{self as mac_audio, AudioDevice, InputStream};
use phos_platform_macos::permissions::{self, Permission, Status};
use phos_render::thread::{EditTarget, Editor, RenderMessage};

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
    /// Phos may not capture yet: the user is asked, or said no.
    NeedsPermission(Permission),
    NotConnected,
    /// The NDI Runtime is not installed.
    NoNdiRuntime,
    /// Not placed in any scene, so not running.
    Unused,
    /// A live video element without its input yet (FB-21).
    NoInput,
    Failed(String),
}

pub(crate) type InputStatuses = Arc<Mutex<HashMap<SourceId, InputStatus>>>;

/// How a camera's sound is doing, while it plays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SoundIn {
    /// Recording this sound input (its name).
    Recording(String),
    /// No sound input has the camera's name (or the chosen one is gone).
    NoInput,
    NeedsPermission,
    Failed(String),
}

pub(crate) type SoundStatuses = Arc<Mutex<HashMap<SourceId, SoundIn>>>;

/// Whether this kind of element is a live input.
pub(crate) fn is_input(kind: &SourceKind) -> bool {
    kind.is_live_video()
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
    /// Its sound, played where the sound side attaches it.
    voice: Arc<LiveVoice>,
    /// A camera's sound input, while its sound plays.
    mic: Option<Mic>,
}

/// A camera's sound input (M7-08).
enum Mic {
    Recording {
        /// The `sound_input` it was opened for (empty: by name).
        chosen: String,
        uid: String,
        name: String,
        _stream: InputStream,
    },
    Waiting {
        until: Instant,
        why: SoundIn,
    },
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
    sounds: SoundStatuses,
    /// The sound inputs, read when a camera's sound needs one.
    sound_inputs: Option<(Instant, Vec<AudioDevice>)>,
}

impl Inputs {
    pub(crate) fn new(
        cameras: Arc<dyn Cameras>,
        screens: Arc<dyn Screens>,
        render: Sender<RenderMessage>,
        editor: Editor,
        statuses: InputStatuses,
        sounds: SoundStatuses,
    ) -> Self {
        Self {
            cameras,
            screens,
            render,
            editor,
            statuses,
            running: HashMap::new(),
            asked: HashSet::new(),
            sounds,
            sound_inputs: None,
        }
    }

    /// Every running input's sound, for the sound side to place.
    pub(crate) fn voices(&self) -> HashMap<SourceId, Arc<LiveVoice>> {
        self.running
            .iter()
            .map(|(id, r)| (*id, Arc::clone(&r.voice)))
            .collect()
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
            .map(|e| e.target);
        let shown = shown_sources(&snap.project, &snap.live, editor);

        // Only a change to the picture restarts an input; its sound
        // settings change in place.
        let stale: Vec<SourceId> = self
            .running
            .iter()
            .filter(|(id, r)| placed.get(*id).map(picture) != Some(picture(&r.kind)))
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
            if let Some(running) = self.running.get_mut(id) {
                running.kind.clone_from(kind);
            }
            self.running.entry(*id).or_insert_with(|| Running {
                kind: kind.clone(),
                voice: LiveVoice::new(),
                mic: None,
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
        self.follow_mics(now);

        // Statuses: every input element, placed or not.
        let mut statuses: HashMap<SourceId, InputStatus> = snap
            .project
            .sources
            .values()
            .filter(|s| is_input(&s.kind))
            .map(|s| {
                let status = if matches!(s.kind, SourceKind::NoInput { .. }) {
                    InputStatus::NoInput
                } else {
                    InputStatus::Unused
                };
                (s.id, status)
            })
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
                let voice = Arc::clone(&running.voice);
                Some(match self.open(&kind, sink, &voice) {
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

    /// Records the sound input of each camera whose sound plays; stops the
    /// others.
    fn follow_mics(&mut self, now: Instant) {
        let mut sounds = HashMap::new();
        let ids: Vec<SourceId> = self.running.keys().copied().collect();
        for id in ids {
            let Some(running) = self.running.get(&id) else {
                continue;
            };
            let SourceKind::Camera {
                name,
                sound: true,
                sound_input,
                ..
            } = &running.kind
            else {
                if let Some(running) = self.running.get_mut(&id) {
                    running.mic = None;
                }
                continue;
            };
            if !running.voice.wanted() {
                if let Some(running) = self.running.get_mut(&id) {
                    running.mic = None;
                }
                continue;
            }
            let (camera, chosen) = (name.clone(), sound_input.clone());
            let voice = Arc::clone(&running.voice);
            let recording = match &running.mic {
                Some(Mic::Recording {
                    chosen: was, uid, ..
                }) => Some((*was == chosen, uid.clone())),
                _ => None,
            };
            let waiting = matches!(&running.mic, Some(Mic::Waiting { until, .. }) if now < *until);
            let keep = match recording {
                Some((same, uid)) => same && self.input_connected(&uid, now),
                None => waiting,
            };
            if !keep {
                let mic = self.open_mic(&camera, &chosen, &voice, now);
                if let Some(running) = self.running.get_mut(&id) {
                    running.mic = Some(mic);
                }
            }
            let status = match self.running.get(&id).and_then(|r| r.mic.as_ref()) {
                Some(Mic::Recording { name, .. }) => SoundIn::Recording(name.clone()),
                Some(Mic::Waiting { why, .. }) => why.clone(),
                None => continue,
            };
            sounds.insert(id, status);
        }
        *self.sounds.lock().unwrap_or_else(PoisonError::into_inner) = sounds;
    }

    fn open_mic(
        &mut self,
        camera: &str,
        chosen: &str,
        voice: &Arc<LiveVoice>,
        now: Instant,
    ) -> Mic {
        let wait = |why| Mic::Waiting {
            until: now + RETRY,
            why,
        };
        let inputs = self.sound_inputs(now, true);
        let Some(input) = sound_input_for(&inputs, camera, chosen) else {
            return wait(SoundIn::NoInput);
        };
        if self.permitted(Permission::Microphone).is_err() {
            return wait(SoundIn::NeedsPermission);
        }
        match mac_audio::record(&input.uid, Arc::clone(voice)) {
            Ok(stream) => {
                tracing::info!(input = %input.name, "recording a camera's sound");
                Mic::Recording {
                    chosen: chosen.to_owned(),
                    uid: input.uid.clone(),
                    name: input.name.clone(),
                    _stream: stream,
                }
            }
            Err(why) => {
                tracing::warn!(input = %input.name, %why, "cannot record the sound input");
                wait(SoundIn::Failed(why))
            }
        }
    }

    /// Whether the sound input `uid` is still connected (read every few
    /// seconds).
    fn input_connected(&mut self, uid: &str, now: Instant) -> bool {
        self.sound_inputs(now, false).iter().any(|d| d.uid == uid)
    }

    /// The sound inputs, read again when older than [`REFRESH`] (or, with
    /// `fresh`, always: a camera looks for its input).
    fn sound_inputs(&mut self, now: Instant, fresh: bool) -> Vec<AudioDevice> {
        let stale = self
            .sound_inputs
            .as_ref()
            .is_none_or(|(at, _)| fresh || now.duration_since(*at) >= REFRESH);
        if stale {
            self.sound_inputs = Some((now, mac_audio::input_devices()));
        }
        self.sound_inputs
            .as_ref()
            .map(|(_, list)| list.clone())
            .unwrap_or_default()
    }

    /// Starts opening an input on a thread of its own, unless something
    /// stands in its way (a permission, the NDI runtime).
    #[allow(clippy::type_complexity)]
    fn open(
        &mut self,
        kind: &SourceKind,
        sink: FrameSink,
        voice: &Arc<LiveVoice>,
    ) -> Result<Receiver<Result<Box<dyn Capture>, InputStatus>>, InputStatus> {
        type Opener = Box<dyn FnOnce() -> Result<Box<dyn Capture>, OpenError> + Send>;
        let opener: Opener = match kind {
            SourceKind::Camera {
                device_uid,
                name,
                format,
                ..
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
                sound,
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
                // Its sound is set up when it starts (a change restarts it).
                let sound: Option<phos_media::SoundSink> = sound.then(|| {
                    let voice = Arc::clone(voice);
                    Arc::new(move |samples: &[f32]| {
                        if voice.wanted() {
                            voice.push(samples);
                        }
                    }) as phos_media::SoundSink
                });
                Box::new(move || screens.open(&target, cursor, sink, sound))
            }
            SourceKind::NdiIn { name, .. } => {
                if name.is_empty() {
                    return Err(InputStatus::NotConnected);
                }
                let ndi = Ndi::load().map_err(|e| match e {
                    LoadError::Missing(_) => InputStatus::NoNdiRuntime,
                    LoadError::Unusable(why) => InputStatus::Failed(why),
                })?;
                let name = name.clone();
                let voice = Arc::clone(voice);
                Box::new(move || NdiInput::open(ndi, &name, sink, voice))
            }
            SourceKind::DeckLinkIn { device, .. } => {
                if device.is_empty() {
                    return Err(InputStatus::NotConnected);
                }
                let api = phos_decklink_sys::DeckLink::load()
                    .map_err(|e| InputStatus::Failed(e.to_string()))?;
                let (device, voice) = (device.clone(), Arc::clone(voice));
                Box::new(move || crate::decklink::open_input(&api, &device, sink, voice))
            }
            _ => return Err(InputStatus::NotConnected),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("phos-input-open".into())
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

    /// Whether Phos may capture; asks once if the user has not answered.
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

/// What decides an input's picture: its kind without the sound settings.
fn picture(kind: &SourceKind) -> SourceKind {
    let mut kind = kind.clone();
    match &mut kind {
        SourceKind::Camera {
            sound, sound_input, ..
        } => {
            *sound = false;
            sound_input.clear();
        }
        SourceKind::NdiIn { sound, .. } | SourceKind::DeckLinkIn { sound, .. } => *sound = false,
        // A screen capture's sound is set up when it starts.
        _ => {}
    }
    kind
}

/// The sound input for a camera: the chosen one, else the one with the
/// camera's name (a capture card's sound has its name; a name that starts
/// with the other's counts, "Cam Link 4K" and "Cam Link 4K Audio").
fn sound_input_for<'a>(
    inputs: &'a [AudioDevice],
    camera: &str,
    chosen: &str,
) -> Option<&'a AudioDevice> {
    if !chosen.is_empty() {
        return inputs.iter().find(|d| d.uid == chosen);
    }
    let camera = camera.trim().to_lowercase();
    if camera.is_empty() {
        return None;
    }
    inputs
        .iter()
        .find(|d| d.name.trim().to_lowercase() == camera)
        .or_else(|| {
            inputs.iter().find(|d| {
                let name = d.name.trim().to_lowercase();
                !name.is_empty() && (name.starts_with(&camera) || camera.starts_with(&name))
            })
        })
}

/// The input elements placed in a scene of any screen.
fn placed_inputs(project: &Project) -> BTreeMap<SourceId, SourceKind> {
    let mut placed = BTreeMap::new();
    for screen in &project.screens {
        for instance in screen.instances.values() {
            for item in &instance.items {
                if let Some(source) = project.sources.get(&item.source)
                    && is_input(&source.kind)
                    && !matches!(source.kind, SourceKind::NoInput { .. })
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
    editor: Option<EditTarget>,
) -> HashSet<SourceId> {
    let now = clock::now_ms();
    let mut shown = HashSet::new();
    let mut add = |items: &[phos_core::model::SceneItem]| {
        shown.extend(items.iter().filter(|i| i.visible).map(|i| i.source));
        // The layers of the slides shown and the next one (FB-10).
        shown.extend(
            phos_core::live::slide_layers(project, live, items, now, true)
                .into_iter()
                .map(|i| i.source),
        );
    };
    for screen in &project.screens {
        let slot = live.screen(screen.id);
        let from = slot
            .transition
            .filter(|t| t.progress(now) < 1.0)
            .and_then(|t| t.from);
        let edited = match editor {
            Some(EditTarget::Scene(s, scene)) if s == screen.id => Some(scene),
            _ => None,
        };
        for scene in [slot.program, slot.preview, from, edited]
            .into_iter()
            .flatten()
        {
            if let Some(instance) = screen.instances.get(&scene) {
                add(&instance.items);
            }
        }
    }
    // A slide in the canvas editor shows its live inputs.
    if let Some(EditTarget::Slide(source, slide)) = editor
        && let Some(phos_core::model::SourceKind::Slideshow(show)) =
            project.sources.get(&source).map(|s| &s.kind)
        && let Some(slide) = show.slide(slide)
    {
        shown.extend(slide.items().iter().filter(|i| i.visible).map(|i| i.source));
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
    fn open(
        ndi: Arc<Ndi>,
        name: &str,
        sink: FrameSink,
        voice: Arc<LiveVoice>,
    ) -> Result<Box<dyn Capture>, OpenError> {
        let receiver = phos_ndi_sys::Receiver::new(ndi, name, "Phos")
            .ok_or_else(|| OpenError::Failed("NDI could not receive".into()))?;
        let stop = Arc::new(AtomicBool::new(false));
        let running = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("phos-ndi-in".into())
            .spawn(move || {
                let mut resampler = Resampler::new();
                while !running.load(Ordering::Relaxed) {
                    match receiver.capture(100, voice.wanted()) {
                        Received::Video(frame) => {
                            if let Some(bgra) = frame.to_bgra() {
                                sink(VideoFrame {
                                    pts_ms: 0,
                                    width: frame.width(),
                                    height: frame.height(),
                                    bgra: Arc::new(bgra),
                                });
                            }
                        }
                        Received::Audio(sound) => {
                            let planes: Vec<&[f32]> = (0..sound.channels().min(2))
                                .filter_map(|c| sound.channel(c))
                                .collect();
                            voice.push(resampler.planar(&planes, sound.rate()));
                        }
                        Received::Nothing | Received::Error => {}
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
    /// The Mac's sound inputs (a camera's sound, M7-08).
    pub(crate) sound_inputs: Vec<AudioDevice>,
    /// Desktop Video and its DeckLink connectors (inputs and outputs).
    pub(crate) decklink: crate::decklink::Driver,
}

/// The pickers' lists, kept current by a thread of their own.
pub(crate) struct DeviceLists {
    current: Arc<Mutex<Arc<Devices>>>,
    windows_asked: Arc<AtomicU64>,
    /// Dropped to end the thread.
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl DeviceLists {
    /// Tells the thread to end, and hands it over to wait for: it asks the
    /// DeckLink driver, NDI and the cameras, which must not happen while the
    /// process ends (FB-64).
    pub(crate) fn stop(&mut self) -> Option<JoinHandle<()>> {
        self.stop = None;
        self.thread.take()
    }

    pub(crate) fn start(cameras: Arc<dyn Cameras>, screens: Arc<dyn Screens>) -> Self {
        let current: Arc<Mutex<Arc<Devices>>> = Arc::default();
        let windows_asked = Arc::new(AtomicU64::new(0));
        let shared = Arc::downgrade(&current);
        let asked = Arc::clone(&windows_asked);
        let (stop, stopped) = crossbeam_channel::bounded::<()>(0);
        let thread = std::thread::Builder::new()
            .name("phos-devices".into())
            .spawn(move || {
                let mut finder: Option<phos_ndi_sys::Finder> = None;
                loop {
                    let Some(current) = shared.upgrade() else {
                        break;
                    };
                    if finder.is_none()
                        && let Ok(ndi) = Ndi::load()
                    {
                        finder = phos_ndi_sys::Finder::new(ndi);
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
                        ndi_sources: finder.as_ref().map(phos_ndi_sys::Finder::sources),
                        sound_inputs: mac_audio::input_devices(),
                        decklink: crate::decklink::Driver::current(),
                    };
                    *current.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(devices);
                    drop(current);
                    if stopped.recv_timeout(REFRESH)
                        == Err(crossbeam_channel::RecvTimeoutError::Disconnected)
                    {
                        break;
                    }
                }
            });
        Self {
            current,
            windows_asked,
            stop: Some(stop),
            thread: thread.ok(),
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
    use phos_core::Command;

    #[test]
    fn a_camera_finds_its_sound_input_by_name() {
        let device = |uid: &str, name: &str| AudioDevice {
            uid: uid.into(),
            name: name.into(),
            channels: 2,
        };
        let inputs = [
            device("mic", "MacBook Pro Microphone"),
            device("card", "Cam Link 4K Audio"),
            device("hd60", "Game Capture HD60 X"),
        ];
        let find = |camera: &str, chosen: &str| {
            sound_input_for(&inputs, camera, chosen).map(|d| d.uid.clone())
        };
        assert_eq!(find("Game Capture HD60 X", ""), Some("hd60".into()));
        assert_eq!(find("Cam Link 4K", ""), Some("card".into()));
        assert_eq!(find("FaceTime HD Camera", ""), None);
        assert_eq!(find("FaceTime HD Camera", "mic"), Some("mic".into()));
        assert_eq!(find("Cam Link 4K", "gone"), None);
        // Sound settings do not restart the picture; a screen's do.
        let camera = |sound| SourceKind::Camera {
            device_uid: "c".into(),
            name: "C".into(),
            format: None,
            sound,
            sound_input: String::new(),
        };
        assert_eq!(picture(&camera(true)), picture(&camera(false)));
        let capture = |sound| SourceKind::ScreenCapture {
            display_uuid: "d".into(),
            window: None,
            cursor: false,
            sound,
        };
        assert_ne!(picture(&capture(true)), picture(&capture(false)));
    }

    #[test]
    fn inputs_run_when_placed_and_show_when_on_screen() {
        let engine =
            phos_core::Engine::start(Project::default(), None, phos_core::EngineConfig::default());
        let handle = engine.handle();
        let run = |json: &str| {
            let command: Command = serde_json::from_str(json).expect("a command");
            handle
                .execute(command, phos_core::Origin::Api)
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
        let editing = camera.map(|scene| EditTarget::Scene(screen, scene));
        assert!(shown_sources(&snap.project, &snap.live, editing).contains(&id));
        run(r#"{"type":"scene.take","scene":"Camera"}"#);
        let snap = handle.snapshot();
        assert!(shown_sources(&snap.project, &snap.live, None).contains(&id));
    }
}
