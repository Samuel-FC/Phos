//! Livestreams (L-03): every started Stream output sends its screen's
//! program and sound to an RTMP(S) server such as YouTube.
//!
//! The render thread reads the program back at the stream's size after
//! each frame it draws (a tap, which never waits). A thread per stream
//! keeps the screen's frame rate on its own clock: each tick it encodes the
//! newest picture (the last one again while nothing changes) on the Mac's
//! hardware H.264 encoder, and one frame's worth of the screen's sound
//! (48 kHz stereo, from its own [`Bus`]) as AAC. A [`Session`] publishes
//! them and reconnects by itself; how it is doing goes to the engine
//! (`stream.report`), so remotes see it too.
//!
//! The stream key comes from the Keychain when the stream starts: without
//! one the stream waits ("No stream key").

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use probs_core::clock;
use probs_core::ids::{OutputId, ScreenId};
use probs_core::model::FrameRate;
use probs_core::outputs::{OutputTarget, StreamPhase, StreamReport};
use probs_core::{Command, EngineHandle, Origin, Snapshot};
use probs_media::audio::{Bus, CHANNELS, SAMPLE_RATE};
use probs_platform_macos::encode::{AacEncoder, EncodedFrame, H264Encoder};
use probs_render::thread::{RenderMessage, TapFrame};
use probs_stream::{Packet, Session, Settings, StreamInfo, StreamState};

/// What the UI shows about a started livestream.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum StreamOutStatus {
    /// No key in the Keychain: it waits for one.
    NoKey,
    Connecting,
    /// On air since then; sending this fast (kbit/s, over the last second).
    /// `dropped` is when the network last could not keep up (packets were
    /// dropped), if it happened on this connection.
    Live {
        since: Instant,
        kbps: u32,
        dropped: Option<Instant>,
    },
    /// Lost or refused (why); trying again.
    Reconnecting(String),
    /// The encoders would not start.
    Failed(String),
}

pub(crate) type StreamOutStatuses = Arc<Mutex<HashMap<OutputId, StreamOutStatus>>>;

/// How long a stream shows a bad connection after packets were dropped.
pub(crate) const POOR_FOR: Duration = Duration::from_secs(10);

/// How a started stream is doing, worst last: the colour of its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum StreamHealth {
    /// On air and keeping up (green).
    Good,
    /// Connecting the first time (orange, for a moment).
    Starting,
    /// On air, but packets were dropped lately: the network cannot keep up
    /// (orange).
    Poor,
    /// No connection: reconnecting, no key, or the encoders failed (red).
    Down,
}

impl StreamOutStatus {
    pub(crate) fn health(&self) -> StreamHealth {
        match self {
            Self::Live { dropped, .. } => {
                if dropped.is_some_and(|at| at.elapsed() < POOR_FOR) {
                    StreamHealth::Poor
                } else {
                    StreamHealth::Good
                }
            }
            Self::Connecting => StreamHealth::Starting,
            Self::NoKey | Self::Reconnecting(_) | Self::Failed(_) => StreamHealth::Down,
        }
    }
}

/// What a stream was started for: when any of it changes, it restarts.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    screen: ScreenId,
    server: String,
    width: u32,
    height: u32,
    video_kbps: u32,
    audio_kbps: u32,
    rate: FrameRate,
}

struct Running {
    key: Key,
    bus: Arc<Bus>,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<StreamOutStatus>>,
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

/// The livestreams, followed by the media thread.
pub(crate) struct Streams {
    render: Sender<RenderMessage>,
    engine: EngineHandle,
    running: HashMap<OutputId, Running>,
    statuses: StreamOutStatuses,
    /// Streams without a key, tried again now and then.
    keyless: HashMap<OutputId, Instant>,
}

/// How often a stream without a key looks in the Keychain again.
const KEY_RETRY: Duration = Duration::from_secs(2);

impl Streams {
    pub(crate) fn new(
        render: Sender<RenderMessage>,
        engine: EngineHandle,
        statuses: StreamOutStatuses,
    ) -> Self {
        Self {
            render,
            engine,
            running: HashMap::new(),
            statuses,
            keyless: HashMap::new(),
        }
    }

