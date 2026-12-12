//! The sound of videos and audio elements (M2-13).
//!
//! An [`AudioPlayer`] per source decodes 48 kHz stereo just ahead of its
//! playhead (the same one its picture follows) and pushes the samples into
//! one lock-free queue per [`Bus`] it plays on. A bus belongs to an audio
//! output: the output device's callback asks it to [`Bus::fill`] a buffer,
//! which mixes the queues and applies the screen's gain.
//!
//! The callback never waits and never allocates (ARCHITECTURE §9): it
//! `try_lock`s the voice list (taken only for a moment when voices come and
//! go) and reads the queues.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rtrb::{Consumer, Producer, RingBuffer};

use crate::video::{Playhead, PlayheadFn, file_time};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;
/// Samples (both channels) per millisecond.
const PER_MS: usize = SAMPLE_RATE as usize / 1000 * CHANNELS;

/// How far ahead of the playhead the queues are filled.
const AHEAD_MS: u64 = 150;
/// A queue holds this much at most.
const QUEUE_MS: usize = 500;
/// Sound further than this from the playhead (a jump, a restart, clock
/// drift) is started again at the playhead.
const DRIFT_MS: u64 = 120;
/// How long a decoder waits for the outputs to empty their queues before a
/// jump (an output whose device stopped never answers).
const FLUSH_WAIT: Duration = Duration::from_millis(200);
/// A file that could not be opened (or has no sound) is tried again after
/// this long: it may be replaced (Dropbox).
const RETRY: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioInfo {
    pub duration_ms: u64,
}

/// Decoded sound: 48 kHz stereo, interleaved.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioChunk {
    pub pts_ms: u64,
    pub samples: Vec<f32>,
}

/// Reads decoded sound from one file (from the platform crate).
pub trait AudioReader {
    fn info(&self) -> AudioInfo;
    /// The next samples; `None` at the end.
    fn next_chunk(&mut self) -> Option<AudioChunk>;
}

pub trait AudioOpener: Send + Sync {
    /// Opens `path` to read from `start_ms` on. `Ok(None)`: the file has no
    /// sound (a silent video).
    fn open(&self, path: &Path, start_ms: u64) -> Result<Option<Box<dyn AudioReader>>, String>;
}

/// What a player reports.
#[derive(Clone, Debug, PartialEq)]
pub enum AudioEvent {
    Info(AudioInfo),
    /// The file has no sound.
    Silent,
    Failed(String),
}

pub type AudioSink = Box<dyn Fn(AudioEvent) + Send>;

/// Emptying a queue: the decoder asks, the output callback does it.
#[derive(Default)]
struct Flush {
    asked: AtomicU64,
    done: AtomicU64,
}

struct BusVoice {
    player: u64,
    queue: Consumer<f32>,
    flush: Arc<Flush>,
}

