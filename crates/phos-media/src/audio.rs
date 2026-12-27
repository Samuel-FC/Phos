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
//!
//! Live inputs (M7-08) push their sound as it arrives through a
//! [`LiveVoice`]; a bus plays it once a little is queued, so the capture's
//! and the device's clocks can wobble without clicks. A live voice has its
//! own level and a delay (FB-41): the bus waits for that much more before
//! it plays it. Every bus and live voice measures its peak level for the
//! meters.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rtrb::{Consumer, Producer, RingBuffer};

use crate::video::{Playhead, PlayheadFn, end_soon, file_time};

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
/// A live voice plays once this much is queued (its jitter buffer)…
const LIVE_START_MS: usize = 40;
/// …and drops what would queue beyond this (clock drift).
const LIVE_MAX_MS: usize = 160;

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
    /// A live voice waits for this many samples (its jitter buffer and its
    /// delay) before it plays; 0: not live.
    start: usize,
    primed: bool,
    /// The voice's own level (float bits), shared with it.
    gain: Arc<AtomicU32>,
}

/// A level of 1 (float bits), for voices without their own.
fn unity() -> Arc<AtomicU32> {
    Arc::new(AtomicU32::new(1f32.to_bits()))
}

/// Anything with a meter the UI reads (a file player's or a live voice's).
pub trait Peaks: Send + Sync {
    /// The peak level per channel (0–1, after its level, before its mute)
    /// since the last call.
    fn take_peaks(&self) -> [f32; 2];
}

/// A file player's level, mute and meter (L-02), shared by its voices on
/// every bus and read by the UI.
#[derive(Debug)]
pub struct SourceLevel {
    /// What the buses multiply it by: its level, 0 when muted.
    gain: Arc<AtomicU32>,
    /// Its level without the mute, for its meter.
    level: AtomicU32,
    peaks: [AtomicU32; 2],
}

impl SourceLevel {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            gain: unity(),
            level: AtomicU32::new(1f32.to_bits()),
            peaks: [AtomicU32::new(0), AtomicU32::new(0)],
        })
    }

    /// Its level (linear) and mute.
    pub fn set(&self, level: f32, muted: bool) {
        let gain = if muted { 0.0 } else { level };
        self.gain.store(gain.to_bits(), Ordering::Relaxed);
        self.level.store(level.to_bits(), Ordering::Relaxed);
    }

    /// Remembers the loudest of these interleaved stereo samples.
    fn measure(&self, samples: impl Iterator<Item = f32>) {
        let level = f32::from_bits(self.level.load(Ordering::Relaxed));
        let mut peak = [0.0f32; 2];
        for (k, sample) in samples.enumerate() {
            let slot = &mut peak[k % CHANNELS];
            *slot = slot.max(sample.abs());
        }
        for (slot, value) in self.peaks.iter().zip(peak) {
            slot.fetch_max((value * level).to_bits(), Ordering::Relaxed);
        }
    }
}

impl Peaks for SourceLevel {
    fn take_peaks(&self) -> [f32; 2] {
        self.peaks
            .each_ref()
            .map(|p| f32::from_bits(p.swap(0, Ordering::Relaxed)))
    }
}

