//! Bindings to the NDI SDK, loaded at runtime from the installed NDI runtime.
//!
//! The library is opened with `libloading`, so ProBS starts and runs without NDI
//! installed; NDI outputs and inputs are simply unavailable then, and the UI
//! links to the runtime's installer ([`RUNTIME_DOWNLOAD`]). The NDI
//! attribution required by the SDK licence appears in the About box.
//!
//! The runtime is found where its installer puts it: the folder named by
//! `NDI_RUNTIME_DIR_V6`, then `/usr/local/lib` (ADR-021). ProBS never borrows
//! the copy inside another app.
//!
//! The C declarations are written by hand from the SDK's MIT-licensed headers
//! (`Processing.NDI.*.h`, NDI SDK 6); only the calls ProBS makes are bound,
//! each looked up by name, so no function table layout has to match.
//!
//! Design: `docs/ARCHITECTURE.md` §7 and §8.

// This crate exists to call C code.
#![allow(unsafe_code)]

use std::ffi::{CStr, CString, c_char, c_float, c_int, c_void};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

/// Where to download the NDI runtime for macOS (NDI's own short link).
pub const RUNTIME_DOWNLOAD: &str = "https://ndi.link/NDIRedistV6Apple";
/// The attribution the NDI SDK licence asks for.
pub const ATTRIBUTION: &str = "NDI® is a registered trademark of Vizrt NDI AB. https://ndi.video";

const RUNTIME_ENV: &str = "NDI_RUNTIME_DIR_V6";
const STANDARD_DIR: &str = "/usr/local/lib";
const LIBRARY: &str = "libndi.dylib";

const fn fourcc(code: &[u8; 4]) -> i32 {
    i32::from_le_bytes(*code)
}

/// Pixel layouts of a video frame.
pub const FOURCC_BGRA: i32 = fourcc(b"BGRA");
pub const FOURCC_BGRX: i32 = fourcc(b"BGRX");
pub const FOURCC_RGBA: i32 = fourcc(b"RGBA");
pub const FOURCC_RGBX: i32 = fourcc(b"RGBX");

const FRAME_TYPE_VIDEO: c_int = 1;
const FRAME_TYPE_AUDIO: c_int = 2;
const FRAME_TYPE_ERROR: c_int = 4;
const FRAME_FORMAT_PROGRESSIVE: c_int = 1;
const RECV_COLOR_BGRX_BGRA: c_int = 0;
const RECV_BANDWIDTH_HIGHEST: c_int = 100;
const TIMECODE_SYNTHESIZE: i64 = i64::MAX;

/// `NDIlib_source_t`.
#[repr(C)]
#[derive(Clone, Copy)]
struct RawSource {
    name: *const c_char,
    url_address: *const c_char,
}

/// `NDIlib_video_frame_v2_t`.
#[repr(C)]
#[derive(Clone, Copy)]
struct RawVideoFrame {
    xres: c_int,
    yres: c_int,
    fourcc: c_int,
    frame_rate_n: c_int,
    frame_rate_d: c_int,
    picture_aspect_ratio: c_float,
    frame_format_type: c_int,
    timecode: i64,
    data: *mut u8,
    line_stride_in_bytes: c_int,
    metadata: *const c_char,
    timestamp: i64,
}

impl RawVideoFrame {
    const EMPTY: Self = Self {
        xres: 0,
        yres: 0,
        fourcc: 0,
        frame_rate_n: 0,
        frame_rate_d: 0,
        picture_aspect_ratio: 0.0,
        frame_format_type: FRAME_FORMAT_PROGRESSIVE,
        timecode: 0,
        data: std::ptr::null_mut(),
        line_stride_in_bytes: 0,
        metadata: std::ptr::null(),
        timestamp: 0,
    };
}

/// `NDIlib_audio_frame_v2_t`: planar 32-bit float.
#[repr(C)]
#[derive(Clone, Copy)]
struct RawAudioFrame {
    sample_rate: c_int,
    no_channels: c_int,
    no_samples: c_int,
    timecode: i64,
    data: *mut c_float,
    channel_stride_in_bytes: c_int,
    metadata: *const c_char,
    timestamp: i64,
}

