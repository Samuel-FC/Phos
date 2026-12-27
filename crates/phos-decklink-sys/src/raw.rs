//! The DeckLink API's COM interfaces, written by hand from the DeckLink SDK
//! 16.6 headers. Where an interface changed after Desktop Video 14, the
//! version that 14 has is bound (`_v14_2_1`, `_v15_3_1`): newer drivers
//! still answer to it, so one build works with Desktop Video 14 to 16
//! (FB-22).
//!
//! Only the methods Phos calls are named; the others are kept as reserved
//! slots, so each method sits where the C++ compiler puts it. The slots, the
//! interface IDs and the constants were checked by compiling the headers on
//! arm64 macOS: `IUnknown`'s three methods come first, then each class's
//! own methods, then its virtual destructor (two slots) — which is why a
//! derived frame's own methods start at slot 13, not 11.
//!
//! These declarations are derived from the SDK headers, whose licence
//! notice must travel with them: see `SDK-NOTICE.txt` next to `Cargo.toml`.

use std::ffi::c_void;
use std::panic::AssertUnwindSafe;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, Ordering};

use objc2_core_foundation::{CFRetained, CFString};

pub(crate) type HResult = i32;
pub(crate) const S_OK: HResult = 0;
pub(crate) const E_NOINTERFACE: HResult = 0x8000_0004_u32 as i32;
pub(crate) const E_ACCESSDENIED: HResult = 0x8000_0009_u32 as i32;

/// An interface ID (`CFUUIDBytes`, passed by value as `REFIID`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Iid([u8; 16]);

const fn iid(bytes: u128) -> Iid {
    Iid(bytes.to_be_bytes())
}

pub(crate) const IID_UNKNOWN: Iid = iid(0x0000_0000_0000_0000_C000_0000_0000_0046);
pub(crate) const IID_PROFILE_ATTRIBUTES_V15_3_1: Iid =
    iid(0x17D4_BF8E_4911_473A_80A0_731C_F6FF_345B);
pub(crate) const IID_PROFILE_ATTRIBUTES: Iid = iid(0xF475_51D7_AD22_47AF_BCFD_6BE8_8AA8_79D9);
pub(crate) const IID_OUTPUT_V14_2_1: Iid = iid(0xBE2D_9020_461E_442F_84B7_E949_CB95_3B9D);
pub(crate) const IID_INPUT_V14_2_1: Iid = iid(0xC21C_DB6E_F414_46E4_A636_80A5_66E0_ED37);
pub(crate) const IID_OUTPUT_CALLBACK_V14_2_1: Iid = iid(0x20AA_5225_1958_47CB_820B_80A8_D521_A6EE);
pub(crate) const IID_INPUT_CALLBACK_V14_2_1: Iid = iid(0xC6FC_E4C9_C4E4_4047_82FB_5D23_8232_A902);
pub(crate) const IID_DEVICE_CALLBACK: Iid = iid(0x4997_053B_0ADF_4CC8_AC70_7A50_C4BE_728F);

/// `BMDDeckLinkAttributeID` and `BMDDeckLinkAPIInformationID` values.
pub(crate) const ATTR_SUPPORTS_INPUT_FORMAT_DETECTION: u32 = 0x696E_6664; // 'infd'
pub(crate) const ATTR_SUB_DEVICE_INDEX: u32 = 0x7375_6269; // 'subi'
pub(crate) const ATTR_PERSISTENT_ID: u32 = 0x7065_6964; // 'peid'
pub(crate) const ATTR_TOPOLOGICAL_ID: u32 = 0x746F_6964; // 'toid'
pub(crate) const ATTR_VIDEO_IO_SUPPORT: u32 = 0x7669_6F73; // 'vios'
pub(crate) const API_VERSION: u32 = 0x7665_7273; // 'vers'

/// `BMDVideoIOSupport` bits.
pub(crate) const SUPPORTS_CAPTURE: i64 = 1;
pub(crate) const SUPPORTS_PLAYBACK: i64 = 2;

/// `BMDPixelFormat` values.
pub(crate) const FORMAT_8BIT_YUV: u32 = 0x3276_7579; // '2vuy'
pub(crate) const FORMAT_8BIT_ARGB: u32 = 0x20;
pub(crate) const FORMAT_8BIT_BGRA: u32 = 0x4247_5241; // 'BGRA'