/// What one audio output plays: the mix of its voices, times its gain.
pub struct Bus {
    id: u64,
    voices: Mutex<Vec<BusVoice>>,
    gain: AtomicU32,
    /// The loudest sample per channel (after the gain) since the meter last
    /// looked; float bits, which order like the values for positive floats.
    peaks: [AtomicU32; 2],
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl Bus {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            voices: Mutex::new(Vec::new()),
            gain: AtomicU32::new(1f32.to_bits()),
            peaks: [AtomicU32::new(0), AtomicU32::new(0)],
        })
    }

    /// The peak level per channel (0–1, left and right) since the last
    /// call. One reader (the meters) takes them.
    pub fn take_peaks(&self) -> [f32; 2] {
        self.peaks
            .each_ref()
            .map(|p| f32::from_bits(p.swap(0, Ordering::Relaxed)))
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
            let live = voice.start > 0;
            if live && !voice.primed {
                if voice.queue.slots() < voice.start {
                    continue;
                }
                voice.primed = true;
            }
            let asked = voice.flush.asked.load(Ordering::Acquire);
            if voice.flush.done.load(Ordering::Relaxed) != asked {
                let queued = voice.queue.slots();
                if let Ok(chunk) = voice.queue.read_chunk(queued) {
                    chunk.commit_all();
                }
                voice.flush.done.store(asked, Ordering::Release);
            }
            let n = voice.queue.slots().min(frames * CHANNELS) / CHANNELS * CHANNELS;
            if live && n < frames * CHANNELS {
                // Ran dry: wait for the buffer again.
                voice.primed = false;
            }
            let Ok(chunk) = voice.queue.read_chunk(n) else {
                continue;
            };
            let gain = gain * f32::from_bits(voice.gain.load(Ordering::Relaxed));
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
        drop(voices);
        self.measure(out, channels);
    }

    fn measure(&self, out: &[f32], channels: usize) {
        let mut peak = [0.0f32; 2];
        for frame in out.chunks_exact(channels) {
            peak[0] = peak[0].max(frame[0].abs());
            peak[1] = peak[1].max(frame.get(1).unwrap_or(&frame[0]).abs());
        }
        for (slot, value) in self.peaks.iter().zip(peak) {
            slot.fetch_max(value.to_bits(), Ordering::Relaxed);
        }
    }

    /// `live`: a live voice's delay in ms; `None` for a player's.
    fn add_voice(&self, player: u64, live: Option<u32>, gain: Arc<AtomicU32>) -> PlayerOut {
        let delay = live.map_or(0, |ms| ms as usize);
        let (producer, consumer) = RingBuffer::new(QUEUE_MS.max(LIVE_MAX_MS + delay) * PER_MS);
        let flush = Arc::new(Flush::default());
        self.lock().push(BusVoice {
            player,
            queue: consumer,
            flush: Arc::clone(&flush),
            start: live.map_or(0, |_| (LIVE_START_MS + delay) * PER_MS),
            primed: false,
            gain,
        });
        PlayerOut {
            bus: self.id,
            queue: producer,
            flush,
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
    /// Its level, mute and meter (L-02).
    level: Arc<SourceLevel>,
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
            level: SourceLevel::new(),
        });
        let thread_shared = Arc::clone(&shared);
        // A player left behind (see `end_soon`) stays quiet.
        let quiet = Arc::clone(&shared);
        let sink: AudioSink = Box::new(move |event| {
            if !quiet.stop.load(Ordering::Relaxed) {
                sink(event);
            }
        });
        let thread = std::thread::Builder::new()
            .name("phos-audio".into())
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
        let out = bus.add_voice(self.id, None, Arc::clone(&self.shared.level.gain));
        self.shared.outs().push(out);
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

    /// Its level (linear) and mute (L-02).
    pub fn set_sound(&self, level: f32, muted: bool) {
        self.shared.level.set(level, muted);
    }

    /// Its level and meter, for the UI.
    pub fn level(&self) -> Arc<SourceLevel> {
        Arc::clone(&self.shared.level)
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
            end_soon(thread);
        }
    }
}

/// Sound that arrives as it happens (a camera's sound input, an NDI
/// source, a screen capture): the capture pushes it, and every bus it is
/// attached to plays it a moment later.
pub struct LiveVoice {
    id: u64,
    outs: Mutex<Vec<PlayerOut>>,
    buses: Mutex<Vec<Arc<Bus>>>,
    /// Whether it plays anywhere, readable without a lock.
    wanted: AtomicBool,
    /// What the buses multiply it by: its level, 0 when muted.
    gain: Arc<AtomicU32>,
    /// Its level without the mute, for its meter.
    level: AtomicU32,
    delay_ms: AtomicU32,
    /// The loudest sample per channel (after its level) since the meter
    /// last looked.
    peaks: [AtomicU32; 2],
}

