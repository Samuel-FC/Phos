//! Connects the image loader to the engine and the render thread (M2-05):
//! the images the project uses are decoded (ImageIO), kept current when
//! their files change, and handed to the render thread; their status
//! (missing, online-only, unreadable) is shown in the UI.
//!
//! Slideshow folders (M2-12) are listed and watched; what a followed folder
//! holds goes to the engine (`slideshow.folder_sync`), which keeps a slide
//! per image. Of a slideshow's own images only the slides around the one
//! shown are decoded, so a folder of hundreds of photos costs a handful of
//! textures.
//!
//! Videos (M2-06) get one player per source while a scene with them is on a
//! program, a preview or fading out (or a slide with them is shown or next,
//! FB-10); the player follows the video's position in the live state.
//!
//! What only this side knows about slideshows (how long an
//! until-its-video-ends slide's video plays) is reported to the engine
//! with `slideshow.facts`.
//!
//! Live inputs (M7, [`crate::inputs`]), NDI outputs ([`crate::ndi_out`]) and
//! DeckLink outputs ([`crate::decklink`])
//! follow the project on the same thread.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use phos_core::clock;
use phos_core::command::Ref;
use phos_core::ids::{OutputId, ScreenId, SlideId, SourceId, ThemeId};
use phos_core::live::{LiveState, SlideFacts};
use phos_core::model::{Project, SourceKind};
use phos_core::slideshow::{SlideContent, SlideTime};
use phos_core::{Command, Origin, Snapshot};
use phos_media::audio::Peaks;
use phos_media::video::PlayheadFn;
use phos_media::{Listing, Playhead, SlideFolders, VideoEvent, VideoOpener, VideoPlayer};
use phos_platform_macos::audio::AudioDevice;

use crate::decklink::{DeckLinkOutStatus, DeckLinkOutStatuses, DeckLinkOutputs};
use crate::inputs::{
    DeviceLists, Devices, InputStatus, InputStatuses, Inputs, SoundIn, SoundStatuses,
};
use crate::live_sound::LiveSounds;
use crate::ndi_out::{NdiOutStatus, NdiOutStatuses, NdiOutputs};
use crate::sound::{Levels, Sound};
use crate::stream_out::{StreamOutStatus, StreamOutStatuses, Streams};

use crossbeam_channel::Sender;
use phos_core::EngineHandle;
use phos_media::{ImageDecoder, ImageLoader, MediaStatus, MediaUpdate};
use phos_render::Renderer;
use phos_render::thread::{Editor, RenderMessage};
use winit::event_loop::EventLoopProxy;

use crate::shell::UserEvent;

/// How often the follower looks again without a project change, so the
/// slides ahead are decoded as slideshows move on.
const FOLLOW_EVERY: Duration = Duration::from_millis(500);

/// What the UI shows about a video or audio element: its length, or why it
/// does not play.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PlayStatus {
    Ready { duration_ms: u64 },
    Failed(String),
}

pub(crate) type PlayStatuses = Arc<Mutex<HashMap<SourceId, PlayStatus>>>;

/// Each sounding element's meter, shared with the UI (L-02).
type SourceMeters = Arc<Mutex<HashMap<SourceId, Arc<dyn Peaks>>>>;

pub(crate) struct Media {
    loader: Arc<ImageLoader>,
    /// Owns the folder watcher; the follower thread holds it weakly.
    _folders: Arc<SlideFolders>,
    shapes: Arc<MediaShapes>,
    videos: PlayStatuses,
    audio_devices: Arc<Mutex<Vec<AudioDevice>>>,
    levels: Levels,
    inputs: InputStatuses,
    input_sounds: SoundStatuses,
    /// How each Live sound element's input is doing (FB-41).
    live_sounds: SoundStatuses,
    /// Each sounding element's meter (L-02): the files playing, the live
    /// inputs with their sound on, and the Live sound elements.
    source_meters: SourceMeters,
    /// The slideshow whose slide tiles show (FB-10b), and the slide being
    /// edited: their images are decoded too.
    slide_tiles: Arc<Mutex<Option<SlideTilesFor>>>,
    ndi_outputs: NdiOutStatuses,
    decklink_outputs: DeckLinkOutStatuses,
    streams: StreamOutStatuses,
    devices: DeviceLists,
    /// Dropped to end the follower thread.
    stop: Option<Sender<()>>,
    follower: Option<JoinHandle<()>>,
}