impl RawAudioFrame {
    const EMPTY: Self = Self {
        sample_rate: 0,
        no_channels: 0,
        no_samples: 0,
        timecode: 0,
        data: std::ptr::null_mut(),
        channel_stride_in_bytes: 0,
        metadata: std::ptr::null(),
        timestamp: 0,
    };
}

/// `NDIlib_find_create_t`.
#[repr(C)]
struct FindCreate {
    show_local_sources: bool,
    groups: *const c_char,
    extra_ips: *const c_char,
}

/// `NDIlib_send_create_t`.
#[repr(C)]
struct SendCreate {
    name: *const c_char,
    groups: *const c_char,
    clock_video: bool,
    clock_audio: bool,
}

/// `NDIlib_recv_create_v3_t`.
#[repr(C)]
struct RecvCreate {
    source: RawSource,
    color_format: c_int,
    bandwidth: c_int,
    allow_video_fields: bool,
    name: *const c_char,
}

type Instance = *mut c_void;

/// The calls ProBS makes, looked up by name.
struct Api {
    initialize: unsafe extern "C" fn() -> bool,
    version: unsafe extern "C" fn() -> *const c_char,
    find_create: unsafe extern "C" fn(*const FindCreate) -> Instance,
    find_destroy: unsafe extern "C" fn(Instance),
    find_sources: unsafe extern "C" fn(Instance, *mut u32) -> *const RawSource,
    send_create: unsafe extern "C" fn(*const SendCreate) -> Instance,
    send_destroy: unsafe extern "C" fn(Instance),
    send_video: unsafe extern "C" fn(Instance, *const RawVideoFrame),
    send_audio: unsafe extern "C" fn(Instance, *const RawAudioFrame),
    send_connections: unsafe extern "C" fn(Instance, u32) -> c_int,
    recv_create: unsafe extern "C" fn(*const RecvCreate) -> Instance,
    recv_destroy: unsafe extern "C" fn(Instance),
    recv_capture: unsafe extern "C" fn(
        Instance,
        *mut RawVideoFrame,
        *mut RawAudioFrame,
        *mut c_void,
        u32,
    ) -> c_int,
    recv_free_video: unsafe extern "C" fn(Instance, *const RawVideoFrame),
    recv_free_audio: unsafe extern "C" fn(Instance, *const RawAudioFrame),
    recv_connections: unsafe extern "C" fn(Instance) -> c_int,
}

