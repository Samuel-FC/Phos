//! Video playback (M2-06): one player per video source, shared by every
//! placement. A player follows a playhead (where the video should be now,
//! from the live state and the shared clock), decodes just ahead of it
//! through a platform [`VideoOpener`] and hands each new frame to a sink.
//! Seeking, restarting and looping reopen the file at the right time.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

/// What a video file is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    pub fps: f32,
}

/// A decoded frame: sRGB BGRA rows of `width * 4` bytes.
#[derive(Clone, Debug)]
pub struct VideoFrame {
    /// Presentation time from the start of the file.
    pub pts_ms: u64,
    pub width: u32,
    pub height: u32,
    pub bgra: Arc<Vec<u8>>,
}

/// How a video's frames are turned to stand upright (FB-48). Phones store
/// portrait video as landscape frames with a rotation in the track; a
/// reader turns each frame so the rest of Phos sees it upright.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Turn {
    #[default]
    None,
    /// A quarter turn clockwise.
    Right,
    Half,
    /// A quarter turn anticlockwise.
    Left,
}

impl Turn {
    /// From the track's display transform (`a b c d` of an affine
    /// transform, y down). Mirrored or skewed transforms count as none.
    pub fn from_matrix(a: f64, b: f64, c: f64, d: f64) -> Self {
        let round = |v: f64| v.round() as i32;
        match (round(a), round(b), round(c), round(d)) {
            (0, 1, -1, 0) => Self::Right,
            (-1, 0, 0, -1) => Self::Half,
            (0, -1, 1, 0) => Self::Left,
            _ => Self::None,
        }
    }

    /// The upright size of a `width` × `height` stored picture.
    pub fn size(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Self::Right | Self::Left => (height, width),
            Self::None | Self::Half => (width, height),
        }
    }

    /// The frame turned upright.
    pub fn frame(self, frame: VideoFrame) -> VideoFrame {
        if self == Self::None {
            return frame;
        }
        let (w, h) = (frame.width as usize, frame.height as usize);
        let (dw, dh) = self.size(frame.width, frame.height);
        let src = frame.bgra.as_slice();
        if src.len() != w * h * 4 {
            return frame;
        }
        let mut out = vec![0u8; src.len()];
        // In tiles, so reads and writes both stay in the cache.
        const TILE: usize = 32;
        for ty in (0..h).step_by(TILE) {
            for tx in (0..w).step_by(TILE) {
                for y in ty..(ty + TILE).min(h) {
                    for x in tx..(tx + TILE).min(w) {
                        let (dx, dy) = match self {
                            Self::Right => (h - 1 - y, x),
                            Self::Half => (w - 1 - x, h - 1 - y),
                            Self::Left => (y, w - 1 - x),
                            Self::None => (x, y),
                        };
                        let from = (y * w + x) * 4;
                        let to = (dy * dw as usize + dx) * 4;
                        out[to..to + 4].copy_from_slice(&src[from..from + 4]);
                    }
                }
            }
        }
        VideoFrame {
            pts_ms: frame.pts_ms,
            width: dw,
            height: dh,
            bgra: Arc::new(out),
        }
    }
}

/// Reads frames in presentation order. Used on one thread only.
pub trait VideoReader {
    fn info(&self) -> VideoInfo;
    /// The next frame, or `None` at the end.
    fn next_frame(&mut self) -> Result<Option<VideoFrame>, String>;
}

/// Opens video files (AVFoundation on macOS).
pub trait VideoOpener: Send + Sync {
    /// Opens `path` to read from `start_ms` on (frames may start a little
    /// earlier, at the keyframe before).
    fn open(&self, path: &Path, start_ms: u64) -> Result<Box<dyn VideoReader>, String>;
}

