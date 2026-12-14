//! NDI outputs (M7-04): every engaged NDI output sends its screen's program
//! as an NDI source ("ProBS – Main") on the local network.
//!
//! The render thread reads the program back after each frame it draws (a
//! tap, which never waits). A sender thread per output hands the newest
//! picture to NDI, paced by NDI's clock at the screen's frame rate, and
//! sends the last picture again while nothing changes, so receivers see a
//! steady source. Pictures go as RGBX: opaque, whatever the canvas holds.
//! Sound comes with M7-08.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::Sender;
use probs_core::Snapshot;
use probs_core::ids::{OutputId, ScreenId};
use probs_core::model::FrameRate;
use probs_ndi_sys::{FOURCC_RGBX, LoadError, Ndi, VideoOut};
use probs_render::thread::{RenderMessage, TapFrame};

/// What the UI shows about an engaged NDI output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NdiOutStatus {
    /// Sending; this many receivers watch.
    Sending {
        watching: usize,
    },
    NoRuntime,
    Failed(String),
}

pub(crate) type NdiOutStatuses = Arc<Mutex<HashMap<OutputId, NdiOutStatus>>>;

/// What a sender was started for: when any of it changes, it restarts.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    screen: ScreenId,
    name: String,
    rate: FrameRate,
}

struct Running {
    key: Key,
    stop: Arc<AtomicBool>,
    failed: Arc<Mutex<Option<String>>>,
    watching: Arc<AtomicUsize>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The NDI senders, followed by the media thread.
pub(crate) struct NdiOutputs {
    render: Sender<RenderMessage>,
    running: HashMap<OutputId, Running>,
    statuses: NdiOutStatuses,
}

impl NdiOutputs {
    pub(crate) fn new(render: Sender<RenderMessage>, statuses: NdiOutStatuses) -> Self {
        Self {
            render,
            running: HashMap::new(),
            statuses,
        }
    }

    /// Starts and stops senders to match the engaged NDI outputs. Returns
    /// whether a status changed.
    pub(crate) fn follow(&mut self, snap: &Snapshot) -> bool {
        let mut wanted: HashMap<OutputId, Key> = HashMap::new();
        for binding in &snap.outputs.bindings {
            if !snap.live.engaged.contains(&binding.id) {
                continue;
            }
            let Some(screen) = snap.project.screen(binding.screen) else {
                continue;
            };
            if let Some(name) = binding.target.ndi_name(&screen.name) {
                wanted.insert(
                    binding.id,
                    Key {
                        screen: screen.id,
                        name,
                        rate: screen.fps,
                    },
                );
            }
        }
        let render = self.render.clone();
        self.running.retain(|id, running| {
            let keep = wanted.get(id) == Some(&running.key);
            if !keep {
                let _ = render.send(RenderMessage::Untap(*id));
            }
            keep
        });
        let mut statuses = HashMap::new();
        for (id, key) in wanted {
            if !self.running.contains_key(&id) {
                match Ndi::load() {
                    Ok(ndi) => {
                        let running = self.start(id, key, ndi);
                        self.running.insert(id, running);
                    }
                    Err(LoadError::Missing(_)) => {
                        statuses.insert(id, NdiOutStatus::NoRuntime);
                        continue;
                    }
                    Err(LoadError::Unusable(why)) => {
                        statuses.insert(id, NdiOutStatus::Failed(why));
                        continue;
                    }
                }
            }
            if let Some(running) = self.running.get(&id) {
                let failed = running
                    .failed
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
                statuses.insert(
                    id,
                    failed.map_or_else(
                        || NdiOutStatus::Sending {
                            watching: running.watching.load(Ordering::Relaxed),
                        },
                        NdiOutStatus::Failed,
                    ),
                );
            }
        }
        let mut shared = self.statuses.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = *shared != statuses;
        *shared = statuses;
        changed
    }

    fn start(&self, output: OutputId, key: Key, ndi: Arc<Ndi>) -> Running {
        let stop = Arc::new(AtomicBool::new(false));
        let failed: Arc<Mutex<Option<String>>> = Arc::default();
        let watching = Arc::new(AtomicUsize::new(0));
        // Two pictures waiting is plenty: the newest one is sent.
        let (sink, frames) = crossbeam_channel::bounded::<TapFrame>(2);
        let _ = self.render.send(RenderMessage::Tap {
            output,
            screen: key.screen,
            sink,
        });
        let (name, rate) = (key.name.clone(), key.rate.ratio());
        let (running, thread_failed, thread_watching) = (
            Arc::clone(&stop),
            Arc::clone(&failed),
            Arc::clone(&watching),
        );
        let thread = std::thread::Builder::new()
            .name("probs-ndi-out".into())
            .spawn(move || {
                let Some(sender) = probs_ndi_sys::Sender::new(ndi, &name) else {
                    *thread_failed.lock().unwrap_or_else(PoisonError::into_inner) =
                        Some("NDI could not send".to_owned());
                    return;
                };
                tracing::info!(%name, "NDI output started");
                let mut last: Option<TapFrame> = None;
                while !running.load(Ordering::Relaxed) {
                    let mut newest = if last.is_none() {
                        frames.recv_timeout(Duration::from_millis(100)).ok()
                    } else {
                        None
                    };
                    while let Ok(frame) = frames.try_recv() {
                        newest = Some(frame);
                    }
                    if newest.is_some() {
                        last = newest;
                    }
                    if let Some(frame) = &last {
                        // Waits until the frame is due (NDI's clock).
                        sender.send_video(&VideoOut {
                            width: frame.width,
                            height: frame.height,
                            fourcc: FOURCC_RGBX,
                            stride: frame.width * 4,
                            rate,
                            data: &frame.rgba,
                        });
                    }
                    thread_watching.store(sender.connections(), Ordering::Relaxed);
                }
                tracing::info!(%name, "NDI output stopped");
            })
            .ok();
        Running {
            key,
            stop,
            failed,
            watching,
            thread,
        }
    }
}
