//! A stream session: one thread that connects, publishes the encoded
//! packets it is handed, and connects again when the network or the
//! server drops it, until it is stopped.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TrySendError};

use crate::flv::{self, StreamInfo};
use crate::rtmp::{Publisher, RtmpError};

/// Packets waiting to be sent at most: a few seconds of a stream.
const QUEUE: usize = 600;
/// How often the server's messages are read while publishing.
const POLL_EVERY: Duration = Duration::from_millis(100);
/// The longest wait between reconnection attempts.
const MAX_BACKOFF: Duration = Duration::from_secs(10);

/// An encoded piece of the stream; times count from the stream's start.
#[derive(Clone, Debug, PartialEq)]
pub enum Packet {
    /// An H.264 frame (AVCC). A keyframe carries the SPS and PPS.
    Video {
        pts_ms: u64,
        keyframe: bool,
        avcc: Vec<u8>,
        config: Option<(Vec<u8>, Vec<u8>)>,
    },
    /// An AAC frame.
    Audio { pts_ms: u64, aac: Vec<u8> },
}

/// How a session is doing.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamState {
    Connecting,
    /// Publishing since then.
    Live(Instant),
    /// Lost or refused (why); trying again.
    Reconnecting(String),
}

/// What a session needs to connect.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// `rtmp://…` or `rtmps://…`, without the key.
    pub server: String,
    pub key: String,
    pub info: StreamInfo,
}

/// Counters the UI reads.
#[derive(Debug, Default)]
pub struct Stats {
    /// Bytes sent since the session started.
    pub sent: AtomicU64,
    /// Packets dropped because the network could not keep up.
    pub dropped: AtomicU64,
}

pub type Report = Box<dyn Fn(StreamState) + Send>;

/// A running stream; dropping it ends the stream.
pub struct Session {
    packets: Sender<Packet>,
    stop: Arc<AtomicBool>,
    stats: Arc<Stats>,
    thread: Option<JoinHandle<()>>,
}

impl Session {
    pub fn start(settings: Settings, report: Report) -> Self {
        let (packets, receiver) = crossbeam_channel::bounded(QUEUE);
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(Stats::default());
        let thread = {
            let (stop, stats) = (Arc::clone(&stop), Arc::clone(&stats));
            std::thread::Builder::new()
                .name("probs-stream".into())
                .spawn(move || run(&settings, &receiver, &stop, &stats, &report))
                .ok()
        };
        Self {
            packets,
            stop,
            stats,
            thread,
        }
    }