/// How long quitting waits for the media to stop. Longer than a DeckLink
/// output (1 s) and a stream take to end.
const STOP_WITHIN: Duration = Duration::from_secs(5);

/// Quitting waits until the outputs, inputs and streams have really stopped
/// (FB-64): the follower thread owns them. A DeckLink output still playing
/// while the process ends has its driver call into what is already gone,
/// which macOS reports as a crash.
impl Drop for Media {
    fn drop(&mut self) {
        self.stop = None;
        let threads = [self.follower.take(), self.devices.stop()];
        let started = Instant::now();
        for thread in threads.into_iter().flatten() {
            if !joined_within(thread, STOP_WITHIN.saturating_sub(started.elapsed())) {
                tracing::warn!("the media did not stop in time");
            }
        }
    }
}

/// Waits for `thread` to end, at most `limit`: a driver that hangs must not
/// keep the app from quitting. Returns whether it ended.
fn joined_within(thread: JoinHandle<()>, limit: Duration) -> bool {
    let started = Instant::now();
    while !thread.is_finished() {
        if started.elapsed() >= limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    thread.join().is_ok()
}

impl Media {
    pub(crate) fn start(
        engine: &EngineHandle,
        render: Sender<RenderMessage>,
        editor: Editor,
        repaint: EventLoopProxy<UserEvent>,
        wanted_slides: crate::api_host::WantedSlides,
    ) -> Self {
        let decoder: Arc<dyn ImageDecoder> = Arc::new(phos_platform_macos::image::ImageIo);
        let cameras: Arc<dyn phos_media::Cameras> =
            Arc::new(phos_platform_macos::camera::AvCameras);
        let screens: Arc<dyn phos_media::Screens> =
            Arc::new(phos_platform_macos::screen::ScreenCaptureKit);
        let input_statuses: InputStatuses = Arc::default();
        let sound_statuses: SoundStatuses = Arc::default();
        let ndi_statuses: NdiOutStatuses = Arc::default();
        let decklink_statuses: DeckLinkOutStatuses = Arc::default();
        let stream_statuses: StreamOutStatuses = Arc::default();
        let devices = DeviceLists::start(Arc::clone(&cameras), Arc::clone(&screens));
        let mut inputs = Inputs::new(
            cameras,
            screens,
            render.clone(),
            editor,
            Arc::clone(&input_statuses),
            Arc::clone(&sound_statuses),
        );
        let live_statuses: SoundStatuses = Arc::default();
        let source_meters: SourceMeters = Arc::default();
        let mut live_sounds = LiveSounds::new(Arc::clone(&live_statuses));
        let shared_meters = Arc::clone(&source_meters);
        let slide_tiles: Arc<Mutex<Option<SlideTilesFor>>> = Arc::default();
        let follow_tiles = Arc::clone(&slide_tiles);
        let mut ndi_outputs = NdiOutputs::new(render.clone(), Arc::clone(&ndi_statuses));
        let mut decklink_outputs =
            DeckLinkOutputs::new(render.clone(), Arc::clone(&decklink_statuses));
        let mut streams =
            Streams::new(render.clone(), engine.clone(), Arc::clone(&stream_statuses));
        let opener: Arc<dyn VideoOpener> = Arc::new(phos_platform_macos::video::AvFoundation);
        let shapes = Arc::new(MediaShapes {
            decoder: Arc::clone(&decoder),
            opener: Arc::clone(&opener),
            known: Mutex::default(),
        });
        let videos: PlayStatuses = Arc::default();
        let audio_devices: Arc<Mutex<Vec<AudioDevice>>> = Arc::default();
        let levels: Levels = Arc::default();
        let mut sound = Sound::new(
            engine.clone(),
            Arc::clone(&videos),
            Arc::clone(&audio_devices),
            Arc::clone(&levels),
            repaint.clone(),
        );
        let mut players = Players {
            opener,
            render: render.clone(),
            engine: engine.clone(),
            statuses: Arc::clone(&videos),
            repaint: repaint.clone(),
            playing: HashMap::new(),
        };
        let follow_repaint = repaint.clone();
        // A folder listed anew is synced on the follower's next look.
        let folders = Arc::new(SlideFolders::start(Box::new(|_, _| {})));
        let loader = Arc::new(ImageLoader::start(
            decoder,
            Box::new(move |update| match update {
                MediaUpdate::Image { path, image } => {
                    let _ = render.send(RenderMessage::Image {
                        path,
                        width: image.width,
                        height: image.height,
                        rgba: image.rgba,
                    });
                }
                MediaUpdate::Gone(path) => {
                    let _ = render.send(RenderMessage::ImageGone(path));
                }
                MediaUpdate::Status => {
                    let _ = repaint.send_event(UserEvent::Repaint(Duration::ZERO));
                }
            }),
        ));

        // Follow the project: load the images it uses (and the slides
        // around the ones shown), drop the others. The thread ends with the
        // engine (its event channel closes).
        let events = engine.subscribe();
        let follower = engine.clone();
        let weak_loader = Arc::downgrade(&loader);
        let weak_folders = Arc::downgrade(&folders);
        let (stop, stopped) = crossbeam_channel::bounded::<()>(0);
        let follower_thread = std::thread::Builder::new()
            .name("phos-media-follow".into())
            .spawn(move || {
                let mut last_images = BTreeSet::new();
                let mut last_folders = BTreeSet::new();
                // The length of each video seen, so a slide keeps its time
                // after its player stops.
                let mut lengths = HashMap::new();
                loop {
                    let (Some(loader), Some(folders)) =
                        (weak_loader.upgrade(), weak_folders.upgrade())
                    else {
                        break;
                    };
                    let snap = follower.snapshot();
                    let wanted_folders = Renderer::slide_folders(&snap.project);
                    if wanted_folders != last_folders {
                        folders.set_wanted(wanted_folders.iter().cloned());
                        last_folders = wanted_folders;
                    }
                    sync_folders(&follower, &snap, &folders.listings());
                    let mut images =
                        Renderer::wanted_images(&snap.project, &snap.live, clock::now_ms());
                    // The images of the slides in the slide tiles (FB-10b)
                    // and of the slide being edited.
                    let tiles = *follow_tiles.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Some((source, editing)) = tiles {
                        images.extend(Renderer::slide_thumb_images(&snap.project, source));
                        if let Some(slide) = editing.and_then(|id| {
                            match snap.project.sources.get(&source).map(|s| &s.kind) {
                                Some(SourceKind::Slideshow(show)) => show.slide(id),
                                _ => None,
                            }
                        }) {
                            images.extend(Renderer::slide_images(&snap.project, slide));
                        }
                    }
                    // The slides a remote asked pictures of (FB-47).
                    images.extend(remote_slide_images(&snap.project, &wanted_slides));
                    if images != last_images {
                        loader.set_wanted(images.iter().cloned());
                        last_images = images;
                    }
                    players.follow(&snap);
                    report_slide_facts(&follower, &snap, &players, &mut lengths);
                    let changed = inputs.follow(&snap)
                        | live_sounds.follow(&snap)
                        | ndi_outputs.follow(&snap)
                        | decklink_outputs.follow(&snap)
                        | streams.follow(&snap);
                    let mut voices = inputs.voices();
                    voices.extend(
                        live_sounds
                            .voices()
                            .iter()
                            .map(|(id, voice)| (*id, Arc::clone(voice))),
                    );
                    let mut buses = ndi_outputs.buses();
                    buses.extend(streams.buses());
                    sound.follow(&snap, &buses, &voices);
                    let mut meters: HashMap<SourceId, Arc<dyn Peaks>> = voices
                        .into_iter()
                        .map(|(id, voice)| (id, voice as Arc<dyn Peaks>))
                        .collect();
                    meters.extend(sound.meters());
                    *shared_meters.lock().unwrap_or_else(PoisonError::into_inner) = meters;
                    if changed {
                        let _ = follow_repaint.send_event(UserEvent::Repaint(Duration::ZERO));
                    }
                    drop((loader, folders));
                    crossbeam_channel::select! {
                        recv(events) -> event => match event {
                            // A burst of changes (a drag) is looked at once.
                            Ok(_) => while events.try_recv().is_ok() {},
                            Err(_) => break,
                        },
                        // Only ever closed: the app quits.
                        recv(stopped) -> _ => break,
                        default(FOLLOW_EVERY) => {}
                    }
                }
            });
        Self {
            loader,
            _folders: folders,
            shapes,
            videos,
            audio_devices,
            levels,
            inputs: input_statuses,
            input_sounds: sound_statuses,
            live_sounds: live_statuses,
            source_meters,
            slide_tiles,
            ndi_outputs: ndi_statuses,
            decklink_outputs: decklink_statuses,
            streams: stream_statuses,
            devices,
            stop: Some(stop),
            follower: follower_thread.ok(),
        }
    }

    /// How each live input element is doing.
    pub(crate) fn input_statuses(&self) -> HashMap<SourceId, InputStatus> {
        self.inputs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// How each camera's sound is doing while it plays, and each Live sound
    /// element's input.
    pub(crate) fn input_sounds(&self) -> HashMap<SourceId, SoundIn> {
        let mut sounds = self
            .input_sounds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        sounds.extend(
            self.live_sounds
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .map(|(id, status)| (*id, status.clone())),
        );
        sounds
    }

    /// Decodes the images of the slides of a slideshow for its slide tiles
    /// (FB-10b) and of the slide being edited, or stops.
    pub(crate) fn set_slide_tiles(&self, source: Option<SlideTilesFor>) {
        *self
            .slide_tiles
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = source;
    }

    /// Each sounding element's peak level (left, right; 0–1, after its
    /// level) since the last call. One reader: the UI, once a frame.
    pub(crate) fn take_source_levels(&self) -> HashMap<SourceId, [f32; 2]> {
        self.source_meters
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(id, voice)| (*id, voice.take_peaks()))
            .collect()
    }

    /// How each engaged NDI output is doing.
    pub(crate) fn ndi_statuses(&self) -> HashMap<OutputId, NdiOutStatus> {
        self.ndi_outputs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// How each started livestream is doing.
    pub(crate) fn stream_statuses(&self) -> HashMap<OutputId, StreamOutStatus> {
        self.streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// How each engaged DeckLink output is doing.
    pub(crate) fn decklink_statuses(&self) -> HashMap<OutputId, DeckLinkOutStatus> {
        self.decklink_outputs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The cameras, windows and NDI sources the pickers offer.
    pub(crate) fn devices(&self) -> Arc<Devices> {
        self.devices.get()
    }

    /// A picker shows windows: keep their list current for a while.
    pub(crate) fn want_windows(&self) {
        self.devices.want_windows();
    }

    /// The length of each played video, or why it does not play.
    pub(crate) fn play_statuses(&self) -> HashMap<SourceId, PlayStatus> {
        self.videos
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The sound output devices connected now.
    pub(crate) fn audio_devices(&self) -> Vec<AudioDevice> {
        self.audio_devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Each screen's peak sound level (left, right; 0–1) since the last
    /// call, over all its buses. One reader: the UI, once a frame.
    pub(crate) fn take_levels(&self) -> HashMap<ScreenId, [f32; 2]> {
        let levels = self.levels.lock().unwrap_or_else(PoisonError::into_inner);
        levels
            .iter()
            .map(|(screen, buses)| {
                let peak = buses.iter().fold([0.0f32; 2], |acc, bus| {
                    let p = bus.take_peaks();
                    [acc[0].max(p[0]), acc[1].max(p[1])]
                });
                (*screen, peak)
            })
            .collect()
    }

    /// Reads the shape of images and videos being placed (FB-44).
    pub(crate) fn shapes(&self) -> Arc<dyn crate::workspace::ShapeReader> {
        Arc::clone(&self.shapes) as Arc<dyn crate::workspace::ShapeReader>
    }

    pub(crate) fn statuses(&self) -> HashMap<PathBuf, MediaStatus> {
        self.loader.statuses()
    }
}

/// Reads the shape of image and video files when they are placed (FB-44),
/// remembered per file until it changes. Online-only files aren't read
/// (that would download them).
struct MediaShapes {
    decoder: Arc<dyn ImageDecoder>,
    opener: Arc<dyn VideoOpener>,
    known: Mutex<HashMap<PathBuf, KnownShape>>,
}

/// A file's shape, with the modification time and length it was read at.
type KnownShape = (std::time::SystemTime, u64, [u32; 2]);

impl crate::workspace::ShapeReader for MediaShapes {
    fn shape(&self, kind: &SourceKind) -> Option<[u32; 2]> {
        let (path, video) = match kind {
            SourceKind::Image { path } => (path, false),
            SourceKind::Video { path, .. } => (path, true),
            _ => return None,
        };
        let meta = std::fs::metadata(path).ok()?;
        let stamp = (meta.modified().ok()?, meta.len());
        let known = |k: &Self| {
            k.known
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(path)
                .filter(|(modified, len, _)| (*modified, *len) == stamp)
                .map(|(_, _, shape)| *shape)
        };
        if let Some(shape) = known(self) {
            return Some(shape);
        }
        if self.decoder.is_online_only(path) {
            return None;
        }
        let shape = if video {
            let info = self.opener.open(path, 0).ok()?.info();
            [info.width, info.height]
        } else {
            self.decoder.shape(path)?
        };
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.clone(), (stamp.0, stamp.1, shape));
        Some(shape)
    }
}

/// The video players, one per video source shown somewhere.
struct Players {
    opener: Arc<dyn VideoOpener>,
    render: Sender<RenderMessage>,
    engine: EngineHandle,
    statuses: PlayStatuses,
    repaint: EventLoopProxy<UserEvent>,
    /// Per video element and theme file (FB-20): while a theme changes,
    /// the old and new files play side by side for the crossfade.
    playing: HashMap<(SourceId, ThemeId), (PathBuf, VideoPlayer)>,
}

impl Players {
    /// Starts players for the videos that are shown and stops the others.
    fn follow(&mut self, snap: &Snapshot) {
        let wanted = shown_videos(&snap.project, &snap.live);
        let gone: Vec<(SourceId, ThemeId)> = self
            .playing
            .iter()
            .filter(|(key, (path, _))| wanted.get(key) != Some(path))
            .map(|(key, _)| *key)
            .collect();
        for key @ (id, theme) in gone {
            // Dropping the player stops its thread.
            self.playing.remove(&key);
            let _ = self.render.send(RenderMessage::VideoGone(id, theme));
            if !self.playing.keys().any(|(other, _)| *other == id) {
                self.statuses
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&id);
            }
        }
        for (key, path) in wanted {
            if self.playing.contains_key(&key) {
                continue;
            }
            let player = self.start(key, path.clone());
            self.playing.insert(key, (path, player));
        }
    }

    fn start(&self, (id, theme): (SourceId, ThemeId), path: PathBuf) -> VideoPlayer {
        let playhead = playhead(self.engine.clone(), id);
        let render = self.render.clone();
        let statuses = Arc::clone(&self.statuses);
        let repaint = self.repaint.clone();
        let sink = Box::new(move |event| {
            let status = match event {
                VideoEvent::Frame(frame) => {
                    let _ = render.send(RenderMessage::VideoFrame {
                        source: id,
                        theme,
                        width: frame.width,
                        height: frame.height,
                        bgra: frame.bgra,
                    });
                    return;
                }
                VideoEvent::Info(info) => {
                    let _ = render.send(RenderMessage::VideoLength {
                        source: id,
                        theme,
                        duration_ms: info.duration_ms,
                    });
                    PlayStatus::Ready {
                        duration_ms: info.duration_ms,
                    }
                }
                VideoEvent::Failed(why) => PlayStatus::Failed(why),
            };
            statuses
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(id, status);
            let _ = repaint.send_event(UserEvent::Repaint(Duration::ZERO));
        });
        VideoPlayer::start(Arc::clone(&self.opener), path, playhead, sink)
    }
}

/// The video sources in a scene that is on a program, in a preview or
/// fading out, with the file each shows there: its own or a theme's (FB-20).
fn shown_videos(project: &Project, live: &LiveState) -> BTreeMap<(SourceId, ThemeId), PathBuf> {
    let now = clock::now_ms();
    let mut shown = BTreeMap::new();
    for screen in &project.screens {
        let slot = live.screen(screen.id);
        let fading = slot.transition.filter(|t| t.progress(now) < 1.0);
        let scenes = [
            (slot.program, live.theme),
            (slot.preview, project.theme_of(slot.preview, live.theme)),
            (
                fading.and_then(|t| t.from),
                fading.and_then(|t| t.from_theme).unwrap_or(live.theme),
            ),
        ];
        for (scene, theme) in scenes {
            let Some(instance) = scene.and_then(|s| screen.instances.get(&s)) else {
                continue;
            };
            for item in instance.items.iter().filter(|i| i.visible) {
                let Some(source) = project.sources.get(&item.source) else {
                    continue;
                };
                let key = source.theme_key(theme);
                if let SourceKind::Video { path, .. } = source.kind_in(key).as_ref() {
                    shown.insert((item.source, key), path.clone());
                }
            }
            // The videos of the slides shown and the next one (FB-10;
            // themes change nothing on a slide).
            for item in phos_core::live::slide_layers(project, live, &instance.items, now, true) {
                if let Some(SourceKind::Video { path, .. }) =
                    project.sources.get(&item.source).map(|s| &s.kind)
                {
                    shown.insert((item.source, ThemeId::DEFAULT), path.clone());
                }
            }
        }
    }
    shown
}

/// A slideshow whose slide tiles show, and the slide of it being edited.
pub(crate) type SlideTilesFor = (SourceId, Option<SlideId>);

/// The images of the slides a remote asked pictures of lately (FB-47);
/// older requests are forgotten.
fn remote_slide_images(
    project: &phos_core::model::Project,
    wanted: &crate::api_host::WantedSlides,
) -> Vec<PathBuf> {
    let mut wanted = wanted.lock().unwrap_or_else(PoisonError::into_inner);
    wanted.retain(|_, asked| asked.elapsed() < crate::api_host::WANTED_SLIDE_KEEP);
    wanted
        .keys()
        .filter_map(
            |(source, slide)| match project.sources.get(source).map(|s| &s.kind) {
                Some(SourceKind::Slideshow(show)) => show.slide(*slide),
                _ => None,
            },
        )
        .flat_map(|slide| Renderer::slide_images(project, slide))
        .collect()
}

/// Tells the engine what each followed folder holds now (slideshow
/// feedback), when it differs from what the slideshow knows. A folder that
/// isn't there (Dropbox not synced, another Mac) is left alone: its slides
/// stay.
fn sync_folders(engine: &EngineHandle, snap: &Snapshot, folders: &HashMap<PathBuf, Listing>) {
    for source in snap.project.sources.values() {
        let SourceKind::Slideshow(show) = &source.kind else {
            continue;
        };
        for followed in &show.follows {
            let Some(listing) = folders.get(&followed.folder) else {
                continue;
            };
            if !followed.folder.is_dir() {
                continue;
            }
            let files: Vec<String> = listing
                .iter()
                .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .collect();
            let same = files.len() == followed.known.len()
                && files.iter().all(|f| followed.known.contains(f));
            if !same {
                engine.send(
                    Command::SlideshowFolderSync {
                        source: Ref::from(source.id),
                        folder: followed.folder.clone(),
                        files,
                    },
                    Origin::Internal,
                );
            }
        }
    }
}

/// Tells the engine what changed in what only the media side knows about
/// each slideshow (FB-10): how long the first video of each
/// until-its-video-ends slide plays (trimmed).
fn report_slide_facts(
    engine: &EngineHandle,
    snap: &Snapshot,
    players: &Players,
    lengths: &mut HashMap<(SourceId, PathBuf), u64>,
) {
    let project = &snap.project;
    {
        let statuses = players
            .statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for ((id, _), (path, _)) in &players.playing {
            if let Some(PlayStatus::Ready { duration_ms }) = statuses.get(id) {
                lengths.insert((*id, path.clone()), *duration_ms);
            }
        }
    }
    for source in project.sources.values() {
        let SourceKind::Slideshow(show) = &source.kind else {
            continue;
        };
        let mut facts = SlideFacts::default();
        for slide in &show.slides {
            match &slide.content {
                SlideContent::Designed { items }
                    if matches!(slide.time, SlideTime::UntilVideoEnds) =>
                {
                    let length = items.iter().filter(|i| i.visible).find_map(|item| {
                        let SourceKind::Video { path, playback, .. } =
                            &project.sources.get(&item.source)?.kind
                        else {
                            return None;
                        };
                        let duration = lengths.get(&(item.source, path.clone()))?;
                        Some(playback.length(*duration))
                    });
                    if let Some(ms) = length.filter(|ms| *ms > 0) {
                        facts.video_ms.insert(slide.id, ms);
                    }
                }
                _ => {}
            }
        }
        let known = snap.live.slide_facts.get(&source.id);
        if known.unwrap_or(&SlideFacts::default()) != &facts {
            engine.send(
                Command::SlideshowFacts {
                    source: Ref::from(source.id),
                    facts,
                },
                Origin::Internal,
            );
        }
    }
}

/// Where a video or audio element should be, from the live state: what its
/// picture and sound players follow. A video on a slide counts from when
/// its slide came up (FB-10).
pub(crate) fn playhead(engine: EngineHandle, id: SourceId) -> PlayheadFn {
    Box::new(move || {
        let snap = engine.snapshot();
        let state = phos_core::live::media_state(&snap.project, &snap.live, id, clock::now_ms());
        let mut head = Playhead {
            media_ms: state.media_ms(clock::now_ms()),
            playing: state.playing,
            ..Playhead::default()
        };
        match snap.project.sources.get(&id).map(|s| &s.kind) {
            Some(SourceKind::Video {
                looping, playback, ..
            }) => {
                head.looping = *looping;
                // FB-29: the trim points, and the sound fading with the
                // picture at the end.
                head.in_ms = playback.in_ms;
                head.out_ms = playback.out_ms;
                head.fade_out_ms = (playback.end != phos_core::model::VideoEnd::Hold)
                    .then_some(playback.end_fade_ms);
            }
            Some(SourceKind::Audio { looping, .. }) => head.looping = *looping,
            _ => {}
        }
        head
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FB-64: quitting waits for the media to stop, but not for ever.
    #[test]
    fn quitting_waits_for_a_thread_up_to_a_limit() {
        let quick = std::thread::spawn(|| std::thread::sleep(Duration::from_millis(20)));
        assert!(joined_within(quick, Duration::from_secs(5)));
        let (_hold, held) = crossbeam_channel::bounded::<()>(0);
        let hangs = std::thread::spawn(move || {
            let _ = held.recv();
        });
        assert!(!joined_within(hangs, Duration::from_millis(20)));
    }
}
