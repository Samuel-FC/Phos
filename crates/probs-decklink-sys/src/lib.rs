//! Bindings to the Blackmagic DeckLink API, loaded at runtime from Desktop
//! Video's framework (M7-01).
//!
//! The API is a set of COM-style C++ interfaces. They are bound by hand in
//! Rust ([`raw`]): a vtable per interface, checked against the SDK headers,
//! so the build needs neither the SDK nor a C++ compiler (ADR-024). The
//! framework is opened with `libloading`, so ProBS starts and runs without
//! Desktop Video; DeckLink outputs and inputs are simply unavailable then.
//! Users install Desktop Video; it is never redistributed (see
//! `COPYING.EXCEPTION`).
//!
//! Desktop Video 14 and later work (FB-22): the interfaces bound are the
//! versions 14 has, which newer drivers keep answering to.
//!
//! Design: `docs/ARCHITECTURE.md` §8.

// This crate exists to call the DeckLink driver's C++ interfaces.
#![allow(unsafe_code)]

pub mod convert;
mod input;
mod modes;
mod output;
mod raw;

use std::ffi::c_void;
use std::sync::{Arc, Mutex, PoisonError};

pub use input::{Input, InputMode, OnSound, OnVideo, VideoIn};
pub use modes::{DisplayMode, fourcc, parse_fourcc, pick, pick_holding};
pub use output::{Fill, FrameMut, Output};
use raw::{AttributesVtbl, Com, DeckLinkVtbl, DisplayModeVtbl, HResult, IteratorVtbl, This};

/// Where Desktop Video puts the DeckLink API.
pub const FRAMEWORK: &str = "/Library/Frameworks/DeckLinkAPI.framework/DeckLinkAPI";
/// Where to download Desktop Video.
pub const DRIVER_DOWNLOAD: &str =
    "https://www.blackmagicdesign.com/support/family/capture-and-playback";
/// The oldest Desktop Video ProBS works with.
pub const OLDEST_MAJOR: i64 = 14;
/// Names another `DeckLinkAPI` to load instead of Desktop Video's: a stand-in
/// driver for tests.
pub const FRAMEWORK_ENV: &str = "PROBS_DECKLINK_FRAMEWORK";

fn framework() -> std::path::PathBuf {
    std::env::var_os(FRAMEWORK_ENV)
        .filter(|path| !path.is_empty())
        .map_or_else(|| FRAMEWORK.into(), std::path::PathBuf::from)
}

/// Pixel layouts of a DeckLink frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    /// 8-bit BGRA, 4 bytes a pixel.
    Bgra,
    /// 8-bit ARGB (captured RGB signals the card can't give as BGRA).
    Argb,
    /// 8-bit 4:2:2 `2vuy` (Cb Y0 Cr Y1), 2 bytes a pixel.
    Uyvy,
}

impl PixelFormat {
    fn code(self) -> u32 {
        match self {
            Self::Bgra => raw::FORMAT_8BIT_BGRA,
            Self::Argb => raw::FORMAT_8BIT_ARGB,
            Self::Uyvy => raw::FORMAT_8BIT_YUV,
        }
    }

    fn from_code(code: u32) -> Option<Self> {
        match code {
            raw::FORMAT_8BIT_BGRA => Some(Self::Bgra),
            raw::FORMAT_8BIT_ARGB => Some(Self::Argb),
            raw::FORMAT_8BIT_YUV => Some(Self::Uyvy),
            _ => None,
        }
    }

    /// Bytes in a row of `width` pixels.
    pub fn row_bytes(self, width: u32) -> usize {
        match self {
            Self::Bgra | Self::Argb => width as usize * 4,
            Self::Uyvy => width.next_multiple_of(2) as usize * 2,
        }
    }
}