/// Where a video should be: `media_ms` from its start (it can run past the
/// end: looping wraps it, otherwise the last frame stays).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Playhead {
    pub media_ms: u64,
    pub looping: bool,
    /// Paused: a video stands on its frame, audio falls silent.
    pub playing: bool,
    /// The cut-in point in the file: `media_ms` counts from here (FB-29).
    pub in_ms: u64,
    /// The cut-off point in the file; `None`: its end.
    pub out_ms: Option<u64>,
    /// The sound fades to silence over this long before the cut-off point
    /// (a video that fades out at its end).
    pub fade_out_ms: Option<u64>,
}

impl Playhead {
    /// Where it starts and stops in a file of `duration_ms`.
    pub fn span(&self, duration_ms: u64) -> (u64, u64) {
        let end = self.out_ms.map_or(duration_ms, |o| o.min(duration_ms));
        (self.in_ms.min(end), end)
    }
}

/// What a player reports.
#[derive(Debug)]
pub enum VideoEvent {
    Info(VideoInfo),
    Frame(VideoFrame),
    Failed(String),
}

/// Jumps further ahead than this reopen the file instead of decoding the
/// frames in between.
const SEEK_AHEAD_MS: u64 = 1500;
/// The longest a player sleeps between checks of its playhead.
const MAX_SLEEP: Duration = Duration::from_millis(20);

pub type PlayheadFn = Box<dyn Fn() -> Playhead + Send>;
pub type VideoSink = Box<dyn Fn(VideoEvent) + Send>;

/// A playing video; dropping it stops its thread.
pub struct VideoPlayer {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl VideoPlayer {
    pub fn start(
        opener: Arc<dyn VideoOpener>,
        path: PathBuf,
        playhead: PlayheadFn,
        sink: VideoSink,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        // A player left behind (see `end_soon`) stays quiet.
        let stopped = Arc::clone(&stop);
        let sink: VideoSink = Box::new(move |event| {
            if !stopped.load(Ordering::Relaxed) {
                sink(event);
            }
        });
        let thread = std::thread::Builder::new()
            .name("phos-video".into())
            .spawn(move || {
                if let Err(e) = play(opener.as_ref(), &path, &playhead, &sink, &flag) {
                    tracing::warn!(path = %path.display(), "video failed: {e}");
                    sink(VideoEvent::Failed(e));
                }
            })
            .ok();
        Self { stop, thread }
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            end_soon(thread);
        }
    }
}

/// How long dropping a player waits for its thread.
const END_WITHIN: Duration = Duration::from_millis(250);