/// Why NDI cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// The runtime is not installed (these files were tried).
    Missing(Vec<PathBuf>),
    /// It is there but could not be used.
    Unusable(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(_) => write!(f, "the NDI Runtime is not installed"),
            Self::Unusable(why) => write!(f, "the NDI Runtime cannot be used: {why}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// The loaded NDI runtime. It stays loaded until ProBS quits.
pub struct Ndi {
    api: Api,
    version: String,
    _library: libloading::Library,
}

static LOADED: Mutex<Option<Arc<Ndi>>> = Mutex::new(None);

impl Ndi {
    /// The runtime, loading it the first time it is found. A missing runtime
    /// is looked for again on the next call, so installing it while ProBS
    /// runs is enough.
    pub fn load() -> Result<Arc<Self>, LoadError> {
        let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(ndi) = loaded.as_ref() {
            return Ok(Arc::clone(ndi));
        }
        let candidates = candidates();
        let Some(path) = candidates.iter().find(|p| p.is_file()) else {
            return Err(LoadError::Missing(candidates));
        };
        let ndi = Arc::new(Self::open(path)?);
        *loaded = Some(Arc::clone(&ndi));
        Ok(ndi)
    }

    /// Whether the runtime is installed (without loading it).
    pub fn installed() -> bool {
        LOADED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
            || candidates().iter().any(|p| p.is_file())
    }

    fn open(path: &std::path::Path) -> Result<Self, LoadError> {
        let unusable = |e: libloading::Error| LoadError::Unusable(e.to_string());
        // SAFETY: loading the NDI runtime runs its initialisers, which have
        // no preconditions; the file is the one NDI's installer put there.
        let library = unsafe { libloading::Library::new(path) }.map_err(unusable)?;
        macro_rules! symbol {
            ($name:literal) => {
                // SAFETY: the symbol has this C signature in the NDI 6 SDK
                // headers (Processing.NDI.*.h); the pointer is copied out and
                // only used while `library` is loaded (it never unloads).
                *unsafe { library.get(concat!($name, "\0").as_bytes()) }.map_err(unusable)?
            };
        }
        let api = Api {
            initialize: symbol!("NDIlib_initialize"),
            version: symbol!("NDIlib_version"),
            find_create: symbol!("NDIlib_find_create_v2"),
            find_destroy: symbol!("NDIlib_find_destroy"),
            find_sources: symbol!("NDIlib_find_get_current_sources"),
            send_create: symbol!("NDIlib_send_create"),
            send_destroy: symbol!("NDIlib_send_destroy"),
            send_video: symbol!("NDIlib_send_send_video_v2"),
            send_audio: symbol!("NDIlib_send_send_audio_v2"),
            send_connections: symbol!("NDIlib_send_get_no_connections"),
            recv_create: symbol!("NDIlib_recv_create_v3"),
            recv_destroy: symbol!("NDIlib_recv_destroy"),
            recv_capture: symbol!("NDIlib_recv_capture_v2"),
            recv_free_video: symbol!("NDIlib_recv_free_video_v2"),
            recv_free_audio: symbol!("NDIlib_recv_free_audio_v2"),
            recv_connections: symbol!("NDIlib_recv_get_no_connections"),
        };
        // SAFETY: no arguments; false means the CPU is not supported.
        if !unsafe { (api.initialize)() } {
            return Err(LoadError::Unusable(
                "this Mac's CPU is not supported".into(),
            ));
        }
        // SAFETY: a static NUL-terminated string owned by the library.
        let version = unsafe { text((api.version)()) }.unwrap_or_default();
        Ok(Self {
            api,
            version,
            _library: library,
        })
    }

    /// The runtime's version, e.g. "NDI SDK APPLE 6.1.1 …".
    pub fn version(&self) -> &str {
        &self.version
    }
}

/// The runtime files to try, in order.
fn candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(dir) = std::env::var_os(RUNTIME_ENV).filter(|d| !d.is_empty()) {
        paths.push(PathBuf::from(dir).join(LIBRARY));
    }
    paths.push(PathBuf::from(STANDARD_DIR).join(LIBRARY));
    paths
}

/// Copies a C string, if any.
///
/// # Safety
/// `p` is null or points to a NUL-terminated string valid for this call.
unsafe fn text(p: *const c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    // SAFETY: as the caller promised.
    Some(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
}

/// A C string for NDI, without inner NULs.
fn c_string(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

/// Looks for NDI sources on the network (mDNS and discovery servers).
pub struct Finder {
    ndi: Arc<Ndi>,
    raw: Instance,
}

// SAFETY: an NDI finder instance may be used from any thread (one at a time,
// which `&mut`-free use behind the owner guarantees for these calls).
unsafe impl Send for Finder {}

impl Finder {
    /// Starts looking; sources show up over the next seconds.
    pub fn new(ndi: Arc<Ndi>) -> Option<Self> {
        let settings = FindCreate {
            show_local_sources: true,
            groups: std::ptr::null(),
            extra_ips: std::ptr::null(),
        };
        // SAFETY: valid settings that outlive the call.
        let raw = unsafe { (ndi.api.find_create)(&settings) };
        (!raw.is_null()).then_some(Self { ndi, raw })
    }

    /// The full names of the sources seen so far ("STUDIO (Camera 1)").
    pub fn sources(&self) -> Vec<String> {
        let mut count = 0u32;
        // SAFETY: a live finder; the array stays valid until the next call
        // on this finder, and is copied out before that.
        let list = unsafe { (self.ndi.api.find_sources)(self.raw, &mut count) };
        if list.is_null() {
            return Vec::new();
        }
        // SAFETY: NDI returned `count` sources at `list`.
        let sources = unsafe { std::slice::from_raw_parts(list, count as usize) };
        let mut names: Vec<String> = sources
            .iter()
            // SAFETY: each name is a NUL-terminated string owned by the finder.
            .filter_map(|s| unsafe { text(s.name) })
            .collect();
        names.sort();
        names
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        // SAFETY: created by find_create and destroyed once.
        unsafe { (self.ndi.api.find_destroy)(self.raw) };
    }
}

/// One picture to send: rows of 4-byte pixels.
pub struct VideoOut<'a> {
    pub width: u32,
    pub height: u32,
    /// [`FOURCC_RGBA`], [`FOURCC_BGRA`], …
    pub fourcc: i32,
    /// Bytes from one row to the next.
    pub stride: u32,
    /// Frames per second as a fraction (50/1, 30000/1001).
    pub rate: (i32, i32),
    pub data: &'a [u8],
}

/// An NDI source sent from ProBS ("ProBS – Main").
pub struct Sender {
    ndi: Arc<Ndi>,
    raw: Instance,
}

// SAFETY: an NDI send instance may be used from any thread.
unsafe impl Send for Sender {}

impl Sender {
    /// Announces a source with this name. Sending a frame waits until it
    /// is due (the frame rate paces the caller), so send from a thread of
    /// its own.
    pub fn new(ndi: Arc<Ndi>, name: &str) -> Option<Self> {
        let name = c_string(name);
        let settings = SendCreate {
            name: name.as_ptr(),
            groups: std::ptr::null(),
            clock_video: true,
            clock_audio: false,
        };
        // SAFETY: valid settings; NDI copies the name.
        let raw = unsafe { (ndi.api.send_create)(&settings) };
        (!raw.is_null()).then_some(Self { ndi, raw })
    }

    /// Sends one picture (it is copied or compressed before this returns).
    /// A frame whose data is too short for its size is skipped.
    pub fn send_video(&self, frame: &VideoOut<'_>) {
        let needed = frame.stride as usize * frame.height as usize;
        if frame.data.len() < needed || frame.width == 0 || frame.height == 0 {
            return;
        }
        let raw = RawVideoFrame {
            xres: c_int::try_from(frame.width).unwrap_or(0),
            yres: c_int::try_from(frame.height).unwrap_or(0),
            fourcc: frame.fourcc,
            frame_rate_n: frame.rate.0,
            frame_rate_d: frame.rate.1.max(1),
            picture_aspect_ratio: 0.0,
            frame_format_type: FRAME_FORMAT_PROGRESSIVE,
            timecode: TIMECODE_SYNTHESIZE,
            data: frame.data.as_ptr().cast_mut(),
            line_stride_in_bytes: c_int::try_from(frame.stride).unwrap_or(0),
            metadata: std::ptr::null(),
            timestamp: 0,
        };
        // SAFETY: a live sender and a frame whose data covers `stride *
        // height` bytes; the synchronous call is done with them on return
        // (NDI only reads the data).
        unsafe { (self.ndi.api.send_video)(self.raw, &raw) };
    }

    /// Sends sound: `planar` holds `channels` runs of `samples` floats
    /// each (left first). It does not wait (the pictures pace the sender).
    pub fn send_audio(&self, planar: &[f32], channels: usize, samples: usize, rate: u32) {
        if channels == 0 || samples == 0 || planar.len() < channels * samples {
            return;
        }
        let raw = RawAudioFrame {
            sample_rate: c_int::try_from(rate).unwrap_or(48_000),
            no_channels: c_int::try_from(channels).unwrap_or(0),
            no_samples: c_int::try_from(samples).unwrap_or(0),
            timecode: TIMECODE_SYNTHESIZE,
            data: planar.as_ptr().cast_mut(),
            channel_stride_in_bytes: c_int::try_from(samples * 4).unwrap_or(0),
            metadata: std::ptr::null(),
            timestamp: 0,
        };
        // SAFETY: a live sender and `channels * samples` floats at `data`;
        // NDI only reads them during the call.
        unsafe { (self.ndi.api.send_audio)(self.raw, &raw) };
    }

    /// How many receivers are watching now.
    pub fn connections(&self) -> usize {
        // SAFETY: a live sender; a zero timeout does not wait.
        let n = unsafe { (self.ndi.api.send_connections)(self.raw, 0) };
        usize::try_from(n).unwrap_or(0)
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        // SAFETY: created by send_create and destroyed once.
        unsafe { (self.ndi.api.send_destroy)(self.raw) };
    }
}

/// What a receiver got.
pub enum Received<'a> {
    Video(ReceivedVideo<'a>),
    /// Sound (only when asked for).
    Audio(ReceivedAudio<'a>),
    /// Nothing new in time (or only metadata, which is skipped).
    Nothing,
    /// The connection was lost.
    Error,
}

/// Receives one NDI source, as BGRA pictures.
pub struct Receiver {
    ndi: Arc<Ndi>,
    raw: Instance,
}

// SAFETY: an NDI receive instance may be used from any thread.
unsafe impl Send for Receiver {}

impl Receiver {
    /// Connects to the source with this full name. `name` is how ProBS
    /// shows up as a receiver in NDI tools.
    pub fn new(ndi: Arc<Ndi>, source: &str, name: &str) -> Option<Self> {
        let source = c_string(source);
        let name = c_string(name);
        let settings = RecvCreate {
            source: RawSource {
                name: source.as_ptr(),
                url_address: std::ptr::null(),
            },
            color_format: RECV_COLOR_BGRX_BGRA,
            bandwidth: RECV_BANDWIDTH_HIGHEST,
            allow_video_fields: false,
            name: name.as_ptr(),
        };
        // SAFETY: valid settings; NDI copies the strings.
        let raw = unsafe { (ndi.api.recv_create)(&settings) };
        (!raw.is_null()).then_some(Self { ndi, raw })
    }

    /// Waits up to `timeout_ms` for the next picture, or with `audio` the
    /// next picture or sound.
    pub fn capture(&self, timeout_ms: u32, audio: bool) -> Received<'_> {
        let mut frame = RawVideoFrame::EMPTY;
        let mut sound = RawAudioFrame::EMPTY;
        let sound_ptr: *mut RawAudioFrame = if audio {
            &mut sound
        } else {
            std::ptr::null_mut()
        };
        // SAFETY: a live receiver, a frame to fill and, when asked, a sound
        // frame; metadata is not asked for (null), and NDI drops what is
        // not asked for.
        let kind = unsafe {
            (self.ndi.api.recv_capture)(
                self.raw,
                &mut frame,
                sound_ptr,
                std::ptr::null_mut(),
                timeout_ms,
            )
        };
        match kind {
            FRAME_TYPE_AUDIO if audio && !sound.data.is_null() => Received::Audio(ReceivedAudio {
                receiver: self,
                frame: sound,
            }),
            FRAME_TYPE_AUDIO if audio => {
                // SAFETY: a frame NDI filled in, given back once.
                unsafe { (self.ndi.api.recv_free_audio)(self.raw, &sound) };
                Received::Nothing
            }
            FRAME_TYPE_VIDEO if !frame.data.is_null() => Received::Video(ReceivedVideo {
                receiver: self,
                frame,
            }),
            FRAME_TYPE_VIDEO => {
                // SAFETY: a frame NDI filled in, given back once.
                unsafe { (self.ndi.api.recv_free_video)(self.raw, &frame) };
                Received::Nothing
            }
            FRAME_TYPE_ERROR => Received::Error,
            _ => Received::Nothing,
        }
    }

    /// Whether the source is connected.
    pub fn connected(&self) -> bool {
        // SAFETY: a live receiver.
        unsafe { (self.ndi.api.recv_connections)(self.raw) > 0 }
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        // SAFETY: created by recv_create and destroyed once (its frames
        // borrow it, so they are gone already).
        unsafe { (self.ndi.api.recv_destroy)(self.raw) };
    }
}

/// A received picture; given back to NDI when dropped.
pub struct ReceivedVideo<'a> {
    receiver: &'a Receiver,
    frame: RawVideoFrame,
}

impl ReceivedVideo<'_> {
    pub fn width(&self) -> u32 {
        u32::try_from(self.frame.xres).unwrap_or(0)
    }

    pub fn height(&self) -> u32 {
        u32::try_from(self.frame.yres).unwrap_or(0)
    }

    pub fn fourcc(&self) -> i32 {
        self.frame.fourcc
    }

    /// Frames per second.
    pub fn fps(&self) -> f32 {
        if self.frame.frame_rate_d <= 0 {
            return 0.0;
        }
        self.frame.frame_rate_n as f32 / self.frame.frame_rate_d as f32
    }

    /// Bytes from one row to the next.
    pub fn stride(&self) -> usize {
        usize::try_from(self.frame.line_stride_in_bytes).unwrap_or(0)
    }

    /// The rows, `stride() * height()` bytes.
    pub fn data(&self) -> &[u8] {
        let len = self.stride() * self.height() as usize;
        // SAFETY: NDI filled a frame of `stride * height` bytes at `data`,
        // valid until it is freed in Drop.
        unsafe { std::slice::from_raw_parts(self.frame.data, len) }
    }

    /// Copies the picture as tightly packed BGRA rows; pictures without an
    /// alpha channel come out opaque.
    pub fn to_bgra(&self) -> Option<Vec<u8>> {
        let opaque = match self.fourcc() {
            FOURCC_BGRA => false,
            FOURCC_BGRX => true,
            _ => return None,
        };
        let row = self.width() as usize * 4;
        let stride = self.stride();
        if row == 0 || stride < row {
            return None;
        }
        let mut out = Vec::with_capacity(row * self.height() as usize);
        for line in self.data().chunks(stride) {
            out.extend_from_slice(line.get(..row)?);
        }
        if opaque {
            for pixel in out.as_chunks_mut::<4>().0 {
                pixel[3] = 255;
            }
        }
        Some(out)
    }
}

