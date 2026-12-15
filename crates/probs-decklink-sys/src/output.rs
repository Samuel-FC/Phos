//! Playing a picture out of a connector (M7-02): scheduled playback.
//!
//! The output keeps [`PREROLL`] frames in the card's queue. Each time the
//! card has shown one, it calls back, and that same frame is filled again
//! (by the [`Fill`] the owner gave) and queued one slot after the last. So
//! the card's clock paces the output and the picture is at most
//! `PREROLL` frames behind. A frame shown late or dropped moves the queue on
//! by one more slot, so it catches up instead of staying behind.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use crate::raw::{self, Callback, Com, OutputCallbackVtbl, OutputVtbl, This, VideoFrameVtbl};
use crate::{DeckLink, DisplayMode, OpenError, PixelFormat, SendPtr, failed};

/// Frames queued ahead: the output's delay, and its slack.
pub const PREROLL: usize = 3;

/// A frame to fill before it is queued.
pub struct FrameMut<'a> {
    /// Which of the output's frames this is (they take turns), so a filler
    /// can tell which ones already hold its newest picture.
    pub index: usize,
    pub width: u32,
    pub height: u32,
    pub row_bytes: usize,
    pub format: PixelFormat,
    pub bytes: &'a mut [u8],
}

/// Fills each frame before it goes out; called on the driver's thread, so
/// it must be quick (well under a frame).
pub type Fill = Box<dyn FnMut(&mut FrameMut<'_>) + Send>;

struct Playout {
    fill: Fill,
    /// When the next queued frame shows, in `scale` units.
    next: i64,
}

struct Shared {
    output: Com<OutputVtbl>,
    frames: Vec<Com<VideoFrameVtbl>>,
    mode: DisplayMode,
    format: PixelFormat,
    row_bytes: usize,
    playout: Mutex<Playout>,
    stopping: AtomicBool,
    stopped: (Mutex<bool>, Condvar),
    late: AtomicU64,
    dropped: AtomicU64,
}

impl Shared {
    /// Fills frame `index` and queues it.
    fn schedule(&self, index: usize, playout: &mut Playout) -> raw::HResult {
        let Some(frame) = self.frames.get(index) else {
            return raw::S_OK;
        };
        let mut bytes = std::ptr::null_mut();
        // SAFETY: a live frame of ours; `bytes` receives its memory.
        let hr = unsafe { (frame.vtbl().get_bytes)(frame.raw(), &raw mut bytes) };
        if hr == raw::S_OK && !bytes.is_null() {
            let len = self.row_bytes * self.mode.height as usize;
            // SAFETY: the frame was made `row_bytes` × height, and the card
            // is done with it (it came back, or was never queued), so this is
            // the only access until it is queued below.
            let bytes = unsafe { std::slice::from_raw_parts_mut(bytes.cast::<u8>(), len) };
            (playout.fill)(&mut FrameMut {
                index,
                width: self.mode.width,
                height: self.mode.height,
                row_bytes: self.row_bytes,
                format: self.format,
                bytes,
            });
        }
        let vtbl = self.output.vtbl();
        // SAFETY: a live output and frame; the card takes its own reference.
        let hr = unsafe {
            (vtbl.schedule_video_frame)(
                self.output.raw(),
                frame.raw(),
                playout.next,
                self.mode.duration,
                self.mode.scale,
            )
        };
        playout.next += self.mode.duration;
        hr
    }
}

type Me = Callback<OutputCallbackVtbl, Arc<Shared>>;

static CALLBACK: OutputCallbackVtbl = OutputCallbackVtbl {
    base: raw::Unknown {
        query_interface: Me::query_interface,
        add_ref: Me::add_ref,
        release: Me::release,
    },
    scheduled_frame_completed,
    scheduled_playback_has_stopped,
    destructors: [raw::no_destructor; 2],
};

unsafe extern "C" fn scheduled_frame_completed(
    this: This,
    frame: This,
    result: u32,
) -> raw::HResult {
    raw::guarded(|| {
        // SAFETY: the driver calls back with the object it was given.
        let shared = unsafe { Me::state(this) };
        if shared.stopping.load(Ordering::Relaxed) || result == raw::FRAME_FLUSHED {
            return raw::S_OK;
        }
        let Some(index) = shared.frames.iter().position(|f| f.raw() == frame) else {
            return raw::S_OK;
        };
        let mut playout = shared
            .playout
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if result == raw::FRAME_DISPLAYED_LATE || result == raw::FRAME_DROPPED {
            let counter = if result == raw::FRAME_DROPPED {
                &shared.dropped
            } else {
                &shared.late
            };
            counter.fetch_add(1, Ordering::Relaxed);
            playout.next += shared.mode.duration;
        }
        shared.schedule(index, &mut playout);
        raw::S_OK
    })
}

unsafe extern "C" fn scheduled_playback_has_stopped(this: This) -> raw::HResult {
    raw::guarded(|| {
        // SAFETY: the driver calls back with the object it was given.
        let shared = unsafe { Me::state(this) };
        let (stopped, changed) = &shared.stopped;
        *stopped.lock().unwrap_or_else(PoisonError::into_inner) = true;
        changed.notify_all();
        raw::S_OK
    })
}

/// A connector playing out; stops when dropped.
pub struct Output {
    shared: Arc<Shared>,
    callback: SendPtr,
}

impl DeckLink {
    /// Starts playing out of connector `device` in `mode` (a
    /// `BMDDisplayMode` code), as 8-bit BGRA when the card takes it, else
    /// 8-bit 4:2:2. `fill` draws each frame.
    pub fn open_output(&self, device: &str, mode: u32, fill: Fill) -> Result<Output, OpenError> {
        let device = self.find(device).ok_or(OpenError::NotConnected)?;
        // SAFETY: the ID names `IDeckLinkOutput_v14_2_1`, which `OutputVtbl`
        // describes.
        let output: Com<OutputVtbl> = unsafe { device.query(raw::IID_OUTPUT_V14_2_1) }
            .ok_or_else(|| OpenError::Failed("this connector can't play out".into()))?;
        Output::start(output, mode, fill)
    }
}

impl Output {
    fn start(output: Com<OutputVtbl>, code: u32, fill: Fill) -> Result<Self, OpenError> {
        let vtbl = output.vtbl();
        let this = output.raw();
        let mode = display_mode(&output, code).ok_or_else(|| {
            OpenError::Failed(format!(
                "this connector has no {} mode",
                crate::fourcc(code)
            ))
        })?;
        let format = [PixelFormat::Bgra, PixelFormat::Uyvy]
            .into_iter()
            .find(|f| supports(&output, code, *f))
            .ok_or_else(|| OpenError::Failed(format!("{} can't be played out", mode.name)))?;
        // SAFETY: a live output.
        let hr = unsafe { (vtbl.enable_video_output)(this, code, raw::OUTPUT_FLAG_DEFAULT) };
        if hr != raw::S_OK {
            return Err(failed("EnableVideoOutput", hr));
        }
        let disable = || {
            // SAFETY: a live output with video output enabled.
            unsafe { (vtbl.disable_video_output)(this) };
        };
        let row_bytes = format.row_bytes(mode.width);
        let mut frames = Vec::with_capacity(PREROLL);
        for _ in 0..PREROLL {
            let mut frame: This = std::ptr::null_mut();
            // SAFETY: a live output; `frame` receives a new reference to an
            // `IDeckLinkMutableVideoFrame_v14_2_1`, whose vtable starts with
            // the video frame's.
            let hr = unsafe {
                (vtbl.create_video_frame)(
                    this,
                    i32::try_from(mode.width).unwrap_or(i32::MAX),
                    i32::try_from(mode.height).unwrap_or(i32::MAX),
                    i32::try_from(row_bytes).unwrap_or(i32::MAX),
                    format.code(),
                    raw::FRAME_FLAG_DEFAULT,
                    &raw mut frame,
                )
            };
            // SAFETY: as above.
            match (hr, unsafe { Com::<VideoFrameVtbl>::from_raw(frame) }) {
                (raw::S_OK, Some(frame)) => frames.push(frame),
                _ => {
                    disable();
                    return Err(failed("CreateVideoFrame", hr));
                }
            }
        }
        let shared = Arc::new(Shared {
            output: output.clone(),
            frames,
            mode,
            format,
            row_bytes,
            playout: Mutex::new(Playout { fill, next: 0 }),
            stopping: AtomicBool::new(false),
            stopped: (Mutex::new(false), Condvar::new()),
            late: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
        });
        let callback = Me::create(
            &CALLBACK,
            raw::IID_OUTPUT_CALLBACK_V14_2_1,
            Arc::clone(&shared),
        );
        let me = Self {
            shared,
            callback: SendPtr(callback),
        };
        // SAFETY: a live output and our callback object; the output keeps a
        // reference to it until it is unset (in `drop`).
        let hr = unsafe { (vtbl.set_scheduled_frame_completion_callback)(this, callback) };
        if hr != raw::S_OK {
            return Err(failed("SetScheduledFrameCompletionCallback", hr));
        }
        {
            let mut playout = me
                .shared
                .playout
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for index in 0..PREROLL {
                let hr = me.shared.schedule(index, &mut playout);
                if hr != raw::S_OK {
                    return Err(failed("ScheduleVideoFrame", hr));
                }
            }
        }
        // SAFETY: a live output with frames queued.
        let hr = unsafe { (vtbl.start_scheduled_playback)(this, 0, me.shared.mode.scale, 1.0) };
        if hr != raw::S_OK {
            return Err(failed("StartScheduledPlayback", hr));
        }
        Ok(me)
    }

    /// The mode it plays.
    pub fn mode(&self) -> &DisplayMode {
        &self.shared.mode
    }

    pub fn format(&self) -> PixelFormat {
        self.shared.format
    }

    /// Frames shown late, and frames dropped, since it started.
    pub fn misses(&self) -> (u64, u64) {
        (
            self.shared.late.load(Ordering::Relaxed),
            self.shared.dropped.load(Ordering::Relaxed),
        )
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        let shared = &self.shared;
        shared.stopping.store(true, Ordering::Relaxed);
        let vtbl = shared.output.vtbl();
        let this = shared.output.raw();
        let mut actual = 0_i64;
        // SAFETY: a live output; 0 stops at once. The driver then calls
        // `scheduled_playback_has_stopped` (if playback had started).
        let hr = unsafe { (vtbl.stop_scheduled_playback)(this, 0, &raw mut actual, 0) };
        if hr == raw::S_OK {
            let (stopped, changed) = &shared.stopped;
            let guard = stopped.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = changed.wait_timeout_while(guard, Duration::from_secs(1), |s| !*s);
        }
        // SAFETY: a live output: unsetting the callback makes it release its
        // reference; then video output is turned off.
        unsafe {
            (vtbl.set_scheduled_frame_completion_callback)(this, std::ptr::null_mut());
            (vtbl.disable_video_output)(this);
        }
        // SAFETY: the reference `Me::create` gave us, not used again.
        unsafe { raw::release::<OutputCallbackVtbl, Arc<Shared>>(self.callback.0) };
    }
}

/// The modes a device can play out.
pub(crate) fn modes(device: &Com<raw::DeckLinkVtbl>) -> Vec<DisplayMode> {
    // SAFETY: the ID names `IDeckLinkOutput_v14_2_1` (`OutputVtbl`).
    let Some(output) = (unsafe { device.query::<OutputVtbl>(raw::IID_OUTPUT_V14_2_1) }) else {
        return Vec::new();
    };
    let mut iterator: This = std::ptr::null_mut();
    // SAFETY: a live output; `iterator` receives a new reference.
    let hr = unsafe { (output.vtbl().get_display_mode_iterator)(output.raw(), &raw mut iterator) };
    if hr != raw::S_OK {
        return Vec::new();
    }
    crate::list_modes(iterator)
}

fn display_mode(output: &Com<OutputVtbl>, code: u32) -> Option<DisplayMode> {
    let mut mode: This = std::ptr::null_mut();
    // SAFETY: a live output; `mode` receives a new reference.
    let hr = unsafe { (output.vtbl().get_display_mode)(output.raw(), code, &raw mut mode) };
    if hr != raw::S_OK {
        return None;
    }
    // SAFETY: an `IDeckLinkDisplayMode` reference that is ours.
    let mode = unsafe { Com::<raw::DisplayModeVtbl>::from_raw(mode) }?;
    Some(crate::describe_mode(&mode))
}

fn supports(output: &Com<OutputVtbl>, code: u32, format: PixelFormat) -> bool {
    let (mut actual, mut supported) = (0_u32, false);
    // SAFETY: a live output; the out-pointers are ours.
    let hr = unsafe {
        (output.vtbl().does_support_video_mode)(
            output.raw(),
            raw::CONNECTION_UNSPECIFIED,
            code,
            format.code(),
            raw::NO_CONVERSION,
            raw::SUPPORTED_MODE_DEFAULT,
            &raw mut actual,
            &raw mut supported,
        )
    };
    hr == raw::S_OK && supported
}