impl LiveVoice {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            outs: Mutex::new(Vec::new()),
            buses: Mutex::new(Vec::new()),
            wanted: AtomicBool::new(false),
            gain: unity(),
            level: AtomicU32::new(1f32.to_bits()),
            delay_ms: AtomicU32::new(0),
            peaks: [AtomicU32::new(0), AtomicU32::new(0)],
        })
    }

    /// Its level (linear), mute and delay (FB-41). A new delay starts its
    /// queues again: the buses wait for that much before they play it.
    pub fn set_sound(&self, level: f32, muted: bool, delay_ms: u32) {
        let gain = if muted { 0.0 } else { level };
        self.gain.store(gain.to_bits(), Ordering::Relaxed);
        self.level.store(level.to_bits(), Ordering::Relaxed);
        if self.delay_ms.swap(delay_ms, Ordering::Relaxed) != delay_ms {
            let buses = self
                .buses
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            self.set_buses(&[]);
            self.set_buses(&buses);
        }
    }

    /// The peak level per channel (0–1, after its level) since the last
    /// call.
    pub fn take_peaks(&self) -> [f32; 2] {
        Peaks::take_peaks(self)
    }

    /// Plays on exactly these buses.
    pub fn set_buses(&self, wanted: &[Arc<Bus>]) {
        self.wanted.store(!wanted.is_empty(), Ordering::Relaxed);
        let mut buses = self.buses.lock().unwrap_or_else(PoisonError::into_inner);
        let mut outs = self.outs.lock().unwrap_or_else(PoisonError::into_inner);
        buses.retain(|bus| {
            let keep = wanted.iter().any(|w| w.id == bus.id);
            if !keep {
                bus.lock().retain(|v| v.player != self.id);
                outs.retain(|o| o.bus != bus.id);
            }
            keep
        });
        for bus in wanted {
            if !buses.iter().any(|b| b.id == bus.id) {
                let delay = self.delay_ms.load(Ordering::Relaxed);
                outs.push(bus.add_voice(self.id, Some(delay), Arc::clone(&self.gain)));
                buses.push(Arc::clone(bus));
            }
        }
    }

    /// Whether it plays anywhere (a capture can skip its sound otherwise).
    pub fn wanted(&self) -> bool {
        self.wanted.load(Ordering::Relaxed)
    }

    /// Queues 48 kHz stereo samples (interleaved) on every bus. Called on
    /// the capture's thread, which may be a realtime one: it never waits,
    /// and drops the sound while the buses change.
    pub fn push(&self, samples: &[f32]) {
        let samples = &samples[..samples.len() / CHANNELS * CHANNELS];
        let level = f32::from_bits(self.level.load(Ordering::Relaxed));
        let mut peak = [0.0f32; 2];
        for frame in samples.as_chunks::<CHANNELS>().0 {
            peak[0] = peak[0].max(frame[0].abs());
            peak[1] = peak[1].max(frame[1].abs());
        }
        for (slot, value) in self.peaks.iter().zip(peak) {
            slot.fetch_max((value * level).to_bits(), Ordering::Relaxed);
        }
        let Ok(mut outs) = self.outs.try_lock() else {
            return;
        };
        let most = (LIVE_MAX_MS + self.delay_ms.load(Ordering::Relaxed) as usize) * PER_MS;
        for out in outs.iter_mut() {
            let queued = out.queue.buffer().capacity() - out.queue.slots();
            let room = most.saturating_sub(queued);
            let n = samples.len().min(room) / CHANNELS * CHANNELS;
            if let Ok(chunk) = out.queue.write_chunk_uninit(n) {
                chunk.fill_from_iter(samples.iter().copied());
            }
        }
    }
}

impl Peaks for LiveVoice {
    fn take_peaks(&self) -> [f32; 2] {
        self.peaks
            .each_ref()
            .map(|p| f32::from_bits(p.swap(0, Ordering::Relaxed)))
    }
}

impl Drop for LiveVoice {
    fn drop(&mut self) {
        self.set_buses(&[]);
    }
}

/// Turns sound of any rate and channel count into 48 kHz stereo, by linear
/// interpolation (plenty for a camera or a stream). It keeps its place
/// between chunks, and its buffers, so it does not allocate once warm.
#[derive(Default)]
pub struct Resampler {
    /// Where the next output frame falls, in input frames after `last`.
    pos: f64,
    last: [f32; 2],
    stereo: Vec<f32>,
    out: Vec<f32>,
}