    /// Queues a packet; when the network cannot keep up it is dropped (and
    /// video waits for the next keyframe).
    pub fn send(&self, packet: Packet) {
        match self.packets.try_send(packet) {
            Ok(()) => {}
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
                self.stats.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(
    settings: &Settings,
    packets: &Receiver<Packet>,
    stop: &AtomicBool,
    stats: &Stats,
    report: &Report,
) {
    let mut config: Option<(Vec<u8>, Vec<u8>)> = None;
    let mut backoff = Duration::from_secs(1);
    let mut first = true;
    while !stop.load(Ordering::Relaxed) {
        if first {
            report(StreamState::Connecting);
        }
        first = false;
        let why = match Publisher::start(&settings.server, &settings.key) {
            Ok(mut publisher) => {
                tracing::info!(server = %settings.server, "stream live");
                report(StreamState::Live(Instant::now()));
                backoff = Duration::from_secs(1);
                publish(&mut publisher, settings, packets, stop, stats, &mut config)
            }
            Err(e) => e,
        };
        if stop.load(Ordering::Relaxed) {
            break;
        }
        tracing::warn!(server = %settings.server, error = %why, "stream lost; reconnecting");
        report(StreamState::Reconnecting(why.to_string()));
        // Wait, keeping only the newest decoder configuration.
        let until = Instant::now() + backoff;
        while Instant::now() < until && !stop.load(Ordering::Relaxed) {
            match packets.recv_timeout(Duration::from_millis(50)) {
                Ok(Packet::Video {
                    config: Some(c), ..
                }) => config = Some(c),
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

/// Publishes until stopped (Ok) or the connection fails (its error).
fn publish(
    publisher: &mut Publisher,
    settings: &Settings,
    packets: &Receiver<Packet>,
    stop: &AtomicBool,
    stats: &Stats,
    config: &mut Option<(Vec<u8>, Vec<u8>)>,
) -> RtmpError {
    let info = &settings.info;
    let (base, started) = (stats.sent.load(Ordering::Relaxed), publisher.sent);
    let result = (|| -> Result<(), RtmpError> {
        publisher.metadata(flv::metadata(info))?;
        let audio = flv::aac_lc_config(info.sample_rate, info.channels);
        publisher.audio(0, flv::audio_config(&audio))?;
        // After (re)connecting, video starts at a keyframe with its
        // configuration; sound waits for it. Each connection's times count
        // from that keyframe.
        let mut waiting = true;
        let mut origin: Option<u64> = None;
        let mut dropped = stats.dropped.load(Ordering::Relaxed);
        let mut polled = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            let now_dropped = stats.dropped.load(Ordering::Relaxed);
            if now_dropped != dropped {
                dropped = now_dropped;
                waiting = true;
            }
            match packets.recv_timeout(Duration::from_millis(20)) {
                Ok(Packet::Video {
                    pts_ms,
                    keyframe,
                    avcc,
                    config: new,
                }) => {
                    if let Some(new) = new {
                        *config = Some(new);
                    }
                    if waiting {
                        let (true, Some((sps, pps))) = (keyframe, config.as_ref()) else {
                            continue;
                        };
                        let start = *origin.get_or_insert(pts_ms);
                        publisher.video(stamp(pts_ms, start), flv::video_config(sps, pps))?;
                        waiting = false;
                    }
                    let at = stamp(pts_ms, origin.unwrap_or(pts_ms));
                    publisher.video(at, flv::video_frame(keyframe, 0, &avcc))?;
                }
                Ok(Packet::Audio { pts_ms, aac }) => {
                    if let (false, Some(start)) = (waiting, origin)
                        && pts_ms >= start
                    {
                        publisher.audio(stamp(pts_ms, start), flv::audio_frame(&aac))?;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            stats
                .sent
                .store(base + publisher.sent - started, Ordering::Relaxed);
            if polled.elapsed() >= POLL_EVERY {
                polled = Instant::now();
                publisher.poll()?;
            }
        }
        Ok(())
    })();
    if result.is_ok() {
        publisher.finish();
    }
    match result {
        Ok(()) => RtmpError::Closed,
        Err(e) => e,
    }
}

/// RTMP timestamps are 32-bit milliseconds (they wrap after 49 days),
/// counted from the connection's first keyframe.
fn stamp(ms: u64, origin: u64) -> u32 {
    ms.saturating_sub(origin) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Mode, Seen, serve};

    fn settings(server: String, key: &str) -> Settings {
        Settings {
            server,
            key: key.to_owned(),
            info: StreamInfo {
                width: 1280,
                height: 720,
                fps: 30.0,
                video_kbps: 3000,
                audio_kbps: 128,
                sample_rate: 48000,
                channels: 2,
            },
        }
    }

    fn frame(pts_ms: u64, keyframe: bool) -> Packet {
        Packet::Video {
            pts_ms,
            keyframe,
            avcc: vec![0, 0, 0, 2, 0x65, pts_ms as u8],
            config: keyframe.then(|| (vec![0x67, 0x64, 0, 0x1F], vec![0x68, 0xEE])),
        }
    }

    /// Waits for what the server sees next, skipping nothing.
    fn next(seen: &Receiver<Seen>) -> Seen {
        seen.recv_timeout(Duration::from_secs(10))
            .expect("the server saw something")
    }

    fn states() -> (Report, Receiver<StreamState>) {
        let (tx, rx) = crossbeam_channel::unbounded();
        (Box::new(move |s| drop(tx.send(s))), rx)
    }

    fn wait_live(states: &Receiver<StreamState>) {
        loop {
            match states
                .recv_timeout(Duration::from_secs(10))
                .expect("a state")
            {
                StreamState::Live(_) => return,
                StreamState::Connecting | StreamState::Reconnecting(_) => {}
            }
        }
    }

    #[test]
    fn a_stream_publishes_its_key_metadata_and_frames() {
        let (server, seen) = serve(vec![Mode::Accept]);
        let (report, states) = states();
        let session = Session::start(settings(server, "abcd-efgh"), report);
        assert_eq!(
            next(&seen),
            Seen::Published {
                app: "live2".into(),
                key: "abcd-efgh".into()
            }
        );
        wait_live(&states);
        // A frame before the first keyframe and sound before it are held
        // back; then the configuration, the keyframe, sound, a frame.
        session.send(frame(0, false));
        session.send(Packet::Audio {
            pts_ms: 0,
            aac: vec![1],
        });
        session.send(frame(33, true));
        session.send(Packet::Audio {
            pts_ms: 42,
            aac: vec![2, 3],
        });
        session.send(frame(66, false));
        let mut media = Vec::new();
        while media.len() < 6 {
            if let Seen::Media(m) = next(&seen) {
                media.push(m);
            }
        }
        let kinds: Vec<u8> = media.iter().map(|m| m.kind).collect();
        // Metadata, AAC config, AVC config, keyframe, sound, frame.
        assert_eq!(kinds, [18, 8, 9, 9, 8, 9]);
        assert_eq!(&media[1].payload, &[0xAF, 0x00, 0x11, 0x90]);
        assert_eq!(&media[2].payload[..2], &[0x17, 0x00], "AVC sequence header");
        assert_eq!(media[3].payload[..2], [0x17, 0x01]);
        assert_eq!(media[3].timestamp, 0, "times count from the first keyframe");
        assert_eq!(&media[4].payload, &[0xAF, 0x01, 2, 3]);
        assert_eq!((media[4].timestamp, media[5].timestamp), (9, 33));
        assert!(session.stats().sent.load(Ordering::Relaxed) > 0);
        drop(session);
        assert_eq!(next(&seen), Seen::Gone, "stopping closes the connection");
    }

    #[test]
    fn a_wrong_key_is_reported_and_a_dropped_stream_comes_back() {
        // The first connection is refused, the second dropped after three
        // messages, the third stays.
        let (server, seen) = serve(vec![Mode::BadKey, Mode::DropAfter(3), Mode::Accept]);
        let (report, states) = states();
        let session = Session::start(settings(server, "key"), report);
        assert_eq!(
            states.recv_timeout(Duration::from_secs(10)),
            Ok(StreamState::Connecting)
        );
        match states.recv_timeout(Duration::from_secs(10)) {
            Ok(StreamState::Reconnecting(why)) => assert!(why.contains("BadName"), "{why}"),
            other => panic!("{other:?}"),
        }
        wait_live(&states);
        session.send(frame(0, true));
        // The drop: reconnecting, live again, and the next keyframe comes
        // with its configuration again.
        match states.recv_timeout(Duration::from_secs(10)) {
            Ok(StreamState::Reconnecting(_)) => {}
            other => panic!("{other:?}"),
        }
        wait_live(&states);
        session.send(frame(1000, false));
        session.send(frame(1033, true));
        let mut after = Vec::new();
        let mut publishes = 0;
        while after.len() < 4 {
            match next(&seen) {
                Seen::Published { .. } => {
                    publishes += 1;
                    after.clear();
                }
                Seen::Media(m) if publishes == 2 => after.push(m),
                _ => {}
            }
        }
        let kinds: Vec<u8> = after.iter().map(|m| m.kind).collect();
        assert_eq!(
            kinds,
            [18, 8, 9, 9],
            "metadata, AAC and AVC config, keyframe"
        );
        assert_eq!(
            (after[2].timestamp, after[3].timestamp),
            (0, 0),
            "the frame before the keyframe waited, and the new connection counts from the keyframe"
        );
    }
}
