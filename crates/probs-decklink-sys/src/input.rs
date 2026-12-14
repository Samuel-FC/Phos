//! Capturing a connector's signal (M7-03).
//!
//! Capture starts in 1080p50 (or the first mode the connector has) and,
//! where the card detects formats, follows whatever arrives: on a change
//! the driver calls back and capture restarts in the new mode, as 8-bit
//! 4:2:2 for a YUV signal or 8-bit BGRA (ARGB where BGRA isn't offered)
//! for an RGB one.

use std::sync::{Arc, Mutex, PoisonError};

use crate::raw::{
    self, AudioPacketVtbl, Callback, Com, DisplayModeVtbl, InputCallbackVtbl, InputVtbl, This,
    VideoFrameVtbl,
};
use crate::{DeckLink, DisplayMode, OpenError, PixelFormat, SendPtr, failed};

/// 1080p50, where capture starts.
const START_MODE: u32 = 0x4870_3530; // 'Hp50'
/// Sound comes as 48 kHz, 16-bit, two channels (SDI channels 1 and 2).
pub const SOUND_CHANNELS: usize = 2;

/// A captured picture, valid for the call it is passed to.
pub struct VideoIn<'a> {
    pub width: u32,
    pub height: u32,
    pub row_bytes: usize,
    pub format: PixelFormat,
    pub bytes: &'a [u8],
}