/// What one audio output plays: the mix of its voices, times its gain.
pub struct Bus {
    id: u64,
    voices: Mutex<Vec<BusVoice>>,
    gain: AtomicU32,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl Bus {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            voices: Mutex::new(Vec::new()),
            gain: AtomicU32::new(1f32.to_bits()),
        })
    }

    /// The linear gain (0: muted).
    pub fn set_gain(&self, linear: f32) {
        self.gain.store(linear.to_bits(), Ordering::Relaxed);
    }

    /// Fills `out` (`channels` interleaved, any count) with the mix. Called
    /// from the output device's realtime callback: it never waits.
    pub fn fill(&self, out: &mut [f32], channels: usize) {
        out.fill(0.0);
        let channels = channels.max(1);
        let Ok(mut voices) = self.voices.try_lock() else {
            return;
        };
        let gain = f32::from_bits(self.gain.load(Ordering::Relaxed));
        let frames = out.len() / channels;
        for voice in voices.iter_mut() {
            let asked = voice.flush.asked.load(Ordering::Acquire);
            if voice.flush.done.load(Ordering::Relaxed) != asked {
                let queued = voice.queue.slots();
                if let Ok(chunk) = voice.queue.read_chunk(queued) {
                    chunk.commit_all();
                }
                voice.flush.done.store(asked, Ordering::Release);
            }
            let n = voice.queue.slots().min(frames * CHANNELS) / CHANNELS * CHANNELS;
            let Ok(chunk) = voice.queue.read_chunk(n) else {
                continue;
            };
            let (a, b) = chunk.as_slices();
            for (k, sample) in a.iter().chain(b).enumerate() {
                let (frame, channel) = (k / CHANNELS, k % CHANNELS);
                if channels == 1 {
                    out[frame] += sample * gain * 0.5;
                } else {
                    out[frame * channels + channel] += sample * gain;
                }
            }
            chunk.commit_all();
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<BusVoice>> {
        self.voices.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct PlayerOut {
    bus: u64,
    queue: Producer<f32>,
    flush: Arc<Flush>,
}

struct Shared {
    stop: AtomicBool,
    /// Set when an output joins: everything starts again at the playhead,
    /// so all outputs play the same moment.
    resync: AtomicBool,
    outs: Mutex<Vec<PlayerOut>>,
}

impl Shared {
    fn outs(&self) -> MutexGuard<'_, Vec<PlayerOut>> {
        self.outs.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Decodes one source's sound for the buses it is attached to, following
/// its playhead. Dropping it stops the thread and leaves the buses.
pub struct AudioPlayer {
    id: u64,
    shared: Arc<Shared>,
    buses: Mutex<Vec<Arc<Bus>>>,
    thread: Option<JoinHandle<()>>,
}

impl AudioPlayer {
    pub fn start(
        opener: Arc<dyn AudioOpener>,
        path: PathBuf,
        playhead: PlayheadFn,
        sink: AudioSink,
    ) -> Self {
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            resync: AtomicBool::new(false),
            outs: Mutex::new(Vec::new()),
        });
        let thread_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("probs-audio".into())
            .spawn(move || {
                Decoder {
                    opener: opener.as_ref(),
                    path: &path,
                    shared: &thread_shared,
                    sink: &sink,
                    reader: None,
                    duration_ms: 0,
                    pending: Vec::new(),
                    taken: 0,
                    base_ms: 0,
                    pushed: 0,
                    synced: false,
                    ended: false,
                    flushing: None,
                    retry_at: None,
                }
                .run(&playhead);
            })
            .ok();
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            shared,
            buses: Mutex::new(Vec::new()),
            thread,
        }
    }

    /// Plays on `bus` too.
    pub fn attach(&self, bus: &Arc<Bus>) {
        let mut buses = self.buses.lock().unwrap_or_else(PoisonError::into_inner);
        if buses.iter().any(|b| b.id == bus.id) {
            return;
        }
        let (producer, consumer) = RingBuffer::new(QUEUE_MS * PER_MS);
        let flush = Arc::new(Flush::default());
        bus.lock().push(BusVoice {
            player: self.id,
            queue: consumer,
            flush: Arc::clone(&flush),
        });
        self.shared.outs().push(PlayerOut {
            bus: bus.id,
            queue: producer,
            flush,
        });
        self.shared.resync.store(true, Ordering::Release);
        buses.push(Arc::clone(bus));
    }

    /// Stops playing on `bus`.
    pub fn detach(&self, bus: &Arc<Bus>) {
        let mut buses = self.buses.lock().unwrap_or_else(PoisonError::into_inner);
        buses.retain(|b| b.id != bus.id);
        bus.lock().retain(|v| v.player != self.id);
        self.shared.outs().retain(|o| o.bus != bus.id);
    }

    /// Plays on exactly these buses.
    pub fn set_buses(&self, buses: &[Arc<Bus>]) {
        let current = self
            .buses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for bus in current
            .iter()
            .filter(|b| !buses.iter().any(|x| x.id == b.id))
        {
            self.detach(bus);
        }
        for bus in buses {
            self.attach(bus);
        }
    }

    /// Whether it plays on `bus`.
    pub fn plays_on(&self, bus: &Arc<Bus>) -> bool {
        self.buses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|b| b.id == bus.id)
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        let buses = std::mem::take(&mut *self.buses.lock().unwrap_or_else(PoisonError::into_inner));
        for bus in buses {
            bus.lock().retain(|v| v.player != self.id);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Decoder<'a> {
    opener: &'a dyn AudioOpener,
    path: &'a Path,
    shared: &'a Shared,
    sink: &'a AudioSink,
    reader: Option<Box<dyn AudioReader>>,
    duration_ms: u64,
    /// Decoded samples not queued yet, from `taken` on.
    pending: Vec<f32>,
    taken: usize,
    /// The playhead time of the first sample queued since the last sync…
    base_ms: u64,
    /// …and how many samples were queued since.
    pushed: u64,
    synced: bool,
    /// The end of a file that does not loop was reached.
    ended: bool,
    /// Waiting for the outputs to empty their queues, since then.
    flushing: Option<Instant>,
    retry_at: Option<Instant>,
}

impl Decoder<'_> {
    fn run(&mut self, playhead: &PlayheadFn) {
        while !self.shared.stop.load(Ordering::Relaxed) {
            let head = playhead();
            let sleep = self.step(head);
            std::thread::sleep(sleep);
        }
    }

    /// One look at the playhead; returns how long to sleep.
    fn step(&mut self, head: Playhead) -> Duration {
        let idle = Duration::from_millis(20);
        if self.retry_at.is_some_and(|at| Instant::now() < at) {
            return idle;
        }
        let mut outs = self.shared.outs();
        if outs.is_empty() || !head.playing {
            if self.synced {
                // Paused: silent now, not after what is queued.
                self.synced = false;
                ask_flush(&outs);
                self.flushing = Some(Instant::now());
            }
            return idle;
        }
        if let Some(since) = self.flushing {
            let done = outs.iter().all(|o| {
                o.flush.done.load(Ordering::Acquire) == o.flush.asked.load(Ordering::Relaxed)
            });
            if !done && since.elapsed() < FLUSH_WAIT {
                return Duration::from_millis(5);
            }
            self.flushing = None;
        }
        let joined = self.shared.resync.swap(false, Ordering::AcqRel);
        // An output whose device stopped stays full: the others count.
        let queued_ms = outs
            .iter()
            .map(|o| (o.queue.buffer().capacity() - o.queue.slots()) / PER_MS)
            .min()
            .unwrap_or(0) as u64;
        let pushed_ms = self.base_ms + self.pushed / PER_MS as u64;
        let heard_ms = pushed_ms.saturating_sub(queued_ms);
        let drifted = if self.ended {
            // Silent after the end: only a jump back starts it again.
            head.media_ms + DRIFT_MS < heard_ms
        } else {
            heard_ms.abs_diff(head.media_ms) > DRIFT_MS
        };
        if !self.synced || drifted || joined {
            if self.synced {
                ask_flush(&outs);
                self.flushing = Some(Instant::now());
                self.synced = false;
                return Duration::from_millis(5);
            }
            drop(outs);
            if !self.sync(head) {
                self.retry_at = Some(Instant::now() + RETRY);
                return idle;
            }
            outs = self.shared.outs();
        }
        self.fill(&mut outs, head);
        Duration::from_millis(10)
    }

    /// Opens the file at the playhead; `false` when it cannot play.
    fn sync(&mut self, head: Playhead) -> bool {
        // The length is known after the first open: a looping head past it
        // is placed then.
        let guess = if self.duration_ms == 0 {
            head.media_ms
        } else {
            file_time(head, self.duration_ms)
        };
        if !self.open(guess) {
            return false;
        }
        let at = file_time(head, self.duration_ms);
        if at != guess && !self.open(at) {
            return false;
        }
        self.base_ms = head.media_ms;
        self.pushed = 0;
        self.synced = true;
        self.ended = false;
        self.skip_to(at);
        true
    }

    fn open(&mut self, at: u64) -> bool {
        self.pending.clear();
        self.taken = 0;
        match self.opener.open(self.path, at) {
            Ok(Some(reader)) => {
                let info = reader.info();
                if info.duration_ms != self.duration_ms || self.retry_at.is_some() {
                    (self.sink)(AudioEvent::Info(info));
                }
                self.duration_ms = info.duration_ms;
                self.reader = Some(reader);
                self.retry_at = None;
                true
            }
            Ok(None) => {
                (self.sink)(AudioEvent::Silent);
                self.reader = None;
                false
            }
            Err(why) => {
                (self.sink)(AudioEvent::Failed(why));
                self.reader = None;
                false
            }
        }
    }

    /// Drops the decoded sound before `at` (a reader may start a little
    /// earlier).
    fn skip_to(&mut self, at: u64) {
        while let Some(chunk) = self.reader.as_mut().and_then(|r| r.next_chunk()) {
            let end = chunk.pts_ms + (chunk.samples.len() / PER_MS) as u64;
            if end <= at {
                continue;
            }
            let skip = (at.saturating_sub(chunk.pts_ms) as usize * PER_MS).min(chunk.samples.len());
            self.pending = chunk.samples;
            self.taken = skip / CHANNELS * CHANNELS;
            return;
        }
    }

    /// Queues sound up to `AHEAD_MS` past the playhead.
    fn fill(&mut self, outs: &mut [PlayerOut], head: Playhead) {
        let target = (head.media_ms + AHEAD_MS).saturating_sub(self.base_ms) * PER_MS as u64;
        while self.pushed < target && !self.ended {
            if self.taken >= self.pending.len() {
                match self.reader.as_mut().and_then(|r| r.next_chunk()) {
                    Some(chunk) => {
                        self.pending = chunk.samples;
                        self.taken = 0;
                        continue;
                    }
                    None if head.looping && self.duration_ms > 0 => {
                        if !self.open(0) {
                            self.ended = true;
                        }
                        continue;
                    }
                    None => {
                        self.ended = true;
                        break;
                    }
                }
            }
            let wanted = (target - self.pushed) as usize;
            let n = wanted.min(self.pending.len() - self.taken) / CHANNELS * CHANNELS;
            if n == 0 {
                break;
            }
            let samples = &self.pending[self.taken..self.taken + n];
            for out in outs.iter_mut() {
                // A full queue (its device stopped) loses the rest.
                let room = out.queue.slots().min(n) / CHANNELS * CHANNELS;
                if let Ok(chunk) = out.queue.write_chunk_uninit(room) {
                    chunk.fill_from_iter(samples.iter().copied());
                }
            }
            self.taken += n;
            self.pushed += n as u64;
        }
    }
}

fn ask_flush(outs: &[PlayerOut]) {
    for out in outs {
        out.flush.asked.fetch_add(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ten seconds of sound whose samples tell where they are: each one is
    /// its time in ms / 10 000 (left) and its negative (right).
    struct Fake {
        at: u64,
    }

    impl AudioReader for Fake {
        fn info(&self) -> AudioInfo {
            AudioInfo {
                duration_ms: 10_000,
            }
        }
        fn next_chunk(&mut self) -> Option<AudioChunk> {
            if self.at >= 10_000 {
                return None;
            }
            let pts = self.at;
            self.at += 20;
            let samples = (0..20 * PER_MS / CHANNELS)
                .flat_map(|i| {
                    let ms = pts as f32 + i as f32 / 48.0;
                    [ms / 10_000.0, -ms / 10_000.0]
                })
                .collect();
            Some(AudioChunk {
                pts_ms: pts,
                samples,
            })
        }
    }

    struct Opener(Arc<Mutex<Vec<u64>>>);

    impl AudioOpener for Opener {
        fn open(&self, _: &Path, start_ms: u64) -> Result<Option<Box<dyn AudioReader>>, String> {
            self.0.lock().expect("lock").push(start_ms);
            // Starts at the 20 ms packet before, like a real decoder.
            Ok(Some(Box::new(Fake {
                at: start_ms / 20 * 20,
            })))
        }
    }

    /// Pulls sound like a device would for `ms` (as much as the time that
    /// really passed, even when a slow machine oversleeps), and returns
    /// where the last buffer was (ms) and its right/left ratio.
    fn listen(bus: &Bus, ms: u64) -> Option<(f32, f32)> {
        let mut out = vec![0.0f32; SAMPLE_RATE as usize * CHANNELS];
        let mut last = None;
        let start = Instant::now();
        let mut pulled = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            std::thread::sleep(Duration::from_millis(10));
            let frames = ((pulled.elapsed().as_micros() * 48 / 1000) as usize)
                .clamp(1, SAMPLE_RATE as usize);
            pulled = Instant::now();
            let buffer = &mut out[..frames * CHANNELS];
            bus.fill(buffer, CHANNELS);
            last = (buffer[0] != 0.0).then(|| (buffer[0] * 10_000.0, buffer[1] / buffer[0]));
        }
        last
    }

    #[test]
    fn plays_at_the_playhead_pauses_jumps_and_mixes_with_gain() {
        let opened = Arc::new(Mutex::new(Vec::new()));
        let started = Instant::now();
        let base = Arc::new(AtomicU64::new(2_000));
        let playing = Arc::new(AtomicBool::new(true));
        let (b, p) = (Arc::clone(&base), Arc::clone(&playing));
        let player = AudioPlayer::start(
            Arc::new(Opener(Arc::clone(&opened))),
            PathBuf::from("/song.m4a"),
            Box::new(move || Playhead {
                media_ms: b.load(Ordering::Relaxed) + started.elapsed().as_millis() as u64,
                looping: false,
                playing: p.load(Ordering::Relaxed),
            }),
            Box::new(|_| {}),
        );
        let bus = Bus::new();
        player.attach(&bus);
        assert!(player.plays_on(&bus));
        let head = || base.load(Ordering::Relaxed) + started.elapsed().as_millis() as u64;

        let (at, ratio) = listen(&bus, 400).expect("sound");
        assert!(at.abs_diff_f(head()) < 200.0, "heard {at} at {}", head());
        assert!((ratio + 1.0).abs() < 1e-3, "stereo kept");

        // A jump far ahead plays from there.
        base.fetch_add(5_000, Ordering::Relaxed);
        let (at, _) = listen(&bus, 400).expect("sound");
        assert!(at.abs_diff_f(head()) < 200.0, "heard {at} at {}", head());

        // Gain halves it.
        bus.set_gain(0.5);
        let (at, _) = listen(&bus, 200).expect("sound");
        assert!((at * 2.0).abs_diff_f(head()) < 250.0, "half: {at}");
        bus.set_gain(1.0);

        // Paused: silent at once.
        playing.store(false, Ordering::Relaxed);
        assert_eq!(listen(&bus, 100), None);

        // Detached: the bus is silent and the queue goes.
        playing.store(true, Ordering::Relaxed);
        player.detach(&bus);
        assert_eq!(listen(&bus, 100), None);
        assert!(bus.lock().is_empty());
        drop(player);
        assert!(opened.lock().expect("lock").len() >= 2);
    }

    #[test]
    fn mono_outputs_get_both_channels_and_extra_channels_stay_silent() {
        let bus = Bus::new();
        let (mut producer, consumer) = RingBuffer::new(8);
        let _ = producer.push(0.4);
        let _ = producer.push(0.2);
        bus.lock().push(BusVoice {
            player: 0,
            queue: consumer,
            flush: Arc::default(),
        });
        let mut mono = [0.0f32; 1];
        bus.fill(&mut mono, 1);
        assert!((mono[0] - 0.3).abs() < 1e-6, "{mono:?}");
        let _ = producer.push(0.4);
        let _ = producer.push(0.2);
        let mut four = [9.0f32; 4];
        bus.fill(&mut four, 4);
        assert_eq!(four, [0.4, 0.2, 0.0, 0.0]);
    }

    trait AbsDiffF {
        fn abs_diff_f(self, other: u64) -> f32;
    }

    impl AbsDiffF for f32 {
        fn abs_diff_f(self, other: u64) -> f32 {
            (self - other as f32).abs()
        }
    }
}