/// Received sound, planar floats; given back to NDI when dropped.
pub struct ReceivedAudio<'a> {
    receiver: &'a Receiver,
    frame: RawAudioFrame,
}

impl ReceivedAudio<'_> {
    pub fn rate(&self) -> u32 {
        u32::try_from(self.frame.sample_rate).unwrap_or(0)
    }

    pub fn channels(&self) -> usize {
        usize::try_from(self.frame.no_channels).unwrap_or(0)
    }

    pub fn samples(&self) -> usize {
        usize::try_from(self.frame.no_samples).unwrap_or(0)
    }

    /// One channel's samples (`None` past the last channel).
    pub fn channel(&self, channel: usize) -> Option<&[f32]> {
        let stride = usize::try_from(self.frame.channel_stride_in_bytes).unwrap_or(0) / 4;
        if channel >= self.channels() || stride < self.samples() {
            return None;
        }
        // SAFETY: NDI filled `channels` runs of `stride` floats at `data`,
        // valid until the frame is freed in Drop; `channel` is in range.
        Some(unsafe {
            std::slice::from_raw_parts(self.frame.data.add(channel * stride), self.samples())
        })
    }
}

impl Drop for ReceivedAudio<'_> {
    fn drop(&mut self) {
        // SAFETY: a frame this receiver captured, given back once.
        unsafe { (self.receiver.ndi.api.recv_free_audio)(self.receiver.raw, &self.frame) };
    }
}