/// Receives each picture; `None` while no signal arrives. Called on the
/// driver's thread.
pub type OnVideo = Box<dyn FnMut(Option<VideoIn<'_>>) + Send>;
/// Receives the sound with each picture: 48 kHz, 16-bit, two channels
/// interleaved.
pub type OnSound = Box<dyn FnMut(&[i16]) + Send>;

/// The mode an input captures now.
pub type InputMode = DisplayMode;

struct Handlers {
    video: OnVideo,
    sound: Option<OnSound>,
}

struct Shared {
    input: Com<InputVtbl>,
    handlers: Mutex<Handlers>,
    mode: Mutex<DisplayMode>,
}

type Me = Callback<InputCallbackVtbl, Arc<Shared>>;

static CALLBACK: InputCallbackVtbl = InputCallbackVtbl {
    base: raw::Unknown {
        query_interface: Me::query_interface,
        add_ref: Me::add_ref,
        release: Me::release,
    },
    video_input_format_changed,
    video_input_frame_arrived,
    destructors: [raw::no_destructor; 2],
};

unsafe extern "C" fn video_input_format_changed(
    this: This,
    events: u32,
    mode: This,
    detected: u32,
) -> raw::HResult {
    raw::guarded(|| {
        if events & (raw::INPUT_DISPLAY_MODE_CHANGED | raw::INPUT_COLORSPACE_CHANGED) == 0 {
            return raw::S_OK;
        }
        // SAFETY: the driver calls back with the object it was given, and
        // lends `mode` (an `IDeckLinkDisplayMode`) for this call.
        let (shared, mode) = unsafe { (Me::state(this), Com::<DisplayModeVtbl>::borrowed(mode)) };
        let Some(mode) = mode else {
            return raw::S_OK;
        };
        let mode = crate::describe_mode(&mode);
        let format = if detected & raw::DETECTED_RGB444 != 0 {
            if supports(&shared.input, mode.code, PixelFormat::Bgra) {
                PixelFormat::Bgra
            } else {
                PixelFormat::Argb
            }
        } else {
            PixelFormat::Uyvy
        };
        let vtbl = shared.input.vtbl();
        let this = shared.input.raw();
        // SAFETY: a live input: restart capture in the new mode, as the
        // SDK's CapturePreview sample does from this callback.
        unsafe {
            (vtbl.stop_streams)(this);
            (vtbl.enable_video_input)(
                this,
                mode.code,
                format.code(),
                raw::INPUT_ENABLE_FORMAT_DETECTION,
            );
            (vtbl.flush_streams)(this);
            (vtbl.start_streams)(this);
        }
        *shared.mode.lock().unwrap_or_else(PoisonError::into_inner) = mode;
        raw::S_OK
    })
}

unsafe extern "C" fn video_input_frame_arrived(
    this: This,
    frame: This,
    audio: This,
) -> raw::HResult {
    raw::guarded(|| {
        // SAFETY: the driver calls back with the object it was given, and
        // lends the frame and the sound packet (either may be null) for this
        // call.
        let (shared, frame, audio) = unsafe {
            (
                Me::state(this),
                Com::<VideoFrameVtbl>::borrowed(frame),
                Com::<AudioPacketVtbl>::borrowed(audio),
            )
        };
        let mut handlers = shared
            .handlers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(frame) = frame {
            deliver(&frame, &mut handlers.video);
        }
        if let (Some(audio), Some(sound)) = (audio, handlers.sound.as_mut()) {
            let vtbl = audio.vtbl();
            let mut bytes = std::ptr::null_mut();
            // SAFETY: a live packet; `bytes` receives its samples.
            let (count, hr) = unsafe {
                (
                    (vtbl.get_sample_frame_count)(audio.raw()),
                    (vtbl.get_bytes)(audio.raw(), &raw mut bytes),
                )
            };
            if let (raw::S_OK, Ok(count)) = (hr, usize::try_from(count))
                && !bytes.is_null()
                && count > 0
            {
                // SAFETY: capture was enabled as 16-bit with two channels, so
                // the packet holds `count` × 2 samples, valid for this call.
                let samples = unsafe {
                    std::slice::from_raw_parts(bytes.cast::<i16>(), count * SOUND_CHANNELS)
                };
                sound(samples);
            }
        }
        raw::S_OK
    })
}

fn deliver(frame: &Com<VideoFrameVtbl>, video: &mut OnVideo) {
    let vtbl = frame.vtbl();
    let this = frame.raw();
    // SAFETY: a live frame; plain getters.
    let (flags, width, height, row_bytes, code) = unsafe {
        (
            (vtbl.get_flags)(this),
            (vtbl.get_width)(this),
            (vtbl.get_height)(this),
            (vtbl.get_row_bytes)(this),
            (vtbl.get_pixel_format)(this),
        )
    };
    if flags & raw::FRAME_HAS_NO_INPUT_SOURCE != 0 {
        video(None);
        return;
    }
    let (Ok(width), Ok(height), Ok(row_bytes), Some(format)) = (
        u32::try_from(width),
        u32::try_from(height),
        usize::try_from(row_bytes),
        PixelFormat::from_code(code),
    ) else {
        return;
    };
    let mut bytes = std::ptr::null_mut();
    // SAFETY: a live frame; `bytes` receives its memory.
    let hr = unsafe { (vtbl.get_bytes)(this, &raw mut bytes) };
    if hr != raw::S_OK || bytes.is_null() {
        return;
    }
    // SAFETY: the frame holds `row_bytes` × height bytes, valid while the
    // driver lends it (this call).
    let bytes =
        unsafe { std::slice::from_raw_parts(bytes.cast::<u8>(), row_bytes * height as usize) };
    video(Some(VideoIn {
        width,
        height,
        row_bytes,
        format,
        bytes,
    }));
}

/// A connector capturing; stops when dropped.
pub struct Input {
    shared: Arc<Shared>,
    callback: SendPtr,
    sound: bool,
}

impl DeckLink {
    /// Starts capturing connector `device`. `sound`, if given, receives the
    /// signal's first two channels.
    pub fn open_input(
        &self,
        device: &str,
        video: OnVideo,
        sound: Option<OnSound>,
    ) -> Result<Input, OpenError> {
        let device = self.find(device).ok_or(OpenError::NotConnected)?;
        let detects = crate::attributes(&device)
            .and_then(|a| crate::flag(&a, raw::ATTR_SUPPORTS_INPUT_FORMAT_DETECTION))
            .unwrap_or(false);
        // SAFETY: the ID names `IDeckLinkInput_v14_2_1` (`InputVtbl`).
        let input: Com<InputVtbl> = unsafe { device.query(raw::IID_INPUT_V14_2_1) }
            .ok_or_else(|| OpenError::Failed("this connector can't capture".into()))?;
        let all = modes_of(&input);
        let start = all
            .iter()
            .find(|m| m.code == START_MODE)
            .or_else(|| all.first())
            .cloned()
            .ok_or_else(|| OpenError::Failed("this connector has no input modes".into()))?;
        let vtbl = input.vtbl();
        let this = input.raw();
        let wants_sound = sound.is_some();
        let shared = Arc::new(Shared {
            input: input.clone(),
            handlers: Mutex::new(Handlers { video, sound }),
            mode: Mutex::new(start.clone()),
        });
        let callback = Me::create(
            &CALLBACK,
            raw::IID_INPUT_CALLBACK_V14_2_1,
            Arc::clone(&shared),
        );
        let mut me = Input {
            shared,
            callback: SendPtr(callback),
            sound: false,
        };
        // SAFETY: a live input and our callback object, which the input
        // keeps a reference to until it is unset (in `drop`).
        let hr = unsafe { (vtbl.set_callback)(this, callback) };
        if hr != raw::S_OK {
            return Err(failed("SetCallback", hr));
        }
        let flags = if detects {
            raw::INPUT_ENABLE_FORMAT_DETECTION
        } else {
            raw::INPUT_FLAG_DEFAULT
        };
        // SAFETY: a live input.
        let hr =
            unsafe { (vtbl.enable_video_input)(this, start.code, raw::FORMAT_8BIT_YUV, flags) };
        if hr != raw::S_OK {
            return Err(failed("EnableVideoInput", hr));
        }
        if wants_sound {
            // SAFETY: a live input. Without sound the pictures still come.
            let hr = unsafe {
                (vtbl.enable_audio_input)(
                    this,
                    raw::AUDIO_RATE_48K,
                    raw::AUDIO_16BIT,
                    SOUND_CHANNELS as u32,
                )
            };
            me.sound = hr == raw::S_OK;
        }
        // SAFETY: a live input with video enabled.
        let hr = unsafe { (vtbl.start_streams)(this) };
        if hr != raw::S_OK {
            return Err(failed("StartStreams", hr));
        }
        Ok(me)
    }
}

impl Input {
    /// The mode it captures now (it follows the signal where the card can).
    pub fn mode(&self) -> InputMode {
        self.shared
            .mode
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        let vtbl = self.shared.input.vtbl();
        let this = self.shared.input.raw();
        // SAFETY: a live input: stop, make it release our callback, turn
        // capture off.
        unsafe {
            (vtbl.stop_streams)(this);
            (vtbl.set_callback)(this, std::ptr::null_mut());
            (vtbl.disable_video_input)(this);
            if self.sound {
                (vtbl.disable_audio_input)(this);
            }
        }
        // SAFETY: the reference `Me::create` gave us, not used again.
        unsafe { raw::release::<InputCallbackVtbl, Arc<Shared>>(self.callback.0) };
    }
}

/// The modes a device can capture.
pub(crate) fn modes(device: &Com<raw::DeckLinkVtbl>) -> Vec<DisplayMode> {
    // SAFETY: the ID names `IDeckLinkInput_v14_2_1` (`InputVtbl`).
    match unsafe { device.query::<InputVtbl>(raw::IID_INPUT_V14_2_1) } {
        Some(input) => modes_of(&input),
        None => Vec::new(),
    }
}

fn modes_of(input: &Com<InputVtbl>) -> Vec<DisplayMode> {
    let mut iterator: This = std::ptr::null_mut();
    // SAFETY: a live input; `iterator` receives a new reference.
    let hr = unsafe { (input.vtbl().get_display_mode_iterator)(input.raw(), &raw mut iterator) };
    if hr != raw::S_OK {
        return Vec::new();
    }
    crate::list_modes(iterator)
}

fn supports(input: &Com<InputVtbl>, code: u32, format: PixelFormat) -> bool {
    let (mut actual, mut supported) = (0_u32, false);
    // SAFETY: a live input; the out-pointers are ours.
    let hr = unsafe {
        (input.vtbl().does_support_video_mode)(
            input.raw(),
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
