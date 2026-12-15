//! Displays (M2-07): stable identities, and windows that act as outputs.

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSScreen, NSStatusWindowLevel, NSView, NSWindowAnimationBehavior, NSWindowCollectionBehavior,
};
use objc2_core_foundation::{CFRetained, CFUUID};
use objc2_foundation::{NSNumber, NSString};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[link(name = "ColorSync", kind = "framework")]
unsafe extern "C-unwind" {
    fn CGDisplayCreateUUIDFromDisplayID(display: u32) -> Option<NonNull<CFUUID>>;
}

/// The stable UUID of a display, from its `CGDirectDisplayID` (winit's
/// `MonitorHandleExtMacOS::native_id`). The id changes when a display is
/// replugged or the Mac restarts; the UUID does not.
pub fn display_uuid(display_id: u32) -> Option<String> {
    // SAFETY: any id is accepted (unknown ones give NULL); the result is
    // owned by us (the Create rule).
    let uuid = unsafe { CGDisplayCreateUUIDFromDisplayID(display_id) }?;
    // SAFETY: a +1 reference from a Create function.
    let uuid = unsafe { CFRetained::from_raw(uuid) };
    CFUUID::new_string(None, Some(&uuid)).map(|s| s.to_string())
}

/// The name macOS shows for a display ("Built-in Retina Display", "LG
/// HDR 4K"). Main thread only; `None` elsewhere or for an unknown display.
pub fn display_name(display_id: u32) -> Option<String> {
    let mtm = MainThreadMarker::new()?;
    let key = NSString::from_str("NSScreenNumber");
    NSScreen::screens(mtm).iter().find_map(|screen| {
        let number = screen
            .deviceDescription()
            .objectForKey(&key)?
            .downcast::<NSNumber>()
            .ok()?;
        (number.unsignedIntValue() == display_id).then(|| screen.localizedName().to_string())
    })
}

/// Makes a borderless window an output: above the menu bar, on every Space
/// of its display, out of Mission Control, the window cycle and the Window
/// menu, and without open/close animations. Does nothing off the main
/// thread or for a window that is not an AppKit one.
pub fn configure_output_window(window: &impl HasWindowHandle) {
    if MainThreadMarker::new().is_none() {
        return;
    }
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    // SAFETY: an AppKit handle's view is the window's live content view, and
    // we are on the main thread.
    unsafe { configure_view_window(appkit.ns_view) };
}

/// Where the mouse is over a window's content, in points from its top-left
/// corner. AppKit sends a window no mouse moves while a drag from another
/// app (files from Finder, FB-27) is over it, so the UI asks here. None off
/// the main thread or for a window that is not an AppKit one.
pub fn mouse_in_window(window: &impl HasWindowHandle) -> Option<(f64, f64)> {
    MainThreadMarker::new()?;
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    // SAFETY: an AppKit handle's view is the window's live content view, and
    // we are on the main thread.
    let view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
    let in_window = view.window()?.mouseLocationOutsideOfEventStream();
    let local = view.convertPoint_fromView(in_window, None);
    let y = if view.isFlipped() {
        local.y
    } else {
        view.bounds().size.height - local.y
    };
    Some((local.x, y))
}

/// # Safety
///
/// `ns_view` must be a live NSView, on the main thread.
unsafe fn configure_view_window(ns_view: NonNull<c_void>) {
    // SAFETY: the caller passes a live NSView.
    let view: &NSView = unsafe { ns_view.cast::<NSView>().as_ref() };
    let Some(window) = view.window() else {
        return;
    };
    window.setLevel(NSStatusWindowLevel);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );
    window.setAnimationBehavior(NSWindowAnimationBehavior::None);
    window.setHidesOnDeactivate(false);
    window.setExcludedFromWindowsMenu(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_main_display_has_a_uuid() {
        let main = objc2_core_graphics::CGMainDisplayID();
        match display_uuid(main) {
            Some(uuid) => {
                assert_eq!(uuid.len(), 36, "{uuid}");
                assert_eq!(display_uuid(main), Some(uuid), "stable");
            }
            None => eprintln!("skipped: no display"),
        }
        assert_eq!(display_uuid(0xFFFF_FFF0), None);
    }
}