pub(crate) const CONNECTION_UNSPECIFIED: u32 = 0;
pub(crate) const NO_CONVERSION: u32 = 0x6E6F_6E65; // 'none'
pub(crate) const SUPPORTED_MODE_DEFAULT: u32 = 0;
pub(crate) const OUTPUT_FLAG_DEFAULT: u32 = 0;
pub(crate) const FRAME_FLAG_DEFAULT: u32 = 0;
pub(crate) const FRAME_HAS_NO_INPUT_SOURCE: u32 = 0x8000_0000;
pub(crate) const INPUT_FLAG_DEFAULT: u32 = 0;
pub(crate) const INPUT_ENABLE_FORMAT_DETECTION: u32 = 1;

/// `BMDOutputFrameCompletionResult`.
pub(crate) const FRAME_DISPLAYED_LATE: u32 = 1;
pub(crate) const FRAME_DROPPED: u32 = 2;
pub(crate) const FRAME_FLUSHED: u32 = 3;

/// `BMDVideoInputFormatChangedEvents` and `BMDDetectedVideoInputFormatFlags`.
pub(crate) const INPUT_DISPLAY_MODE_CHANGED: u32 = 1;
pub(crate) const INPUT_COLORSPACE_CHANGED: u32 = 4;
pub(crate) const DETECTED_RGB444: u32 = 2;

/// `BMDFieldDominance`.
pub(crate) const PROGRESSIVE_FRAME: u32 = 0x7072_6F67; // 'prog'
pub(crate) const PROGRESSIVE_SEGMENTED_FRAME: u32 = 0x7073_6620; // 'psf '

pub(crate) const AUDIO_RATE_48K: u32 = 48_000;
pub(crate) const AUDIO_16BIT: u32 = 16;

pub(crate) type This = *mut c_void;
pub(crate) type CfString = *const c_void;
/// A method Phos does not call, kept so the next ones sit in their slot.
pub(crate) type Reserved = usize;

#[repr(C)]
pub(crate) struct Unknown {
    pub(crate) query_interface: unsafe extern "C" fn(This, Iid, *mut This) -> HResult,
    pub(crate) add_ref: unsafe extern "C" fn(This) -> u32,
    pub(crate) release: unsafe extern "C" fn(This) -> u32,
}

/// A vtable that starts with `IUnknown`'s methods.
///
/// # Safety
/// Implementors are `#[repr(C)]` with an [`Unknown`] as their first field.
pub(crate) unsafe trait Vtbl {}

/// `IDeckLinkDisplayModeIterator`.
#[repr(C)]
pub(crate) struct IteratorVtbl {
    pub(crate) base: Unknown,
    pub(crate) next: unsafe extern "C" fn(This, *mut This) -> HResult,
}

/// `IDeckLinkDiscovery`.
#[repr(C)]
pub(crate) struct DiscoveryVtbl {
    pub(crate) base: Unknown,
    pub(crate) install_device_notifications: unsafe extern "C" fn(This, This) -> HResult,
    _uninstall_device_notifications: Reserved,
}

#[cfg(test)]
impl DiscoveryVtbl {
    pub(crate) fn for_test(
        base: Unknown,
        install_device_notifications: unsafe extern "C" fn(This, This) -> HResult,
    ) -> Self {
        Self {
            base,
            install_device_notifications,
            _uninstall_device_notifications: 0,
        }
    }
}

/// `IDeckLink`.
#[repr(C)]
pub(crate) struct DeckLinkVtbl {
    pub(crate) base: Unknown,
    pub(crate) get_model_name: unsafe extern "C" fn(This, *mut CfString) -> HResult,
    pub(crate) get_display_name: unsafe extern "C" fn(This, *mut CfString) -> HResult,
}

/// `IDeckLinkProfileAttributes` (either version) and
/// `IDeckLinkAPIInformation`: the same four getters.
#[repr(C)]
pub(crate) struct AttributesVtbl {
    pub(crate) base: Unknown,
    pub(crate) get_flag: unsafe extern "C" fn(This, u32, *mut bool) -> HResult,
    pub(crate) get_int: unsafe extern "C" fn(This, u32, *mut i64) -> HResult,
    pub(crate) get_float: Reserved,
    pub(crate) get_string: unsafe extern "C" fn(This, u32, *mut CfString) -> HResult,
}

/// `IDeckLinkDisplayMode`.
#[repr(C)]
pub(crate) struct DisplayModeVtbl {
    pub(crate) base: Unknown,
    pub(crate) get_name: unsafe extern "C" fn(This, *mut CfString) -> HResult,
    pub(crate) get_display_mode: unsafe extern "C" fn(This) -> u32,
    pub(crate) get_width: unsafe extern "C" fn(This) -> i64,
    pub(crate) get_height: unsafe extern "C" fn(This) -> i64,
    pub(crate) get_frame_rate: unsafe extern "C" fn(This, *mut i64, *mut i64) -> HResult,
    pub(crate) get_field_dominance: unsafe extern "C" fn(This) -> u32,
}

