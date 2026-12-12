//! Connects the image loader to the engine and the render thread (M2-05):
//! the images the project uses are decoded (ImageIO), kept current when
//! their files change, and handed to the render thread; their status
//! (missing, online-only, unreadable) is shown in the UI.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::Sender;
use probs_core::EngineHandle;
use probs_media::{ImageDecoder, ImageLoader, MediaStatus, MediaUpdate};
use probs_render::Renderer;
use probs_render::thread::RenderMessage;
use winit::event_loop::EventLoopProxy;

use crate::shell::UserEvent;

pub(crate) struct Media {
    loader: Arc<ImageLoader>,
}

impl Media {
    pub(crate) fn start(
        engine: &EngineHandle,
        render: Sender<RenderMessage>,
        repaint: EventLoopProxy<UserEvent>,
    ) -> Self {
        let decoder: Arc<dyn ImageDecoder> = Arc::new(probs_platform_macos::image::ImageIo);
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

        // Follow the project: load the images it uses, drop the others. The
        // thread ends with the engine (its event channel closes).
        let wanted = |engine: &EngineHandle| -> BTreeSet<PathBuf> {
            Renderer::image_paths(&engine.snapshot().project)
                .into_iter()
                .collect()
        };
        let mut last = wanted(engine);
        loader.set_wanted(last.iter().cloned());
        let events = engine.subscribe();
        let follower = engine.clone();
        let weak = Arc::downgrade(&loader);
        let _ = std::thread::Builder::new()
            .name("probs-media-follow".into())
            .spawn(move || {
                while events.recv().is_ok() {
                    let Some(loader) = weak.upgrade() else { break };
                    let paths = wanted(&follower);
                    if paths != last {
                        loader.set_wanted(paths.iter().cloned());
                        last = paths;
                    }
                }
            });
        Self { loader }
    }

    pub(crate) fn statuses(&self) -> HashMap<PathBuf, MediaStatus> {
        self.loader.statuses()
    }
}