impl Drop for ReceivedVideo<'_> {
    fn drop(&mut self) {
        // SAFETY: a frame this receiver captured, given back once.
        unsafe { (self.receiver.ndi.api.recv_free_video)(self.receiver.raw, &self.frame) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_the_sdk_headers() {
        // 64-bit sizes of the C structs in Processing.NDI.*.h.
        assert_eq!(std::mem::size_of::<RawSource>(), 16);
        assert_eq!(std::mem::size_of::<RawVideoFrame>(), 72);
        assert_eq!(std::mem::offset_of!(RawVideoFrame, timecode), 32);
        assert_eq!(
            std::mem::offset_of!(RawVideoFrame, line_stride_in_bytes),
            48
        );
        assert_eq!(std::mem::size_of::<FindCreate>(), 24);
        assert_eq!(std::mem::size_of::<SendCreate>(), 24);
        assert_eq!(std::mem::size_of::<RecvCreate>(), 40);
        assert_eq!(std::mem::size_of::<RawAudioFrame>(), 56);
        assert_eq!(std::mem::offset_of!(RawAudioFrame, timecode), 16);
        assert_eq!(
            std::mem::offset_of!(RawAudioFrame, channel_stride_in_bytes),
            32
        );
        assert_eq!(std::mem::offset_of!(RawAudioFrame, timestamp), 48);
        assert_eq!(FOURCC_BGRA, 0x4152_4742);
    }

    #[test]
    fn a_missing_runtime_is_reported() {
        if Ndi::installed() {
            let ndi = Ndi::load();
            assert!(ndi.is_ok(), "{:?}", ndi.err());
            return;
        }
        assert!(matches!(Ndi::load(), Err(LoadError::Missing(paths)) if !paths.is_empty()));
    }

    /// Sends a picture and receives it back over the local network. Needs
    /// the NDI runtime and the Local Network permission:
    /// `cargo test -p probs-ndi-sys -- --ignored`.
    #[test]
    #[ignore = "needs the NDI runtime and the network"]
    fn a_picture_goes_round_trip() {
        let Ok(ndi) = Ndi::load() else {
            return;
        };
        let name = format!("ProBS test {}", std::process::id());
        let sender = Sender::new(Arc::clone(&ndi), &name);
        assert!(sender.is_some());
        let finder = Finder::new(Arc::clone(&ndi));
        assert!(finder.is_some());
        let (Some(sender), Some(finder)) = (sender, finder) else {
            return;
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let full = loop {
            if let Some(found) = finder.sources().into_iter().find(|s| s.contains(&name)) {
                break found;
            }
            assert!(std::time::Instant::now() < deadline, "not announced");
            std::thread::sleep(std::time::Duration::from_millis(100));
        };
        let receiver = Receiver::new(Arc::clone(&ndi), &full, "ProBS test receiver");
        assert!(receiver.is_some());
        let Some(receiver) = receiver else {
            return;
        };
        let (w, h) = (64u32, 36u32);
        let rgba: Vec<u8> = [200u8, 40, 20, 255].repeat((w * h) as usize);
        // Sound too: left 0.25, right -0.5, 1920 samples per frame.
        let planar: Vec<f32> = [vec![0.25f32; 1920], vec![-0.5f32; 1920]].concat();
        let send = std::thread::spawn(move || {
            for _ in 0..50 {
                sender.send_video(&VideoOut {
                    width: w,
                    height: h,
                    fourcc: FOURCC_RGBA,
                    stride: w * 4,
                    rate: (25, 1),
                    data: &rgba,
                });
                sender.send_audio(&planar, 2, 1920, 48_000);
            }
        });
        let mut got = None;
        let mut heard = None;
        for _ in 0..80 {
            match receiver.capture(100, true) {
                Received::Video(frame) if got.is_none() => {
                    got = frame
                        .to_bgra()
                        .map(|bgra| (frame.width(), frame.height(), bgra));
                }
                Received::Audio(sound) if heard.is_none() => {
                    heard = Some((
                        sound.rate(),
                        sound.channels(),
                        sound.channel(0).map(|c| c[10]),
                        sound.channel(1).map(|c| c[10]),
                    ));
                }
                _ => {}
            }
            if got.is_some() && heard.is_some() {
                break;
            }
        }
        let _ = send.join();
        let (gw, gh, bgra) = got.unwrap_or_default();
        assert_eq!((gw, gh), (w, h));
        // RGBA (200, 40, 20) arrives as BGRA (20, 40, 200), give or take the
        // compression.
        let px = &bgra[((h / 2 * w + w / 2) * 4) as usize..][..4];
        assert!(
            px[0].abs_diff(20) < 12 && px[2].abs_diff(200) < 12,
            "{px:?}"
        );
        let (rate, channels, left, right) = heard.unwrap_or_default();
        assert_eq!((rate, channels), (48_000, 2));
        assert!(left.is_some_and(|l| (l - 0.25).abs() < 1e-3), "{left:?}");
        assert!(right.is_some_and(|r| (r + 0.5).abs() < 1e-3), "{right:?}");
    }
}