type SupportsMode =
    unsafe extern "C" fn(This, u32, u32, u32, u32, u32, *mut u32, *mut bool) -> HResult;

/// `IDeckLinkOutput_v14_2_1`.
#[repr(C)]
pub(crate) struct OutputVtbl {
    pub(crate) base: Unknown,
    pub(crate) does_support_video_mode: SupportsMode,
    pub(crate) get_display_mode: unsafe extern "C" fn(This, u32, *mut This) -> HResult,
    pub(crate) get_display_mode_iterator: unsafe extern "C" fn(This, *mut This) -> HResult,
    _set_screen_preview_callback: Reserved,
    pub(crate) enable_video_output: unsafe extern "C" fn(This, u32, u32) -> HResult,
    pub(crate) disable_video_output: unsafe extern "C" fn(This) -> HResult,
    _set_video_output_frame_memory_allocator: Reserved,
    pub(crate) create_video_frame:
        unsafe extern "C" fn(This, i32, i32, i32, u32, u32, *mut This) -> HResult,
    _create_ancillary_data: Reserved,
    _display_video_frame_sync: Reserved,
    pub(crate) schedule_video_frame: unsafe extern "C" fn(This, This, i64, i64, i64) -> HResult,
    pub(crate) set_scheduled_frame_completion_callback: unsafe extern "C" fn(This, This) -> HResult,
    _get_buffered_video_frame_count: Reserved,
    /// Audio output: from `EnableAudioOutput` to `SetAudioCallback`.
    _audio: [Reserved; 9],
    pub(crate) start_scheduled_playback: unsafe extern "C" fn(This, i64, i64, f64) -> HResult,
    pub(crate) stop_scheduled_playback: unsafe extern "C" fn(This, i64, *mut i64, i64) -> HResult,
}

/// `IDeckLinkInput_v14_2_1`.
#[repr(C)]
pub(crate) struct InputVtbl {
    pub(crate) base: Unknown,
    pub(crate) does_support_video_mode: SupportsMode,
    pub(crate) get_display_mode: unsafe extern "C" fn(This, u32, *mut This) -> HResult,
    pub(crate) get_display_mode_iterator: unsafe extern "C" fn(This, *mut This) -> HResult,
    _set_screen_preview_callback: Reserved,
    pub(crate) enable_video_input: unsafe extern "C" fn(This, u32, u32, u32) -> HResult,
    pub(crate) disable_video_input: unsafe extern "C" fn(This) -> HResult,
    _get_available_video_frame_count: Reserved,
    _set_video_input_frame_memory_allocator: Reserved,
    pub(crate) enable_audio_input: unsafe extern "C" fn(This, u32, u32, u32) -> HResult,
    pub(crate) disable_audio_input: unsafe extern "C" fn(This) -> HResult,
    _get_available_audio_sample_frame_count: Reserved,
    pub(crate) start_streams: unsafe extern "C" fn(This) -> HResult,
    pub(crate) stop_streams: unsafe extern "C" fn(This) -> HResult,
    _pause_streams: Reserved,
    pub(crate) flush_streams: unsafe extern "C" fn(This) -> HResult,
    pub(crate) set_callback: unsafe extern "C" fn(This, This) -> HResult,
}

/// `IDeckLinkVideoFrame_v14_2_1`, the start of its mutable and input
/// versions too.
#[repr(C)]
pub(crate) struct VideoFrameVtbl {
    pub(crate) base: Unknown,
    pub(crate) get_width: unsafe extern "C" fn(This) -> i64,
    pub(crate) get_height: unsafe extern "C" fn(This) -> i64,
    pub(crate) get_row_bytes: unsafe extern "C" fn(This) -> i64,
    pub(crate) get_pixel_format: unsafe extern "C" fn(This) -> u32,
    pub(crate) get_flags: unsafe extern "C" fn(This) -> u32,
    pub(crate) get_bytes: unsafe extern "C" fn(This, *mut *mut c_void) -> HResult,
}

/// `IDeckLinkAudioInputPacket`.
#[repr(C)]
pub(crate) struct AudioPacketVtbl {
    pub(crate) base: Unknown,
    pub(crate) get_sample_frame_count: unsafe extern "C" fn(This) -> i64,
    pub(crate) get_bytes: unsafe extern "C" fn(This, *mut *mut c_void) -> HResult,
}

