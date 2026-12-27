//! macOS platform glue behind traits, so a Windows port can add its own crate.
//!
//! Display enumeration and hot-plug with stable display UUIDs, IOSurface and
//! CVPixelBuffer import into wgpu textures, display-link pacing, and file flags
//! such as Dropbox's online-only placeholders (`SF_DATALESS`).
//!
//! Design: `docs/ARCHITECTURE.md` §6, §7 and §13.

// Calls into AppKit, CoreVideo, IOSurface and Metal through objc2 are unsafe.
#![allow(unsafe_code)]

#[cfg(target_os = "macos")]
pub mod appearance;
#[cfg(target_os = "macos")]
pub mod audio;
#[cfg(target_os = "macos")]
pub mod camera;
#[cfg(target_os = "macos")]
pub mod displays;
#[cfg(target_os = "macos")]
pub mod encode;
#[cfg(target_os = "macos")]
pub mod image;
#[cfg(target_os = "macos")]
pub mod keychain;
#[cfg(target_os = "macos")]
pub mod permissions;
#[cfg(target_os = "macos")]
pub mod process;
#[cfg(target_os = "macos")]
pub mod screen;
#[cfg(target_os = "macos")]
pub mod video;