impl Resampler {
    pub fn new() -> Self {
        Self::default()
    }

    /// `input`: interleaved frames of `channels` at `rate` Hz; the first
    /// two channels (a mono input on both sides).
    pub fn interleaved(&mut self, input: &[f32], channels: usize, rate: u32) -> &[f32] {
        self.pick(input, channels, [0, 1], rate)
    }

    /// Like [`Resampler::interleaved`], with the channels `pair` (counted
    /// from 0) as left and right (FB-41: channels 3–4 of a Dante Virtual
    /// Soundcard). A channel the input lacks reads its last one.
    pub fn pick(&mut self, input: &[f32], channels: usize, pair: [usize; 2], rate: u32) -> &[f32] {
        let channels = channels.max(1);
        let [left, right] = pair.map(|c| c.min(channels - 1));
        self.stereo.clear();
        for frame in input.chunks_exact(channels) {
            self.stereo.push(frame[left]);
            self.stereo.push(frame[right]);
        }
        self.resample(rate)
    }

    /// `planes`: one slice per channel, at `rate` Hz.
    pub fn planar(&mut self, planes: &[&[f32]], rate: u32) -> &[f32] {
        self.stereo.clear();
        let Some(left) = planes.first() else {
            return &[];
        };
        let right = planes.get(1).unwrap_or(left);
        for (l, r) in left.iter().zip(right.iter()) {
            self.stereo.push(*l);
            self.stereo.push(*r);
        }
        self.resample(rate)
    }

