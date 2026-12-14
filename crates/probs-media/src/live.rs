//! Live inputs (M7-05, M7-06, M7-07): cameras and capture cards, screens and
//! windows, NDI sources. Each runs while an element showing it is placed in
//! a scene and hands every new picture to a sink; the platform crate does
//! the capturing behind [`Cameras`] and [`Screens`].

use std::sync::Arc;

use crate::video::VideoFrame;

/// Where a capture's pictures go (called on the capture's own thread).
pub type FrameSink = Arc<dyn Fn(VideoFrame) + Send + Sync>;

/// Where a capture's sound goes: 48 kHz stereo, interleaved (M7-08).
pub type SoundSink = Arc<dyn Fn(&[f32]) + Send + Sync>;

/// Why an input could not be opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// The device, display, window or source is not there now.
    NotConnected,
    Failed(String),
}

impl From<String> for OpenError {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

/// A running capture; dropping it stops it.
pub trait Capture: Send {
    /// Whether it still delivers (false once its device went away).
    fn alive(&self) -> bool {
        true
    }
}

/// A picture size and frame rate a camera offers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptureMode {
    pub width: u32,
    pub height: u32,
    pub fps: f32,
}

impl CaptureMode {
    /// "1920×1080 · 25 fps"
    pub fn label(&self) -> String {
        format!(
            "{}×{} · {} fps",
            self.width,
            self.height,
            fps_label(self.fps)
        )
    }
}

/// 25, 29.97, 59.94 …
pub fn fps_label(fps: f32) -> String {
    if (fps - fps.round()).abs() < 0.005 {
        format!("{}", fps.round() as u32)
    } else {
        format!("{fps:.2}")
    }
}

/// A camera or capture card connected to this Mac.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraDevice {
    /// Stable on this Mac.
    pub uid: String,
    pub name: String,
    /// Largest first.
    pub modes: Vec<CaptureMode>,
}

/// Cameras and capture cards (AVFoundation on macOS).
pub trait Cameras: Send + Sync {
    fn list(&self) -> Vec<CameraDevice>;
    /// Starts capturing the camera with this `uid` (or, when it is not
    /// connected, the one called `name`), in `mode` or its own.
    fn open(
        &self,
        uid: &str,
        name: &str,
        mode: Option<CaptureMode>,
        sink: FrameSink,
    ) -> Result<Box<dyn Capture>, OpenError>;
}

/// A window that can be captured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowInfo {
    /// The app's bundle ID.
    pub app: String,
    pub app_name: String,
    pub title: String,
}

/// What a screen capture shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenTarget {
    /// A display, by its UUID.
    Display(String),
    /// A window, by its app (bundle ID) and title.
    Window { app: String, title: String },
}

/// Displays and windows (ScreenCaptureKit on macOS).
pub trait Screens: Send + Sync {
    /// The windows on screen now, with a title, other than ProBS's own.
    /// Needs the Screen Recording permission.
    fn windows(&self) -> Result<Vec<WindowInfo>, String>;
    /// With `sound`, the display's sound (or the window's app's) goes
    /// there too; ProBS's own sound is left out.
    fn open(
        &self,
        target: &ScreenTarget,
        cursor: bool,
        sink: FrameSink,
        sound: Option<SoundSink>,
    ) -> Result<Box<dyn Capture>, OpenError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_read_well() {
        let mode = CaptureMode {
            width: 1920,
            height: 1080,
            fps: 25.0,
        };
        assert_eq!(mode.label(), "1920×1080 · 25 fps");
        assert_eq!(fps_label(29.97), "29.97");
        assert_eq!(fps_label(30.0), "30");
    }
}
