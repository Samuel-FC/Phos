//! Connects the image loader to the engine and the render thread (M2-05):
//! the images the project uses are decoded (ImageIO), kept current when
//! their files change, and handed to the render thread; their status
//! (missing, online-only, unreadable) is shown in the UI.
//!
//! Slideshow folders (M2-12) are listed and watched; of their slides only
//! the ones around the slide shown are decoded, so a folder of hundreds of
//! photos costs a handful of textures.
//!
//! Videos (M2-06) get one player per source while a scene with them is on a
//! program, a preview or fading out; the player follows the video's
//! position in the live state.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use probs_core::Snapshot;
use probs_core::clock;
use probs_core::ids::SourceId;
use probs_core::live::LiveState;
use probs_core::model::{Project, SourceKind};
use probs_media::{
    Listing, Playhead, SlideFolders, VideoEvent, VideoInfo, VideoOpener, VideoPlayer,
};

use crossbeam_channel::Sender;
use probs_core::EngineHandle;
use probs_media::{ImageDecoder, ImageLoader, MediaStatus, MediaUpdate};
use probs_render::Renderer;
use probs_render::thread::RenderMessage;
use winit::event_loop::EventLoopProxy;

use crate::shell::UserEvent;

/// How often the follower looks again without a project change, so the
/// slides ahead are decoded as slideshows move on.
const FOLLOW_EVERY: Duration = Duration::from_millis(500);

/// What the UI shows about a video: its length, or why it does not play.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum VideoStatus {
    Playing(VideoInfo),
    Failed(String),
}

pub(crate) type VideoStatuses = Arc<Mutex<HashMap<SourceId, VideoStatus>>>;

pub(crate) struct Media {
    loader: Arc<ImageLoader>,
    folders: Arc<SlideFolders>,
    videos: VideoStatuses,
}

impl Media {
    pub(crate) fn start(
        engine: &EngineHandle,
        render: Sender<RenderMessage>,
        repaint: EventLoopProxy<UserEvent>,
    ) -> Self {
        let decoder: Arc<dyn ImageDecoder> = Arc::new(probs_platform_macos::image::ImageIo);
        let opener: Arc<dyn VideoOpener> = Arc::new(probs_platform_macos::video::AvFoundation);
        let videos: VideoStatuses = Arc::default();
        let mut players = Players {
            opener,
            render: render.clone(),
            engine: engine.clone(),
            statuses: Arc::clone(&videos),
            repaint: repaint.clone(),
            playing: HashMap::new(),
        };
        let to_render = render.clone();
        let folder_repaint = repaint.clone();
        let folders = Arc::new(SlideFolders::start(Box::new(move |folder, files| {
            let _ = to_render.send(RenderMessage::SlideFolder {
                folder: folder.to_path_buf(),
                files,
            });
            let _ = folder_repaint.send_event(UserEvent::Repaint(Duration::ZERO));
        })));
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
        let _ = std::thread::Builder::new()
            .name("probs-media-follow".into())
            .spawn(move || {
                let mut last_images = BTreeSet::new();
                let mut last_folders = BTreeSet::new();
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
                    let images = Renderer::wanted_images(
                        &snap.project,
                        &snap.live,
                        &folders.listings(),
                        clock::now_ms(),
                    );
                    if images != last_images {
                        loader.set_wanted(images.iter().cloned());
                        last_images = images;
                    }
                    players.follow(&snap);
                    drop((loader, folders));
                    match events.recv_timeout(FOLLOW_EVERY) {
                        // A burst of changes (a drag) is looked at once.
                        Ok(_) => while events.try_recv().is_ok() {},
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                        Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                    }
                }
            });
        Self {
            loader,
            folders,
            videos,
        }
    }

    /// The length of each played video, or why it does not play.
    pub(crate) fn video_statuses(&self) -> HashMap<SourceId, VideoStatus> {
        self.videos
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The images of every slideshow folder, in show order.
    pub(crate) fn slide_folders(&self) -> HashMap<PathBuf, Listing> {
        self.folders.listings()
    }

    pub(crate) fn statuses(&self) -> HashMap<PathBuf, MediaStatus> {
        self.loader.statuses()
    }
}

/// The video players, one per video source shown somewhere.
struct Players {
    opener: Arc<dyn VideoOpener>,
    render: Sender<RenderMessage>,
    engine: EngineHandle,
    statuses: VideoStatuses,
    repaint: EventLoopProxy<UserEvent>,
    playing: HashMap<SourceId, (PathBuf, VideoPlayer)>,
}

impl Players {
    /// Starts players for the videos that are shown and stops the others.
    fn follow(&mut self, snap: &Snapshot) {
        let wanted = shown_videos(&snap.project, &snap.live);
        let gone: Vec<SourceId> = self
            .playing
            .iter()
            .filter(|(id, (path, _))| wanted.get(id) != Some(path))
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            // Dropping the player stops its thread.
            self.playing.remove(&id);
            let _ = self.render.send(RenderMessage::VideoGone(id));
            self.statuses
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
        }
        for (id, path) in wanted {
            if self.playing.contains_key(&id) {
                continue;
            }
            let player = self.start(id, path.clone());
            self.playing.insert(id, (path, player));
        }
    }

    fn start(&self, id: SourceId, path: PathBuf) -> VideoPlayer {
        let engine = self.engine.clone();
        let playhead = Box::new(move || {
            let snap = engine.snapshot();
            let looping = matches!(
                snap.project.sources.get(&id).map(|s| &s.kind),
                Some(SourceKind::Video { looping: true, .. })
            );
            Playhead {
                media_ms: snap.live.media(id).media_ms(clock::now_ms()),
                looping,
            }
        });
        let render = self.render.clone();
        let statuses = Arc::clone(&self.statuses);
        let repaint = self.repaint.clone();
        let sink = Box::new(move |event| {
            let status = match event {
                VideoEvent::Frame(frame) => {
                    let _ = render.send(RenderMessage::VideoFrame {
                        source: id,
                        width: frame.width,
                        height: frame.height,
                        bgra: frame.bgra,
                    });
                    return;
                }
                VideoEvent::Info(info) => VideoStatus::Playing(info),
                VideoEvent::Failed(why) => VideoStatus::Failed(why),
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
/// fading out, with their files.
fn shown_videos(project: &Project, live: &LiveState) -> BTreeMap<SourceId, PathBuf> {
    let now = clock::now_ms();
    let mut shown = BTreeMap::new();
    for screen in &project.screens {
        let slot = live.screen(screen.id);
        let from = slot
            .transition
            .filter(|t| t.progress(now) < 1.0)
            .and_then(|t| t.from);
        let scenes = [slot.program, slot.preview, from];
        for scene in scenes.into_iter().flatten() {
            let Some(instance) = screen.instances.get(&scene) else {
                continue;
            };
            for item in instance.items.iter().filter(|i| i.visible) {
                if let Some(SourceKind::Video { path, .. }) =
                    project.sources.get(&item.source).map(|s| &s.kind)
                {
                    shown.insert(item.source, path.clone());
                }
            }
        }
    }
    shown
}
