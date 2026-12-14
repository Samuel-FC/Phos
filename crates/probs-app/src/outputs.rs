//! Display outputs (M2-07, M2-15): one borderless window per engaged output,
//! on its display, above the menu bar, with the cursor hidden. The render
//! thread presents the screen's program into it.
//!
//! Displays are found by their stable UUID and rescanned every two seconds:
//! when a display is unplugged its output window closes (the output shows
//! "display not connected"), and when it returns the window reopens.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use probs_core::Snapshot;
use probs_core::ids::{OutputId, ScreenId};
use probs_core::outputs::OutputTarget;
use probs_render::thread::{RenderMessage, RenderThread};
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::monitor::MonitorHandle;
use winit::platform::macos::MonitorHandleExtMacOS as _;
use winit::window::{Window, WindowId};

use crate::gpu::Gpu;

/// How often displays are listed again (hot-plug).
const SCAN_EVERY: Duration = Duration::from_secs(2);

/// A connected display, for the UI and for opening windows.
#[derive(Clone, Debug)]
pub(crate) struct Display {
    pub(crate) uuid: String,
    pub(crate) name: String,
    pub(crate) size: [u32; 2],
    /// The control window is on this display.
    pub(crate) hosts_control: bool,
    /// Where macOS arranges it, in points: x, y, width, height (M7-09).
    pub(crate) frame: [f32; 4],
    /// Its refresh rate in Hz, when known.
    pub(crate) hz: Option<u32>,
    monitor: MonitorHandle,
}

struct OutputWindow {
    window: Arc<Window>,
    uuid: String,
    screen: ScreenId,
}

#[derive(Default)]
pub(crate) struct OutputWindows {
    windows: HashMap<OutputId, OutputWindow>,
    /// Hidden windows waiting a moment so the render thread lets go of
    /// their surfaces first (a window must close on the main thread).
    closing: Vec<(Instant, Arc<Window>)>,
    displays: Vec<Display>,
    scanned: Option<Instant>,
}

impl OutputWindows {
    pub(crate) fn displays(&self) -> &[Display] {
        &self.displays
    }

    /// When the next display scan is due, for the event loop's wake-up.
    pub(crate) fn next_scan(&self) -> Instant {
        self.scanned.map_or_else(Instant::now, |at| at + SCAN_EVERY)
    }

    pub(crate) fn owns(&self, id: WindowId) -> Option<OutputId> {
        self.windows
            .iter()
            .find(|(_, w)| w.window.id() == id)
            .map(|(output, _)| *output)
    }

    /// Opens and closes output windows to match the engaged outputs.
    pub(crate) fn sync(
        &mut self,
        event_loop: &ActiveEventLoop,
        snap: &Snapshot,
        gpu: &Gpu,
        render: &RenderThread,
        control: &Window,
    ) {
        let now = Instant::now();
        if self.scanned.is_none_or(|at| now >= at + SCAN_EVERY) {
            self.scan(event_loop, control);
            self.scanned = Some(now);
        }
        self.closing
            .retain(|(at, _)| now < *at + Duration::from_secs(1));

        // Surfaces the render thread lost are opened again below.
        for output in render.take_lost() {
            self.close(output, render);
        }

        // What should be on air, and on which display.
        let mut wanted: HashMap<OutputId, (ScreenId, Display)> = HashMap::new();
        for binding in &snap.outputs.bindings {
            if !snap.live.engaged.contains(&binding.id)
                || snap.project.screen(binding.screen).is_none()
            {
                continue;
            }
            let OutputTarget::Display { uuid, .. } = &binding.target else {
                continue;
            };
            if let Some(display) = self.displays.iter().find(|d| d.uuid == *uuid) {
                wanted.insert(binding.id, (binding.screen, display.clone()));
            }
        }
        let stale: Vec<OutputId> = self
            .windows
            .iter()
            .filter(|(id, w)| {
                wanted
                    .get(id)
                    .is_none_or(|(screen, display)| *screen != w.screen || display.uuid != w.uuid)
            })
            .map(|(id, _)| *id)
            .collect();
        for output in stale {
            self.close(output, render);
        }
        let to_open: Vec<(OutputId, ScreenId, Display)> = wanted
            .into_iter()
            .filter(|(id, _)| !self.windows.contains_key(id))
            .map(|(id, (screen, display))| (id, screen, display))
            .collect();
        for (output, screen, display) in to_open {
            let name = snap.project.screen(screen).map_or("", |s| s.name.as_str());
            match open(event_loop, gpu, &display, name) {
                Ok((window, surface, config)) => {
                    let _ = render.sender().send(RenderMessage::AttachOutput {
                        output,
                        screen,
                        surface,
                        config,
                    });
                    self.windows.insert(
                        output,
                        OutputWindow {
                            window,
                            uuid: display.uuid.clone(),
                            screen,
                        },
                    );
                    // Opening a window may have taken the focus.
                    control.focus_window();
                }
                Err(e) => {
                    let name = &display.name;
                    tracing::warn!(display = %name, error = %e, "could not open an output");
                }
            }
        }
    }

