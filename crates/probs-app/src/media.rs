//! Connects the image loader to the engine and the render thread (M2-05):
//! the images the project uses are decoded (ImageIO), kept current when
//! their files change, and handed to the render thread; their status
//! (missing, online-only, unreadable) is shown in the UI.
//!
//! Slideshow folders (M2-12) are listed and watched; of their slides only
//! the ones around the slide shown are decoded, so a folder of hundreds of
//! photos costs a handful of textures.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use probs_core::clock;
use probs_media::{Listing, SlideFolders};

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

pub(crate) struct Media {
    loader: Arc<ImageLoader>,
    folders: Arc<SlideFolders>,
}

impl Media {
    pub(crate) fn start(
        engine: &EngineHandle,
        render: Sender<RenderMessage>,
        repaint: EventLoopProxy<UserEvent>,
    ) -> Self {
        let decoder: Arc<dyn ImageDecoder> = Arc::new(probs_platform_macos::image::ImageIo);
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
                    drop((loader, folders));
                    match events.recv_timeout(FOLLOW_EVERY) {
                        // A burst of changes (a drag) is looked at once.
                        Ok(_) => while events.try_recv().is_ok() {},
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                        Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                    }
                }
            });
        Self { loader, folders }
    }

    /// The images of every slideshow folder, in show order.
    pub(crate) fn slide_folders(&self) -> HashMap<PathBuf, Listing> {
        self.folders.listings()
    }

    pub(crate) fn statuses(&self) -> HashMap<PathBuf, MediaStatus> {
        self.loader.statuses()
    }
}