/// The C++ destructor's two slots (complete and deleting). The driver
/// releases a callback instead; these are never called.
type Destructors = [unsafe extern "C" fn(This); 2];

/// `IDeckLinkVideoOutputCallback_v14_2_1`, implemented by Phos.
#[repr(C)]
pub(crate) struct OutputCallbackVtbl {
    pub(crate) base: Unknown,
    pub(crate) scheduled_frame_completed: unsafe extern "C" fn(This, This, u32) -> HResult,
    pub(crate) scheduled_playback_has_stopped: unsafe extern "C" fn(This) -> HResult,
    pub(crate) destructors: Destructors,
}

/// `IDeckLinkInputCallback_v14_2_1`, implemented by Phos.
#[repr(C)]
pub(crate) struct InputCallbackVtbl {
    pub(crate) base: Unknown,
    pub(crate) video_input_format_changed: unsafe extern "C" fn(This, u32, This, u32) -> HResult,
    pub(crate) video_input_frame_arrived: unsafe extern "C" fn(This, This, This) -> HResult,
    pub(crate) destructors: Destructors,
}

/// `IDeckLinkDeviceNotificationCallback`, implemented by Phos.
#[repr(C)]
pub(crate) struct DeviceCallbackVtbl {
    pub(crate) base: Unknown,
    pub(crate) device_arrived: unsafe extern "C" fn(This, This) -> HResult,
    pub(crate) device_removed: unsafe extern "C" fn(This, This) -> HResult,
    pub(crate) destructors: Destructors,
}

// SAFETY: each is `#[repr(C)]` and starts with `base: Unknown`.
unsafe impl Vtbl for IteratorVtbl {}
// SAFETY: as above.
unsafe impl Vtbl for DiscoveryVtbl {}
// SAFETY: as above.
unsafe impl Vtbl for DeckLinkVtbl {}
// SAFETY: as above.
unsafe impl Vtbl for AttributesVtbl {}
// SAFETY: as above.
unsafe impl Vtbl for DisplayModeVtbl {}
// SAFETY: as above.
unsafe impl Vtbl for OutputVtbl {}
// SAFETY: as above.
unsafe impl Vtbl for InputVtbl {}
// SAFETY: as above.
unsafe impl Vtbl for VideoFrameVtbl {}
// SAFETY: as above.
unsafe impl Vtbl for AudioPacketVtbl {}

/// A COM object: its first word points to its vtable.
#[repr(C)]
struct Object<V> {
    vtbl: *const V,
}

/// One reference to a DeckLink object, released when dropped.
pub(crate) struct Com<V: Vtbl> {
    ptr: NonNull<Object<V>>,
}

// SAFETY: the DeckLink API is free-threaded: its objects may be used and
// released from any thread (the SDK's own samples share them across threads).
unsafe impl<V: Vtbl> Send for Com<V> {}
// SAFETY: as above.
unsafe impl<V: Vtbl> Sync for Com<V> {}

impl<V: Vtbl> Com<V> {
    /// Takes over a reference the API handed out; null gives `None`.
    ///
    /// # Safety
    /// `p` is null or an object implementing the interface `V` describes,
    /// with a reference the caller owns.
    pub(crate) unsafe fn from_raw(p: This) -> Option<Self> {
        NonNull::new(p.cast::<Object<V>>()).map(|ptr| Self { ptr })
    }

    /// Adds a reference to an object the API lends for a call.
    ///
    /// # Safety
    /// As [`Self::from_raw`], with a reference valid for this call.
    pub(crate) unsafe fn borrowed(p: This) -> Option<Self> {
        // SAFETY: as the caller promised.
        let com = unsafe { Self::from_raw(p) }?;
        // SAFETY: a live object; the new reference is `com`'s.
        unsafe { (com.unknown().add_ref)(com.raw()) };
        Some(com)
    }

    pub(crate) fn raw(&self) -> This {
        self.ptr.as_ptr().cast()
    }

    pub(crate) fn vtbl(&self) -> &V {
        // SAFETY: a live object's vtable stays valid while it lives, and
        // `V` matches its interface (promised when the reference was taken).
        unsafe { &*(*self.ptr.as_ptr()).vtbl }
    }

    fn unknown(&self) -> &Unknown {
        // SAFETY: `V: Vtbl` starts with `Unknown` (`#[repr(C)]`).
        unsafe { &*std::ptr::from_ref(self.vtbl()).cast::<Unknown>() }
    }