    /// The output window was resized (e.g. the display's resolution changed).
    pub(crate) fn resized(&self, output: OutputId, render: &RenderThread) {
        if let Some(w) = self.windows.get(&output) {
            let size = w.window.inner_size();
            let _ = render.sender().send(RenderMessage::ResizeOutput {
                output,
                width: size.width,
                height: size.height,
            });
        }
    }

    fn close(&mut self, output: OutputId, render: &RenderThread) {
        if let Some(w) = self.windows.remove(&output) {
            let _ = render.sender().send(RenderMessage::DetachOutput(output));
            w.window.set_visible(false);
            self.closing.push((Instant::now(), w.window));
        }
    }

    /// Closes every output window (quitting): call after the render thread
    /// stopped, so no surface outlives its window.
    pub(crate) fn close_all(&mut self) {
        self.windows.clear();
        self.closing.clear();
    }

    fn scan(&mut self, event_loop: &ActiveEventLoop, control: &Window) {
        let control_display = control.current_monitor().map(|m| m.native_id());
        let before: Vec<String> = self.displays.iter().map(|d| d.uuid.clone()).collect();
        self.displays = event_loop
            .available_monitors()
            .filter_map(|monitor| {
                let id = monitor.native_id();
                let uuid = probs_platform_macos::displays::display_uuid(id)?;
                let size = monitor.size();
                let scale = monitor.scale_factor().max(0.1) as f32;
                let position = monitor.position();
                let frame = [
                    position.x as f32 / scale,
                    position.y as f32 / scale,
                    size.width as f32 / scale,
                    size.height as f32 / scale,
                ];
                let hz = monitor.refresh_rate_millihertz().map(|m| (m + 500) / 1000);
                Some(Display {
                    uuid,
                    name: probs_platform_macos::displays::display_name(id)
                        .or_else(|| monitor.name())
                        .unwrap_or_else(|| "Display".to_owned()),
                    size: [size.width, size.height],
                    hosts_control: control_display == Some(id),
                    frame,
                    hz,
                    monitor,
                })
            })
            .collect();
        let now: Vec<String> = self.displays.iter().map(|d| d.uuid.clone()).collect();
        if now != before {
            for d in &self.displays {
                tracing::info!(uuid = %d.uuid, name = %d.name, width = d.size[0], height = d.size[1], "display connected");
            }
        }
    }
}

type Opened = (
    Arc<Window>,
    wgpu::Surface<'static>,
    wgpu::SurfaceConfiguration,
);

/// A borderless window covering the display, and its surface.
fn open(
    event_loop: &ActiveEventLoop,
    gpu: &Gpu,
    display: &Display,
    screen_name: &str,
) -> anyhow::Result<Opened> {
    let scale = display.monitor.scale_factor();
    let position = display.monitor.position().to_logical::<f64>(scale);
    let size = display.monitor.size().to_logical::<f64>(scale);
    let attributes = Window::default_attributes()
        .with_title(format!("ProBS – {screen_name}"))
        .with_decorations(false)
        .with_resizable(false)
        .with_visible(false)
        .with_position(LogicalPosition::new(position.x, position.y))
        .with_inner_size(LogicalSize::new(size.width, size.height));
    let window = Arc::new(event_loop.create_window(attributes)?);
    probs_platform_macos::displays::configure_output_window(window.as_ref());
    window.set_cursor_visible(false);
    window.set_visible(true);

    let surface = gpu.instance.create_surface(Arc::clone(&window))?;
    let pixels = window.inner_size();
    let mut config = surface
        .get_default_config(&gpu.adapter, pixels.width.max(1), pixels.height.max(1))
        .ok_or_else(|| anyhow::anyhow!("the display's surface is not supported"))?;
    // The canvases are sRGB: an sRGB surface shows them exactly.
    let caps = surface.get_capabilities(&gpu.adapter);
    if let Some(format) = caps.formats.iter().find(|f| f.is_srgb()) {
        config.format = *format;
    }
    config.present_mode = wgpu::PresentMode::AutoVsync;
    config.desired_maximum_frame_latency = 2;
    config.view_formats.clear();
    Ok((window, surface, config))
}