    fn resample(&mut self, rate: u32) -> &[f32] {
        if rate == SAMPLE_RATE || rate == 0 {
            if let [.., l, r] = self.stereo[..] {
                self.last = [l, r];
            }
            return &self.stereo;
        }
        let step = f64::from(rate) / f64::from(SAMPLE_RATE);
        let n = self.stereo.len() / CHANNELS;
        self.out.clear();
        // Frame 0 is the last one of the previous chunk, 1..=n this one's.
        let frame = |i: usize, c: usize| {
            if i == 0 {
                self.last[c]
            } else {
                self.stereo[(i - 1) * CHANNELS + c]
            }
        };
        while self.pos + 1.0 <= n as f64 {
            let i = self.pos as usize;
            let t = (self.pos - i as f64) as f32;
            for c in 0..CHANNELS {
                let (a, b) = (frame(i, c), frame(i + 1, c));
                self.out.push(a + (b - a) * t);
            }
            self.pos += step;
        }
        self.pos -= n as f64;
        if n > 0 {
            self.last = [frame(n, 0), frame(n, 1)];
        }
        &self.out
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
            head.in_ms + head.media_ms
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
        // FB-29: the trim points, and the fade before the cut-off point.
        let (start, end) = head.span(self.duration_ms);
        let cut = head.out_ms.is_some() && self.duration_ms > 0;
        let length = end - start;
        while self.pushed < target && !self.ended {
            if self.taken >= self.pending.len() {
                let chunk = self.reader.as_mut().and_then(|r| r.next_chunk());
                // Sound past the cut-off point is not played.
                let chunk = chunk.filter(|c| !cut || c.pts_ms < end).map(|mut c| {
                    if cut {
                        let keep = ((end - c.pts_ms) as usize * PER_MS) / CHANNELS * CHANNELS;
                        c.samples.truncate(keep);
                    }
                    c
                });
                match chunk {
                    Some(chunk) => {
                        self.pending = chunk.samples;
                        self.taken = 0;
                        continue;
                    }
                    None if head.looping && self.duration_ms > 0 => {
                        if !self.open(start) {
                            self.ended = true;
                        }
                        self.skip_to(start);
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
            // The level of the sample `k` places on: down to silence at the
            // cut-off point while the end fades.
            let (base_ms, pushed) = (self.base_ms, self.pushed);
            let level = |k: usize| match head.fade_out_ms {
                Some(fade) if !head.looping && length > 0 => {
                    let at = base_ms + (pushed + k as u64) / PER_MS as u64;
                    let left = length.saturating_sub(at);
                    if fade == 0 {
                        if left == 0 { 0.0 } else { 1.0 }
                    } else {
                        (left as f32 / fade as f32).min(1.0)
                    }
                }
                _ => 1.0,
            };
            self.shared
                .level
                .measure(samples.iter().enumerate().map(|(k, s)| s * level(k)));
            for out in outs.iter_mut() {
                // A full queue (its device stopped) loses the rest.
                let room = out.queue.slots().min(n) / CHANNELS * CHANNELS;
                if let Ok(chunk) = out.queue.write_chunk_uninit(room) {
                    chunk.fill_from_iter(samples.iter().enumerate().map(|(k, s)| s * level(k)));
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

    /// FB-65: as for a video (`end_soon`).
    #[test]
    fn dropping_a_player_does_not_wait_for_a_slow_file() {
        struct Slow(Mutex<std::sync::mpsc::Receiver<()>>);
        impl AudioOpener for Slow {
            fn open(&self, _: &Path, _: u64) -> Result<Option<Box<dyn AudioReader>>, String> {
                let _ = self.0.lock().expect("lock").recv();
                Err("gave up".into())
            }
        }
        let (release, wait) = std::sync::mpsc::channel();
        let (tx, rx) = std::sync::mpsc::channel();
        let player = AudioPlayer::start(
            Arc::new(Slow(Mutex::new(wait))),
            PathBuf::from("/slow.wav"),
            Box::new(|| Playhead {
                playing: true,
                ..Playhead::default()
            }),
            Box::new(move |event| {
                let _ = tx.send(event);
            }),
        );
        player.attach(&Bus::new());
        std::thread::sleep(Duration::from_millis(100));
        let asked = Instant::now();
        drop(player);
        assert!(asked.elapsed() < Duration::from_secs(2));
        drop(release);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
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
                ..Playhead::default()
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
            start: 0,
            primed: false,
            gain: unity(),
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

    #[test]
    fn live_sound_waits_for_its_buffer_and_meters_measure() {
        let voice = LiveVoice::new();
        let bus = Bus::new();
        voice.set_buses(&[Arc::clone(&bus)]);
        assert!(voice.wanted());
        let mut out = vec![0.0f32; 480 * CHANNELS];
        // 20 ms is not enough to start.
        voice.push(&[0.5; 20 * PER_MS]);
        bus.fill(&mut out, CHANNELS);
        assert!(out.iter().all(|s| *s == 0.0));
        // 40 ms is: 10 ms plays, at the bus's gain.
        voice.push(&[0.5; 20 * PER_MS]);
        bus.set_gain(0.5);
        bus.fill(&mut out, CHANNELS);
        assert!(out.iter().all(|s| (*s - 0.25).abs() < 1e-6));
        assert_eq!(bus.take_peaks(), [0.25, 0.25]);
        assert_eq!(bus.take_peaks(), [0.0, 0.0], "taken");
        // More than the limit is dropped.
        voice.push(&vec![0.5; 400 * PER_MS]);
        let queued = bus.lock()[0].queue.slots();
        assert_eq!(queued, LIVE_MAX_MS * PER_MS);
        voice.set_buses(&[]);
        assert!(bus.lock().is_empty() && !voice.wanted());
    }

    /// FB-41: a live voice's own level and mute, its meter, and a delay the
    /// bus waits for.
    /// L-02: a file player's level and mute apply on every bus, and its
    /// meter reads after the level, before the mute.
    #[test]
    fn a_players_level_mute_and_meter() {
        let started = Instant::now();
        let player = AudioPlayer::start(
            Arc::new(Opener(Arc::default())),
            PathBuf::from("/song.m4a"),
            Box::new(move || Playhead {
                media_ms: 5_000 + started.elapsed().as_millis() as u64,
                looping: false,
                playing: true,
                ..Playhead::default()
            }),
            Box::new(|_| {}),
        );
        let bus = Bus::new();
        player.attach(&bus);
        let level = player.level();
        let (full, _) = listen(&bus, 300).expect("sound");
        let peak = level.take_peaks();
        assert!(peak[0] > 0.4 && peak[1] > 0.4, "{peak:?}");
        player.set_sound(0.5, false);
        // What is already queued plays at the new level too.
        let (half, _) = listen(&bus, 200).expect("sound");
        assert!(half < full * 0.75, "half: {half} after {full}");
        let _ = level.take_peaks();
        player.set_sound(0.5, true);
        assert_eq!(listen(&bus, 150), None, "muted");
        std::thread::sleep(Duration::from_millis(100));
        let muted = level.take_peaks();
        assert!(muted[0] > 0.2, "the meter still shows it: {muted:?}");
    }

    #[test]
    fn live_sound_has_a_level_a_mute_and_a_delay() {
        let voice = LiveVoice::new();
        let bus = Bus::new();
        voice.set_buses(&[Arc::clone(&bus)]);
        voice.set_sound(0.5, false, 100);
        let mut out = vec![0.0f32; 480 * CHANNELS];
        // 120 ms is not enough with 100 ms of delay (it needs 140)…
        voice.push(&[0.8; 120 * PER_MS]);
        bus.fill(&mut out, CHANNELS);
        assert!(out.iter().all(|s| *s == 0.0), "waits for its delay");
        assert_eq!(voice.take_peaks(), [0.4, 0.4], "the meter after the level");
        // …140 ms is: it plays at its level.
        voice.push(&[0.8; 20 * PER_MS]);
        bus.fill(&mut out, CHANNELS);
        assert!(
            out.iter().all(|s| (*s - 0.4).abs() < 1e-6),
            "{:?}",
            &out[..4]
        );
        // It holds up to its delay more than other live sound.
        voice.push(&vec![0.8; 600 * PER_MS]);
        let queued = bus.lock()[0].queue.slots();
        assert_eq!(queued, (LIVE_MAX_MS + 100) * PER_MS);
        // Muted: silent on the bus, still measured.
        voice.set_sound(0.5, true, 100);
        bus.fill(&mut out, CHANNELS);
        assert!(out.iter().all(|s| *s == 0.0), "muted");
        voice.push(&[0.8; 10 * PER_MS]);
        assert_eq!(voice.take_peaks(), [0.4, 0.4], "a muted voice is measured");
        // A new delay starts its queue again.
        voice.set_sound(1.0, false, 0);
        assert_eq!(bus.lock().len(), 1);
        assert_eq!(bus.lock()[0].queue.slots(), 0);
        assert_eq!(bus.lock()[0].start, LIVE_START_MS * PER_MS);
    }

    #[test]
    fn channels_are_picked_from_many() {
        let mut r = Resampler::new();
        // Four channels at 48 kHz: 1–2, 3–4 and 3 on both sides.
        let input = [0.1f32, 0.2, 0.3, 0.4].repeat(3);
        assert_eq!(r.pick(&input, 4, [2, 3], SAMPLE_RATE), [0.3, 0.4].repeat(3));
        assert_eq!(r.pick(&input, 4, [2, 2], SAMPLE_RATE), [0.3, 0.3].repeat(3));
        assert_eq!(r.pick(&input, 4, [0, 1], SAMPLE_RATE), [0.1, 0.2].repeat(3));
        // A channel the input lacks reads its last one.
        assert_eq!(r.pick(&input, 4, [6, 7], SAMPLE_RATE), [0.4, 0.4].repeat(3));
    }

    #[test]
    fn resamples_to_48k_stereo() {
        let mut r = Resampler::new();
        // 44.1 kHz mono, a ramp: one second gives one second.
        let input: Vec<f32> = (0..44_100).map(|i| i as f32 / 44_100.0).collect();
        let mut total = 0;
        let mut last = 0.0;
        for chunk in input.chunks(441) {
            let out = r.interleaved(chunk, 1, 44_100);
            total += out.len();
            for frame in out.as_chunks::<2>().0 {
                assert_eq!(frame[0], frame[1], "mono goes to both");
                assert!(frame[0] + 1e-4 >= last, "still a ramp");
                last = frame[0];
            }
        }
        assert!((total as i64 - 96_000).abs() <= 4, "{total}");
        // 48 kHz planar passes through, first two channels.
        let (a, b, c) = ([0.1f32; 4], [0.2f32; 4], [0.9f32; 4]);
        let out = r.planar(&[&a, &b, &c], SAMPLE_RATE).to_vec();
        assert_eq!(out, [0.1, 0.2].repeat(4));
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