    /// The sound bus of each running stream, and its screen.
    pub(crate) fn buses(&self) -> Vec<(ScreenId, Arc<Bus>)> {
        self.running
            .values()
            .map(|r| (r.key.screen, Arc::clone(&r.bus)))
            .collect()
    }

    /// Starts and stops streams to match the started Stream outputs.
    /// Returns whether a status changed.
    pub(crate) fn follow(&mut self, snap: &Snapshot) -> bool {
        let mut wanted: HashMap<OutputId, Key> = HashMap::new();
        for binding in &snap.outputs.bindings {
            let OutputTarget::Stream {
                server,
                width,
                height,
                video_kbps,
                audio_kbps,
                ..
            } = &binding.target
            else {
                continue;
            };
            let Some(screen) = snap.project.screen(binding.screen) else {
                continue;
            };
            if snap.live.streaming.contains(&binding.id) {
                wanted.insert(
                    binding.id,
                    Key {
                        screen: screen.id,
                        server: server.trim().to_owned(),
                        width: (*width).clamp(160, 3840) & !1,
                        height: (*height).clamp(90, 2160) & !1,
                        video_kbps: (*video_kbps).clamp(500, 51_000),
                        audio_kbps: (*audio_kbps).clamp(64, 320),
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
        self.keyless.retain(|id, _| wanted.contains_key(id));
        let mut statuses = HashMap::new();
        for (id, key) in wanted {
            if !self.running.contains_key(&id) {
                let due = self
                    .keyless
                    .get(&id)
                    .is_none_or(|tried| tried.elapsed() >= KEY_RETRY);
                let secret = due
                    .then(|| probs_platform_macos::keychain::stream_key(&id.to_string()))
                    .flatten();
                let Some(secret) = secret else {
                    if due {
                        self.keyless.insert(id, Instant::now());
                    }
                    statuses.insert(id, StreamOutStatus::NoKey);
                    continue;
                };
                self.keyless.remove(&id);
                let running = self.start(id, key, secret);
                self.running.insert(id, running);
            }
            if let Some(running) = self.running.get(&id) {
                let status = running
                    .status
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
                statuses.insert(id, status);
            }
        }
        let mut shared = self.statuses.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = *shared != statuses;
        *shared = statuses;
        changed
    }

    fn start(&self, output: OutputId, key: Key, secret: String) -> Running {
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(StreamOutStatus::Connecting));
        // Two pictures waiting is plenty: the newest one is sent.
        let (sink, frames) = crossbeam_channel::bounded::<TapFrame>(2);
        let _ = self.render.send(RenderMessage::Tap {
            output,
            screen: key.screen,
            sink,
            size: Some([key.width, key.height]),
            top_left: false,
        });
        let bus = Bus::new();
        let runner = Runner {
            output,
            key: key.clone(),
            secret,
            frames,
            bus: Arc::clone(&bus),
            stop: Arc::clone(&stop),
            status: Arc::clone(&status),
            engine: self.engine.clone(),
        };
        let thread = std::thread::Builder::new()
            .name("probs-stream-out".into())
            .spawn(move || runner.run())
            .ok();
        Running {
            key,
            bus,
            stop,
            status,
            thread,
        }
    }
}

/// One stream's thread: the clock, the encoders and the session.
struct Runner {
    output: OutputId,
    key: Key,
    secret: String,
    frames: crossbeam_channel::Receiver<TapFrame>,
    bus: Arc<Bus>,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<StreamOutStatus>>,
    engine: EngineHandle,
}

impl Runner {
    fn run(self) {
        let key = &self.key;
        let (num, den) = key.rate.ratio();
        let (num, den) = (
            u64::try_from(num).unwrap_or(25).max(1),
            u64::try_from(den).unwrap_or(1).max(1),
        );
        let fps = num as f64 / den as f64;
        let (encoded, from_encoder) = crossbeam_channel::unbounded::<EncodedFrame>();
        let encoders = H264Encoder::new(key.width, key.height, fps, key.video_kbps, encoded)
            .and_then(|video| Ok((video, AacEncoder::new(key.audio_kbps)?)));
        let (mut video, mut sound) = match encoders {
            Ok(encoders) => encoders,
            Err(why) => {
                tracing::warn!(%why, "the livestream's encoders did not start");
                self.set(StreamOutStatus::Failed(why));
                return;
            }
        };
        let session = {
            let (status, engine, output) =
                (Arc::clone(&self.status), self.engine.clone(), self.output);
            Session::start(
                Settings {
                    server: key.server.clone(),
                    key: self.secret.clone(),
                    info: StreamInfo {
                        width: key.width,
                        height: key.height,
                        fps,
                        video_kbps: key.video_kbps,
                        audio_kbps: key.audio_kbps,
                        sample_rate: SAMPLE_RATE,
                        channels: CHANNELS as u8,
                    },
                },
                Box::new(move |state| report(&status, &engine, output, &state)),
            )
        };
        tracing::info!(server = %key.server, "livestream started");
        let started = Instant::now();
        let mut last: Option<TapFrame> = None;
        let mut mix = Vec::new();
        let (mut frame, mut samples, mut aac_frames) = (0u64, 0u64, 0u64);
        // When, how much was sent, and how much dropped, at the last look.
        let mut measured = (Instant::now(), 0u64, 0u64);
        while !self.stop.load(Ordering::Relaxed) {
            // The stream's own clock: frame n is due n / fps after the start.
            let due = started + Duration::from_nanos(frame * 1_000_000_000 * den / num);
            let now = Instant::now();
            if due > now {
                std::thread::sleep(due - now);
            } else if now - due > Duration::from_secs(1) {
                // Far behind (the Mac slept): skip ahead rather than rush.
                frame = (now - started).as_nanos() as u64 * num / (1_000_000_000 * den);
                samples = frame * u64::from(SAMPLE_RATE) * den / num;
                continue;
            }
            while let Ok(picture) = self.frames.try_recv() {
                last = Some(picture);
            }
            let pts_ms = frame * 1000 * den / num;
            if let Some(picture) = &last
                && picture.width == key.width
                && picture.height == key.height
                && let Err(why) = video.encode(&picture.rgba, pts_ms, false)
            {
                tracing::debug!(%why, "a livestream frame was not encoded");
            }
            // Exactly one frame's worth of sound, so the samples add up.
            frame += 1;
            let total = frame * u64::from(SAMPLE_RATE) * den / num;
            let n = usize::try_from(total - samples).unwrap_or(0);
            samples = total;
            mix.resize(n * CHANNELS, 0.0);
            self.bus.fill(&mut mix, CHANNELS);
            for aac in sound.encode(&mix) {
                let pts_ms = aac_frames * 1024 * 1000 / u64::from(SAMPLE_RATE);
                aac_frames += 1;
                session.send(Packet::Audio { pts_ms, aac });
            }
            while let Ok(out) = from_encoder.try_recv() {
                session.send(Packet::Video {
                    pts_ms: out.pts_ms,
                    keyframe: out.keyframe,
                    avcc: out.avcc,
                    config: out.config,
                });
            }
            if measured.0.elapsed() >= Duration::from_secs(1) {
                let stats = session.stats();
                let sent = stats.sent.load(Ordering::Relaxed);
                let dropped = stats.dropped.load(Ordering::Relaxed);
                let kbps = (sent.saturating_sub(measured.1) * 8) as f64
                    / measured.0.elapsed().as_secs_f64()
                    / 1000.0;
                let dropping = dropped > measured.2;
                measured = (Instant::now(), sent, dropped);
                let mut status = self.status.lock().unwrap_or_else(PoisonError::into_inner);
                if let StreamOutStatus::Live {
                    kbps: shown,
                    dropped: at,
                    ..
                } = &mut *status
                {
                    *shown = kbps.round() as u32;
                    if dropping {
                        *at = Some(Instant::now());
                    }
                }
            }
        }
        drop(video);
        drop(session);
        tracing::info!("livestream stopped");
    }

    fn set(&self, status: StreamOutStatus) {
        *self.status.lock().unwrap_or_else(PoisonError::into_inner) = status;
    }
}

/// A session's state, for the UI and (through the engine) the remotes.
fn report(
    status: &Mutex<StreamOutStatus>,
    engine: &EngineHandle,
    output: OutputId,
    state: &StreamState,
) {
    let now_ms = clock::now_ms();
    let (shown, phase, since_ms, error) = match state {
        StreamState::Connecting => (
            StreamOutStatus::Connecting,
            StreamPhase::Connecting,
            now_ms,
            "",
        ),
        StreamState::Live(since) => {
            let ago = u64::try_from(since.elapsed().as_millis()).unwrap_or(0);
            (
                StreamOutStatus::Live {
                    since: *since,
                    kbps: 0,
                    dropped: None,
                },
                StreamPhase::Live,
                now_ms.saturating_sub(ago),
                "",
            )
        }
        StreamState::Reconnecting(why) => (
            StreamOutStatus::Reconnecting(why.clone()),
            StreamPhase::Reconnecting,
            now_ms,
            why.as_str(),
        ),
    };
    *status.lock().unwrap_or_else(PoisonError::into_inner) = shown;
    engine.send(
        Command::StreamReport {
            output,
            report: Some(StreamReport {
                state: phase,
                since_ms,
                error: error.to_owned(),
            }),
        },
        Origin::Internal,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Green while it keeps up, orange for a while after packets were
    /// dropped (and while connecting), red without a connection.
    #[test]
    fn a_streams_health_follows_its_drops() {
        let live = |dropped| StreamOutStatus::Live {
            since: Instant::now(),
            kbps: 6000,
            dropped,
        };
        assert_eq!(live(None).health(), StreamHealth::Good);
        assert_eq!(live(Some(Instant::now())).health(), StreamHealth::Poor);
        let long_ago = Instant::now().checked_sub(POOR_FOR + Duration::from_secs(1));
        if let Some(long_ago) = long_ago {
            assert_eq!(live(Some(long_ago)).health(), StreamHealth::Good);
        }
        assert_eq!(StreamOutStatus::Connecting.health(), StreamHealth::Starting);
        for down in [
            StreamOutStatus::NoKey,
            StreamOutStatus::Reconnecting("refused".into()),
            StreamOutStatus::Failed("no encoder".into()),
        ] {
            assert_eq!(down.health(), StreamHealth::Down);
        }
        // The icon shows the worst of a screen's streams.
        assert!(StreamHealth::Down > StreamHealth::Poor && StreamHealth::Poor > StreamHealth::Good);
    }
    use probs_core::model::Project;
    use probs_core::{Engine, EngineConfig};
    use std::process::{Command as Process, Stdio};

    /// ffmpeg, when this Mac has it (Homebrew), else the test is skipped.
    fn tool(name: &str) -> Option<String> {
        [
            name.to_owned(),
            format!("/opt/homebrew/bin/{name}"),
            format!("/usr/local/bin/{name}"),
        ]
        .into_iter()
        .find(|path| {
            Process::new(path)
                .arg("-version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
    }

    /// The whole chain against a real RTMP server: ffmpeg listens and
    /// records what arrives; the recording holds H.264 at the stream's size
    /// and AAC, about as long as the stream ran.
    #[test]
    fn a_stream_reaches_a_real_rtmp_server() {
        let (Some(ffmpeg), Some(ffprobe)) = (tool("ffmpeg"), tool("ffprobe")) else {
            eprintln!("skipped: no ffmpeg");
            return;
        };
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .map(|a| a.port())
            .expect("a free port");
        let recording = std::env::temp_dir().join(format!("probs-stream-test-{port}.flv"));
        let mut server = Process::new(&ffmpeg)
            .args(["-loglevel", "error", "-y", "-listen", "1", "-i"])
            .arg(format!("rtmp://127.0.0.1:{port}/live/test-key"))
            .args(["-c", "copy"])
            .arg(&recording)
            .stdin(Stdio::null())
            .spawn()
            .expect("ffmpeg starts");
        // Wait for it to listen.
        let listening = (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            std::net::TcpStream::connect(("127.0.0.1", port)).is_ok_and(|probe| {
                drop(probe);
                true
            })
        });
        if !listening {
            let _ = server.kill();
            panic!("ffmpeg did not listen");
        }
        // The probe connection made ffmpeg's single listen fail: start it
        // again, now that we know it works, and give it a moment.
        let _ = server.wait();
        let mut server = Process::new(&ffmpeg)
            .args(["-loglevel", "error", "-y", "-listen", "1", "-i"])
            .arg(format!("rtmp://127.0.0.1:{port}/live/test-key"))
            .args(["-c", "copy"])
            .arg(&recording)
            .stdin(Stdio::null())
            .spawn()
            .expect("ffmpeg starts");
        std::thread::sleep(Duration::from_millis(800));

        let engine = Engine::start(Project::default(), None, EngineConfig::default());
        let (pictures, frames) = crossbeam_channel::bounded::<TapFrame>(2);
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(StreamOutStatus::Connecting));
        let (width, height) = (640, 360);
        let runner = Runner {
            output: OutputId::new(),
            key: Key {
                screen: ScreenId::new(),
                server: format!("rtmp://127.0.0.1:{port}/live"),
                width,
                height,
                video_kbps: 1500,
                audio_kbps: 128,
                rate: FrameRate::Fps30,
            },
            secret: "test-key".into(),
            frames,
            bus: Bus::new(),
            stop: Arc::clone(&stop),
            status: Arc::clone(&status),
            engine: engine.handle(),
        };
        let thread = std::thread::spawn(move || runner.run());
        let mut went_live = false;
        for i in 0..90u32 {
            let rgba: Vec<u8> = (0..width * height)
                .flat_map(|n| [(n + i * 7) as u8, 90, (i * 3) as u8, 255])
                .collect();
            let _ = pictures.try_send(TapFrame {
                width,
                height,
                rgba: Arc::new(rgba),
            });
            std::thread::sleep(Duration::from_millis(33));
            went_live |= matches!(
                *status.lock().unwrap_or_else(PoisonError::into_inner),
                StreamOutStatus::Live { .. }
            );
        }
        stop.store(true, Ordering::Relaxed);
        thread.join().expect("the stream thread ends");
        // ffmpeg finishes the recording when the stream ends.
        let ended = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            server.try_wait().ok().flatten().is_some()
        });
        if !ended {
            let _ = server.kill();
        }
        assert!(went_live, "the stream went live");
        let probe = Process::new(&ffprobe)
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name,width,height:format=duration",
                "-of",
                "default=noprint_wrappers=1",
            ])
            .arg(&recording)
            .output()
            .expect("ffprobe runs");
        let _ = std::fs::remove_file(&recording);
        let found = String::from_utf8_lossy(&probe.stdout).into_owned();
        assert!(found.contains("codec_name=h264"), "{found}");
        assert!(
            found.contains("width=640") && found.contains("height=360"),
            "{found}"
        );
        assert!(found.contains("codec_name=aac"), "{found}");
        let duration: f64 = found
            .lines()
            .find_map(|l| l.strip_prefix("duration="))
            .and_then(|d| d.parse().ok())
            .unwrap_or(0.0);
        assert!(duration > 1.5, "{found}");
    }
}