    /// Another interface of the same object.
    ///
    /// # Safety
    /// `W` describes the interface `iid` names.
    pub(crate) unsafe fn query<W: Vtbl>(&self, iid: Iid) -> Option<Com<W>> {
        let mut out: This = std::ptr::null_mut();
        // SAFETY: a live object; `out` receives a new reference on success.
        let hr = unsafe { (self.unknown().query_interface)(self.raw(), iid, &raw mut out) };
        if hr != S_OK {
            return None;
        }
        // SAFETY: the object says it implements `iid`, which `W` describes.
        unsafe { Com::from_raw(out) }
    }
}

impl<V: Vtbl> Clone for Com<V> {
    fn clone(&self) -> Self {
        // SAFETY: a live object; the new reference is the clone's.
        unsafe { (self.unknown().add_ref)(self.raw()) };
        Self { ptr: self.ptr }
    }
}

impl<V: Vtbl> Drop for Com<V> {
    fn drop(&mut self) {
        // SAFETY: this reference is ours and not used again.
        unsafe { (self.unknown().release)(self.raw()) };
    }
}

/// Takes a string the API handed out (the caller releases it).
///
/// # Safety
/// `s` is null or a `CFStringRef` with a reference the caller owns.
pub(crate) unsafe fn take_string(s: CfString) -> Option<String> {
    let s = NonNull::new(s.cast_mut().cast::<CFString>())?;
    // SAFETY: as the caller promised; released when dropped.
    let s: CFRetained<CFString> = unsafe { CFRetained::from_raw(s) };
    Some(s.to_string())
}

/// A COM object Phos implements for the driver to call back: a vtable,
/// a reference count and the state the methods work on.
#[repr(C)]
pub(crate) struct Callback<V: 'static, S> {
    vtbl: &'static V,
    refs: AtomicU32,
    iid: Iid,
    pub(crate) state: S,
}

impl<V: 'static, S> Callback<V, S> {
    /// A new object with one reference, the caller's (see [`release`]).
    pub(crate) fn create(vtbl: &'static V, iid: Iid, state: S) -> This {
        Box::into_raw(Box::new(Self {
            vtbl,
            refs: AtomicU32::new(1),
            iid,
            state,
        }))
        .cast()
    }

    /// The state of an object made by [`Self::create`].
    ///
    /// # Safety
    /// `this` came from `Callback::<V, S>::create` and is still referenced.
    pub(crate) unsafe fn state<'a>(this: This) -> &'a S {
        // SAFETY: as the caller promised.
        unsafe { &(*this.cast::<Self>()).state }
    }

    /// `QueryInterface`: `IUnknown` and the interface it was made for.
    pub(crate) unsafe extern "C" fn query_interface(
        this: This,
        iid: Iid,
        out: *mut This,
    ) -> HResult {
        if out.is_null() {
            return E_NOINTERFACE;
        }
        // SAFETY: the driver calls with the object it was given.
        let me = unsafe { &*this.cast::<Self>() };
        if iid == IID_UNKNOWN || iid == me.iid {
            me.refs.fetch_add(1, Ordering::Relaxed);
            // SAFETY: `out` is the caller's place for the interface.
            unsafe { *out = this };
            S_OK
        } else {
            // SAFETY: as above.
            unsafe { *out = std::ptr::null_mut() };
            E_NOINTERFACE
        }
    }

    pub(crate) unsafe extern "C" fn add_ref(this: This) -> u32 {
        // SAFETY: the driver calls with the object it was given.
        let me = unsafe { &*this.cast::<Self>() };
        me.refs.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub(crate) unsafe extern "C" fn release(this: This) -> u32 {
        // SAFETY: the driver (or Phos) gives back a reference it holds.
        let left = unsafe { &*this.cast::<Self>() }
            .refs
            .fetch_sub(1, Ordering::AcqRel)
            - 1;
        if left == 0 {
            // SAFETY: the last reference is gone; it was made by `create`.
            drop(unsafe { Box::from_raw(this.cast::<Self>()) });
        }
        left
    }
}

/// Gives back the reference [`Callback::create`] returned.
///
/// # Safety
/// `this` came from `Callback::<V, S>::create`, and this reference is not
/// used again.
pub(crate) unsafe fn release<V: 'static, S>(this: This) {
    // SAFETY: as the caller promised.
    unsafe { Callback::<V, S>::release(this) };
}

/// The destructor slots' stand-in: never called, does nothing.
pub(crate) unsafe extern "C" fn no_destructor(_this: This) {}

/// Runs a callback's body without letting a panic unwind into the driver.
pub(crate) fn guarded(body: impl FnOnce() -> HResult) -> HResult {
    std::panic::catch_unwind(AssertUnwindSafe(body)).unwrap_or(S_OK)
}
