//! NDI outputs (M7-04): every engaged NDI output sends its screen's program
//! as an NDI source ("ProBS – Main") on the local network.
//!
//! The render thread reads the program back after each frame it draws (a
//! tap, which never waits). A sender thread per output hands the newest
//! picture to NDI, paced by NDI's clock at the screen's frame rate, and
//! sends the last picture again while nothing changes, so receivers see a
//! steady source. Pictures go as RGBX: opaque, whatever the canvas holds.
//!
//! Sound (M7-08): each output has a [`Bus`] that the sound side feeds with
//! the screen's program sound, after its fader and mute. After each picture
//! the sender takes exactly one frame's worth (48 kHz stereo) and sends it,
//! so the pictures' clock paces the sound too.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::Sender;
use probs_core::Snapshot;
use probs_core::ids::{OutputId, ScreenId};
use probs_core::model::FrameRate;
use probs_media::audio::{Bus, CHANNELS, SAMPLE_RATE};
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
    bus: Arc<Bus>,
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

    /// The sound bus of each running output, and its screen.
    pub(crate) fn buses(&self) -> Vec<(ScreenId, Arc<Bus>)> {
        self.running
            .values()
            .map(|r| (r.key.screen, Arc::clone(&r.bus)))
            .collect()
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
            size: None,
            top_left: false,
        });
        let (name, rate) = (key.name.clone(), key.rate.ratio());
        let bus = Bus::new();
        let (running, thread_failed, thread_watching, sound) = (
            Arc::clone(&stop),
            Arc::clone(&failed),
            Arc::clone(&watching),
            Arc::clone(&bus),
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
                let mut audio = FrameSound::new(rate);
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
                        audio.send(&sender, &sound);
                    }
                    thread_watching.store(sender.connections(), Ordering::Relaxed);
                }
                tracing::info!(%name, "NDI output stopped");
            })
            .ok();
        Running {
            key,
            bus,
            stop,
            failed,
            watching,
            thread,
        }
    }
}

/// One picture's worth of sound at a time, counted so that the samples add
/// up exactly over time (1601.6 per frame at 29.97 fps).
struct FrameSound {
    /// Frames per second as a fraction.
    rate: (u64, u64),
    frames: u64,
    samples: u64,
    mix: Vec<f32>,
    planar: Vec<f32>,
}

impl FrameSound {
    fn new(rate: (i32, i32)) -> Self {
        Self {
            rate: (
                u64::try_from(rate.0).unwrap_or(25).max(1),
                u64::try_from(rate.1).unwrap_or(1).max(1),
            ),
            frames: 0,
            samples: 0,
            mix: Vec::new(),
            planar: Vec::new(),
        }
    }

    /// How many samples the next frame carries.
    fn next(&mut self) -> usize {
        self.frames += 1;
        let total = self.frames * u64::from(SAMPLE_RATE) * self.rate.1 / self.rate.0;
        let n = total - self.samples;
        self.samples = total;
        usize::try_from(n).unwrap_or(0)
    }

    fn send(&mut self, sender: &probs_ndi_sys::Sender, bus: &Bus) {
        let n = self.next();
        self.mix.resize(n * CHANNELS, 0.0);
        bus.fill(&mut self.mix, CHANNELS);
        self.planar.clear();
        for channel in 0..CHANNELS {
            self.planar
                .extend(self.mix.iter().skip(channel).step_by(CHANNELS));
        }
        sender.send_audio(&self.planar, CHANNELS, n, SAMPLE_RATE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_per_frame_adds_up() {
        let mut ntsc = FrameSound::new((30_000, 1001));
        let total: usize = (0..30_000).map(|_| ntsc.next()).sum();
        // 30 000 frames at 29.97 fps are 1001 s.
        assert_eq!(total, 48_000 * 1001);
        let mut pal = FrameSound::new((50, 1));
        assert_eq!(pal.next(), 960);
    }
}