/// Waits a moment for a player's thread, then leaves it to end by itself:
/// opening a file can take many seconds (a slow disk, Dropbox), and who
/// drops the player also looks after the outputs (FB-65).
pub(crate) fn end_soon(thread: JoinHandle<()>) {
    let asked = std::time::Instant::now();
    while !thread.is_finished() {
        if asked.elapsed() >= END_WITHIN {
            tracing::warn!(
                thread = thread.thread().name(),
                "a player is still busy with its file; not waiting for it"
            );
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let _ = thread.join();
}

/// Where in the file a playhead points, for a file of `duration_ms`: from
/// the cut-in point, wrapping at the cut-off point when it loops, else
/// staying there.
pub fn file_time(head: Playhead, duration_ms: u64) -> u64 {
    if duration_ms == 0 {
        return 0;
    }
    let (start, end) = head.span(duration_ms);
    let length = end - start;
    if length == 0 {
        start
    } else if head.looping {
        start + head.media_ms % length
    } else {
        start + head.media_ms.min(length)
    }
}

fn play(
    opener: &dyn VideoOpener,
    path: &Path,
    playhead: &PlayheadFn,
    sink: &VideoSink,
    stop: &AtomicBool,
) -> Result<(), String> {
    let mut reader = opener.open(path, 0)?;
    let info = reader.info();
    sink(VideoEvent::Info(info));
    let frame_ms = if info.fps > 0.0 {
        (1000.0 / info.fps) as u64
    } else {
        33
    };
    let mut current: Option<VideoFrame> = None;
    let mut next = reader.next_frame()?;
    let mut sent: Option<u64> = None;
    while !stop.load(Ordering::Relaxed) {
        let target = file_time(playhead(), info.duration_ms);
        let behind = current
            .as_ref()
            .is_some_and(|c| c.pts_ms > target + frame_ms);
        let far_ahead = next
            .as_ref()
            .is_some_and(|n| target > n.pts_ms + SEEK_AHEAD_MS);
        if behind || far_ahead {
            // A restart, a loop or a jump: read again from there.
            reader = opener.open(path, target)?;
            current = None;
            next = reader.next_frame()?;
        }
        // Up to the frame due now (and at least the first one).
        while let Some(frame) = next.take_if(|n| n.pts_ms <= target || current.is_none()) {
            current = Some(frame);
            next = reader.next_frame()?;
        }
        if let Some(frame) = &current
            && sent != Some(frame.pts_ms)
        {
            sent = Some(frame.pts_ms);
            sink(VideoEvent::Frame(frame.clone()));
        }
        let wait = next.as_ref().map_or(MAX_SLEEP, |n| {
            Duration::from_millis(n.pts_ms.saturating_sub(target).clamp(1, 20))
        });
        std::thread::sleep(wait.min(MAX_SLEEP));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicU64;

    /// A 1 s, 10 fps video whose frames carry their number in the first
    /// byte; counts how often it is opened.
    struct Fake {
        opened: Arc<Mutex<Vec<u64>>>,
    }

    struct FakeReader {
        next: u64,
    }

    impl VideoReader for FakeReader {
        fn info(&self) -> VideoInfo {
            VideoInfo {
                width: 1,
                height: 1,
                duration_ms: 1000,
                fps: 10.0,
            }
        }

        fn next_frame(&mut self) -> Result<Option<VideoFrame>, String> {
            if self.next >= 10 {
                return Ok(None);
            }
            let n = self.next;
            self.next += 1;
            Ok(Some(VideoFrame {
                pts_ms: n * 100,
                width: 1,
                height: 1,
                bgra: Arc::new(vec![n as u8, 0, 0, 255]),
            }))
        }
    }

    impl VideoOpener for Fake {
        fn open(&self, _: &Path, start_ms: u64) -> Result<Box<dyn VideoReader>, String> {
            self.opened.lock().expect("lock").push(start_ms);
            Ok(Box::new(FakeReader {
                next: start_ms / 100,
            }))
        }
    }

    #[test]
    fn follows_the_playhead_loops_and_seeks() {
        let opened = Arc::new(Mutex::new(Vec::new()));
        let head = Arc::new(AtomicU64::new(0));
        let (tx, rx) = crossbeam_channel::unbounded();
        let h = Arc::clone(&head);
        let player = VideoPlayer::start(
            Arc::new(Fake {
                opened: Arc::clone(&opened),
            }),
            PathBuf::from("/clip.mov"),
            Box::new(move || Playhead {
                media_ms: h.load(Ordering::Relaxed),
                looping: true,
                playing: true,
                ..Playhead::default()
            }),
            Box::new(move |event| {
                if let VideoEvent::Frame(f) = event {
                    let _ = tx.send(f.bgra[0]);
                }
            }),
        );
        let frame = |want: u8| {
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while std::time::Instant::now() < deadline {
                if let Ok(n) = rx.recv_timeout(Duration::from_millis(50))
                    && n == want
                {
                    return true;
                }
            }
            false
        };
        assert!(frame(0), "first frame at 0");
        head.store(350, Ordering::Relaxed);
        assert!(frame(3), "frame 3 at 350 ms");
        // 1.15 s loops to 150 ms: back to frame 1, by reopening.
        head.store(1150, Ordering::Relaxed);
        assert!(frame(1), "looped");
        // A jump far ahead reopens there instead of decoding everything.
        head.store(1900, Ordering::Relaxed);
        assert!(frame(9), "sought");
        drop(player);
        let opened = opened.lock().expect("lock").clone();
        assert_eq!(opened.first(), Some(&0));
        assert!(opened.len() >= 2, "{opened:?}");
        assert_eq!(
            file_time(
                Playhead {
                    media_ms: 2500,
                    ..Playhead::default()
                },
                1000
            ),
            1000
        );
        // FB-29: trimmed to 200–700 ms of the file.
        let trimmed = |media_ms, looping| Playhead {
            media_ms,
            looping,
            in_ms: 200,
            out_ms: Some(700),
            ..Playhead::default()
        };
        assert_eq!(file_time(trimmed(0, false), 1000), 200);
        assert_eq!(file_time(trimmed(300, false), 1000), 500);
        assert_eq!(
            file_time(trimmed(900, false), 1000),
            700,
            "holds at the cut-off"
        );
        assert_eq!(
            file_time(trimmed(600, true), 1000),
            300,
            "loops back to the cut-in"
        );
        let past = Playhead {
            out_ms: Some(5000),
            ..trimmed(100, false)
        };
        assert_eq!(
            file_time(past, 1000),
            300,
            "a cut-off past the end is the end"
        );
    }

    /// FB-65: a file that takes long to open (a slow disk, Dropbox) must not
    /// hold up who drops its player, nor report anything afterwards.
    #[test]
    fn dropping_a_player_does_not_wait_for_a_slow_file() {
        struct Slow(crossbeam_channel::Receiver<()>);
        impl VideoOpener for Slow {
            fn open(&self, _: &Path, _: u64) -> Result<Box<dyn VideoReader>, String> {
                let _ = self.0.recv();
                Err("gave up".into())
            }
        }
        let (release, wait) = crossbeam_channel::bounded(0);
        let (tx, rx) = crossbeam_channel::unbounded();
        let player = VideoPlayer::start(
            Arc::new(Slow(wait)),
            PathBuf::from("/slow.mov"),
            Box::new(Playhead::default),
            Box::new(move |event| {
                let _ = tx.send(event);
            }),
        );
        std::thread::sleep(Duration::from_millis(20));
        let asked = std::time::Instant::now();
        drop(player);
        assert!(asked.elapsed() < Duration::from_secs(2));
        drop(release);
        // The thread ends (its sink goes) without a word.
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5)),
            Err(crossbeam_channel::RecvTimeoutError::Disconnected)
        ));
    }

    /// FB-48: a portrait phone video, stored as a landscape frame turned a
    /// quarter right, comes out upright; the other turns too.
    #[test]
    fn frames_are_turned_upright() {
        // 3 × 2: the top row A B C, the bottom row D E F.
        let frame = VideoFrame {
            pts_ms: 7,
            width: 3,
            height: 2,
            bgra: Arc::new(b"AAAABBBBCCCCDDDDEEEEFFFF".to_vec()),
        };
        let rows = |f: &VideoFrame| {
            f.bgra
                .chunks(4)
                .map(|p| p[0] as char)
                .collect::<Vec<_>>()
                .chunks(f.width as usize)
                .map(|r| r.iter().collect::<String>())
                .collect::<Vec<_>>()
        };
        let right = Turn::from_matrix(0.0, 1.0, -1.0, 0.0);
        assert_eq!(right, Turn::Right);
        assert_eq!(right.size(1024, 576), (576, 1024));
        let up = right.frame(frame.clone());
        assert_eq!((up.width, up.height, up.pts_ms), (2, 3, 7));
        assert_eq!(rows(&up), ["DA", "EB", "FC"]);
        assert_eq!(rows(&Turn::Half.frame(frame.clone())), ["FED", "CBA"]);
        assert_eq!(rows(&Turn::Left.frame(frame.clone())), ["CF", "BE", "AD"]);
        assert_eq!(rows(&Turn::None.frame(frame)), ["ABC", "DEF"]);
        assert_eq!(Turn::from_matrix(1.0, 0.0, 0.0, 1.0), Turn::None);
        assert_eq!(
            Turn::from_matrix(-1.0, 0.0, 0.0, 1.0),
            Turn::None,
            "a mirror"
        );
    }
}