/// Why the DeckLink API can't be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// Desktop Video is not installed.
    Missing,
    /// Desktop Video is older than 14 (its version, if known).
    TooOld(String),
    Unusable(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => write!(f, "Desktop Video is not installed"),
            Self::TooOld(version) if version.is_empty() => {
                write!(f, "Desktop Video is older than {OLDEST_MAJOR}")
            }
            Self::TooOld(version) => {
                write!(f, "Desktop Video {version} is older than {OLDEST_MAJOR}")
            }
            Self::Unusable(why) => write!(f, "Desktop Video can't be used: {why}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// Why an output or input could not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// No such connector now.
    NotConnected,
    /// Another app (or another ProBS output) uses the connector.
    InUse,
    Failed(String),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConnected => write!(f, "not connected"),
            Self::InUse => write!(f, "in use by another app"),
            Self::Failed(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// A call's failure as text: "EnableVideoOutput failed (0x80000008)".
pub(crate) fn failed(call: &str, hr: HResult) -> OpenError {
    if hr == raw::E_ACCESSDENIED {
        OpenError::InUse
    } else {
        OpenError::Failed(format!("{call} failed (0x{:08X})", hr as u32))
    }
}

/// A DeckLink connector (a sub-device: each connector of an 8K Pro is one,
/// as the card's profile in Desktop Video Setup sets them up).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// Stable on this Mac: the persistent (or topological) ID and the
    /// sub-device index, or the name when the card has neither.
    pub id: String,
    /// "DeckLink 8K Pro (1)".
    pub name: String,
    pub model: String,
    /// The modes it can play out; empty: it can't (in this profile).
    pub output_modes: Vec<DisplayMode>,
    /// The modes it can capture; empty: it can't.
    pub input_modes: Vec<DisplayMode>,
    /// Whether it finds an input's mode by itself.
    pub detects_input_format: bool,
}

type CreateInstance = unsafe extern "C" fn() -> This;

/// The loaded DeckLink API. It stays loaded until ProBS quits.
pub struct DeckLink {
    create_iterator: CreateInstance,
    version: String,
    _library: libloading::Library,
}

/// The API once loaded, or why it can't be: a driver too old or broken is
/// not opened again (updating Desktop Video needs a restart anyway).
static LOADED: Mutex<Option<Result<Arc<DeckLink>, LoadError>>> = Mutex::new(None);

impl DeckLink {
    /// The API, loading it the first time Desktop Video is found. A missing
    /// driver is looked for again on the next call, so installing it while
    /// ProBS runs is enough.
    pub fn load() -> Result<Arc<Self>, LoadError> {
        let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(result) = loaded.as_ref() {
            return result.clone();
        }
        if !Self::installed() {
            return Err(LoadError::Missing);
        }
        let result = Self::open().map(Arc::new);
        *loaded = Some(result.clone());
        result
    }

    /// Whether Desktop Video is installed (without loading it).
    pub fn installed() -> bool {
        framework().is_file()
    }

    fn open() -> Result<Self, LoadError> {
        let unusable = |e: libloading::Error| LoadError::Unusable(e.to_string());
        // SAFETY: loading the framework runs its initialisers, which have no
        // preconditions; it is the one Desktop Video's installer put there.
        let library = unsafe { libloading::Library::new(framework()) }.map_err(unusable)?;
        // SAFETY: these entry points take nothing and return a new
        // reference (DeckLinkAPIDispatch_v14_2_1.cpp in the SDK); the
        // pointers are copied out and only used while `library` is loaded
        // (it never unloads). Drivers before 14 lack the iterator's.
        let create_iterator: CreateInstance =
            *unsafe { library.get(b"CreateDeckLinkIteratorInstance_0004\0") }
                .map_err(|_| LoadError::TooOld(String::new()))?;
        // SAFETY: as above.
        let create_information: CreateInstance =
            *unsafe { library.get(b"CreateDeckLinkAPIInformationInstance_0001\0") }
                .map_err(unusable)?;
        // SAFETY: a new reference to the API information object, or null.
        let information: Option<Com<AttributesVtbl>> =
            unsafe { Com::from_raw(create_information()) };
        let information =
            information.ok_or_else(|| LoadError::Unusable("no API information".into()))?;
        let version = string(&information, raw::API_VERSION).unwrap_or_default();
        // 0xMMmmss00: the major version in the top byte.
        let number = int(&information, raw::API_VERSION).unwrap_or(0);
        if number >> 24 < OLDEST_MAJOR {
            return Err(LoadError::TooOld(version));
        }
        Ok(Self {
            create_iterator,
            version,
            _library: library,
        })
    }

    /// Desktop Video's version: "14.2.1".
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The connectors there now, in the driver's order.
    pub fn devices(&self) -> Vec<Device> {
        let mut devices: Vec<Device> = Vec::new();
        for device in self.iterate() {
            let Some(found) = describe(&device) else {
                continue;
            };
            devices.push(found);
        }
        // Two connectors must never share an id: fall back to the order.
        for i in 0..devices.len() {
            if devices[..i].iter().any(|d| d.id == devices[i].id) {
                devices[i].id = format!("{}#{i}", devices[i].id);
            }
        }
        devices
    }

    /// The connector with this id, if it is there.
    pub(crate) fn find(&self, id: &str) -> Option<Com<DeckLinkVtbl>> {
        let mut index = 0;
        let mut seen: Vec<String> = Vec::new();
        for device in self.iterate() {
            let Some(attributes) = attributes(&device) else {
                continue;
            };
            let mut own = device_id(&device, &attributes);
            if seen.contains(&own) {
                own = format!("{own}#{index}");
            }
            if own == id {
                return Some(device);
            }
            seen.push(own);
            index += 1;
        }
        None
    }

    fn iterate(&self) -> Vec<Com<DeckLinkVtbl>> {
        // SAFETY: the entry point returns a new reference, or null.
        let iterator: Option<Com<IteratorVtbl>> =
            unsafe { Com::from_raw((self.create_iterator)()) };
        let Some(iterator) = iterator else {
            return Vec::new();
        };
        let mut devices = Vec::new();
        loop {
            let mut next: This = std::ptr::null_mut();
            // SAFETY: a live iterator; `next` receives a new reference.
            let hr = unsafe { (iterator.vtbl().next)(iterator.raw(), &raw mut next) };
            // SAFETY: an `IDeckLink` with a reference that is now ours.
            match (hr, unsafe { Com::<DeckLinkVtbl>::from_raw(next) }) {
                (raw::S_OK, Some(device)) => devices.push(device),
                _ => break,
            }
        }
        devices
    }
}

fn attributes(device: &Com<DeckLinkVtbl>) -> Option<Com<AttributesVtbl>> {
    // SAFETY: both IDs name `IDeckLinkProfileAttributes`, whose four getters
    // `AttributesVtbl` describes; Desktop Video 14 knows the first.
    unsafe {
        device
            .query(raw::IID_PROFILE_ATTRIBUTES_V15_3_1)
            .or_else(|| device.query(raw::IID_PROFILE_ATTRIBUTES))
    }
}

fn describe(device: &Com<DeckLinkVtbl>) -> Option<Device> {
    let attributes = attributes(device)?;
    let name = text(device, |vtbl| vtbl.get_display_name).unwrap_or_default();
    let model = text(device, |vtbl| vtbl.get_model_name).unwrap_or_default();
    let io = int(&attributes, raw::ATTR_VIDEO_IO_SUPPORT).unwrap_or(0);
    let output_modes = if io & raw::SUPPORTS_PLAYBACK != 0 {
        output::modes(device)
    } else {
        Vec::new()
    };
    let input_modes = if io & raw::SUPPORTS_CAPTURE != 0 {
        input::modes(device)
    } else {
        Vec::new()
    };
    Some(Device {
        id: device_id(device, &attributes),
        name,
        model,
        output_modes,
        input_modes,
        detects_input_format: flag(&attributes, raw::ATTR_SUPPORTS_INPUT_FORMAT_DETECTION)
            .unwrap_or(false),
    })
}

fn device_id(device: &Com<DeckLinkVtbl>, attributes: &Com<AttributesVtbl>) -> String {
    let index = int(attributes, raw::ATTR_SUB_DEVICE_INDEX).unwrap_or(0);
    if let Some(id) = int(attributes, raw::ATTR_PERSISTENT_ID) {
        format!("{id:08X}-{index}")
    } else if let Some(id) = int(attributes, raw::ATTR_TOPOLOGICAL_ID) {
        format!("T{id:X}-{index}")
    } else {
        text(device, |vtbl| vtbl.get_display_name).unwrap_or_default()
    }
}

fn text(
    device: &Com<DeckLinkVtbl>,
    method: impl Fn(&DeckLinkVtbl) -> unsafe extern "C" fn(This, *mut raw::CfString) -> HResult,
) -> Option<String> {
    let mut s: raw::CfString = std::ptr::null();
    // SAFETY: a live device; `s` receives a string the caller releases.
    let hr = unsafe { method(device.vtbl())(device.raw(), &raw mut s) };
    // SAFETY: on success `s` is a CFString that is ours (null otherwise).
    (hr == raw::S_OK)
        .then(|| unsafe { raw::take_string(s) })
        .flatten()
}

fn int(attributes: &Com<AttributesVtbl>, id: u32) -> Option<i64> {
    let mut value = 0_i64;
    // SAFETY: a live object; `value` is written on success.
    let hr = unsafe { (attributes.vtbl().get_int)(attributes.raw(), id, &raw mut value) };
    (hr == raw::S_OK).then_some(value)
}

fn flag(attributes: &Com<AttributesVtbl>, id: u32) -> Option<bool> {
    let mut value = false;
    // SAFETY: a live object; `value` (a C++ bool) is written on success.
    let hr = unsafe { (attributes.vtbl().get_flag)(attributes.raw(), id, &raw mut value) };
    (hr == raw::S_OK).then_some(value)
}

fn string(attributes: &Com<AttributesVtbl>, id: u32) -> Option<String> {
    let mut s: raw::CfString = std::ptr::null();
    // SAFETY: a live object; `s` receives a string the caller releases.
    let hr = unsafe { (attributes.vtbl().get_string)(attributes.raw(), id, &raw mut s) };
    // SAFETY: on success `s` is a CFString that is ours.
    (hr == raw::S_OK)
        .then(|| unsafe { raw::take_string(s) })
        .flatten()
}

/// Reads the modes a display mode iterator lists.
pub(crate) fn list_modes(iterator: This) -> Vec<DisplayMode> {
    // SAFETY: a new `IDeckLinkDisplayModeIterator` reference (or null).
    let Some(iterator) = (unsafe { Com::<IteratorVtbl>::from_raw(iterator) }) else {
        return Vec::new();
    };
    let mut modes = Vec::new();
    loop {
        let mut next: This = std::ptr::null_mut();
        // SAFETY: a live iterator; `next` receives a new reference.
        let hr = unsafe { (iterator.vtbl().next)(iterator.raw(), &raw mut next) };
        // SAFETY: an `IDeckLinkDisplayMode` with a reference that is ours.
        match (hr, unsafe { Com::<DisplayModeVtbl>::from_raw(next) }) {
            (raw::S_OK, Some(mode)) => modes.push(describe_mode(&mode)),
            _ => break,
        }
    }
    modes
}

pub(crate) fn describe_mode(mode: &Com<DisplayModeVtbl>) -> DisplayMode {
    let vtbl = mode.vtbl();
    let this = mode.raw();
    let mut name: raw::CfString = std::ptr::null();
    let (mut duration, mut scale) = (0_i64, 0_i64);
    // SAFETY: a live display mode; the out-pointers are ours. The name is a
    // CFString the caller releases.
    unsafe {
        let named = (vtbl.get_name)(this, &raw mut name) == raw::S_OK;
        let name = if named { raw::take_string(name) } else { None };
        (vtbl.get_frame_rate)(this, &raw mut duration, &raw mut scale);
        let dominance = (vtbl.get_field_dominance)(this);
        DisplayMode {
            code: (vtbl.get_display_mode)(this),
            name: name.unwrap_or_default(),
            width: u32::try_from((vtbl.get_width)(this)).unwrap_or(0),
            height: u32::try_from((vtbl.get_height)(this)).unwrap_or(0),
            duration,
            scale,
            progressive: dominance == raw::PROGRESSIVE_FRAME
                || dominance == raw::PROGRESSIVE_SEGMENTED_FRAME,
        }
    }
}

/// A raw pointer that may cross threads: DeckLink frame memory and objects,
/// which the API lets any thread use.
#[derive(Clone, Copy)]
pub(crate) struct SendPtr(pub(crate) *mut c_void);

// SAFETY: see above; whoever reads through it keeps the object alive.
unsafe impl Send for SendPtr {}
// SAFETY: as above.
unsafe impl Sync for SendPtr {}
