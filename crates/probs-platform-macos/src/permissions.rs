//! macOS privacy permissions (TCC): read their status and ask for them.
//!
//! macOS ties a granted permission to the app's code signature, so it survives
//! an update only if the new version is signed with the same certificate
//! (ADR-003). Settings → Permissions shows these, which is also how the M0-16
//! exit test checks that an update kept them.
//!
//! Asking shows the system prompt once; after that the user changes the
//! answer in System Settings → Privacy & Security ([`open_settings`]).

use std::process::Command;

/// The permissions ProBS uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Permission {
    /// Camera and capture-card inputs (AVFoundation).
    Camera,
    /// Capturing displays and windows (ScreenCaptureKit).
    ScreenRecording,
    /// A camera's or capture card's sound (M7-08), which macOS treats as a
    /// microphone.
    Microphone,
}

impl Permission {
    pub const ALL: [Self; 3] = [Self::Camera, Self::Microphone, Self::ScreenRecording];

    pub fn label(self) -> &'static str {
        match self {
            Self::Camera => "Camera",
            Self::ScreenRecording => "Screen Recording",
            Self::Microphone => "Microphone",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Never asked: asking shows the system prompt.
    NotDetermined,
    Granted,
    /// Refused, or not granted yet (screen recording cannot tell the two apart).
    Denied,
    /// Blocked by a device-management profile.
    Restricted,
}

/// The current status of `permission`. Cheap enough to call every frame.
pub fn status(permission: Permission) -> Status {
    match permission {
        Permission::Camera => capture_status(Media::Video),
        Permission::Microphone => capture_status(Media::Audio),
        Permission::ScreenRecording => {
            // SAFETY: a CoreGraphics function without arguments; it only reads
            // the TCC database and has no preconditions.
            if unsafe { CGPreflightScreenCaptureAccess() } {
                Status::Granted
            } else {
                Status::Denied
            }
        }
    }
}

/// Asks for `permission`. macOS shows its prompt only if the user has not
/// answered yet; the answer arrives later, so read [`status`] again.
pub fn request(permission: Permission) {
    match permission {
        Permission::Camera => request_capture(Media::Video),
        Permission::Microphone => request_capture(Media::Audio),
        Permission::ScreenRecording => {
            // SAFETY: as above. It shows the system prompt (or adds ProBS to
            // the list in System Settings) and returns at once.
            let _ = unsafe { CGRequestScreenCaptureAccess() };
        }
    }
}

/// Opens the pane for `permission` in System Settings → Privacy & Security.
pub fn open_settings(permission: Permission) {
    let anchor = match permission {
        Permission::Camera => "Privacy_Camera",
        Permission::Microphone => "Privacy_Microphone",
        Permission::ScreenRecording => "Privacy_ScreenCapture",
    };
    let url = format!("x-apple.systempreferences:com.apple.preference.security?{anchor}");
    if let Err(err) = Command::new("/usr/bin/open").arg(url).spawn() {
        tracing::warn!("could not open System Settings: {err}");
    }
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    /// Whether this app may capture the screen (macOS 10.15+).
    fn CGPreflightScreenCaptureAccess() -> bool;
    /// Asks for screen capture access (macOS 10.15+).
    fn CGRequestScreenCaptureAccess() -> bool;
}

/// The two kinds of capture AVFoundation asks permission for.
#[derive(Clone, Copy)]
enum Media {
    Video,
    Audio,
}

impl Media {
    fn kind(self) -> Option<&'static objc2_av_foundation::AVMediaType> {
        // SAFETY: both are constant NSStrings exported by AVFoundation.
        unsafe {
            match self {
                Self::Video => objc2_av_foundation::AVMediaTypeVideo,
                Self::Audio => objc2_av_foundation::AVMediaTypeAudio,
            }
        }
    }
}

fn capture_status(media: Media) -> Status {
    use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice};

    let Some(kind) = media.kind() else {
        return Status::Restricted;
    };
    // SAFETY: the media type is AVMediaTypeVideo or AVMediaTypeAudio, the
    // two types this class method accepts (any other throws).
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(kind) } {
        AVAuthorizationStatus::Authorized => Status::Granted,
        AVAuthorizationStatus::Denied => Status::Denied,
        AVAuthorizationStatus::Restricted => Status::Restricted,
        _ => Status::NotDetermined,
    }
}

fn request_capture(media: Media) {
    use objc2_av_foundation::AVCaptureDevice;

    let Some(kind) = media.kind() else {
        return;
    };
    let handler = block2::RcBlock::new(|granted: objc2::runtime::Bool| {
        tracing::info!("capture access granted: {}", granted.as_bool());
    });
    // SAFETY: a valid media type (as in `capture_status`), and the block is
    // retained by AVFoundation until it has run (on an arbitrary queue; it
    // only logs).
    unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(kind, &handler) };
}
