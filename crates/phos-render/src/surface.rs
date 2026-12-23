//! Configuring window surfaces without taking the app down (FB-64).

use std::time::Duration;

/// How often a configure is tried, a millisecond apart. The race it is for
/// clears on the next try or the one after.
const TRIES: u32 = 20;

/// Configures `surface`, and says whether it worked.
///
/// wgpu waits for the GPU to be idle first, and gives up when another thread
/// submits work during that wait: the render thread and the control window
/// share one queue, so resizing a window can hit it at any time. Outside an
/// error scope that error is a panic, which ended the app in the middle of a
/// service. Here it is tried again; if it keeps failing the surface keeps its
/// old configuration, and the caller must try again before drawing to it.
pub fn configure(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
) -> bool {
    let mut last = None;
    for attempt in 0..TRIES {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        // Error scopes are per thread: this catches only our own error.
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        surface.configure(device, config);
        match pollster::block_on(scope.pop()) {
            None => return true,
            Some(error) => last = Some(error),
        }
    }
    if let Some(error) = last {
        tracing::warn!(
            width = config.width,
            height = config.height,
            "could not configure a window surface: {error}"
        );
    }
    false
}
