//! The GPU device and the egui painter for the control window.
//!
//! One `wgpu::Device` is created at startup. The compositor's render thread
//! shares it, so the UI monitors draw the program and preview textures
//! without copies (ARCHITECTURE §6).

use std::collections::HashMap;
use std::sync::Arc;

use phos_core::ids::{ScreenId, SlideId, SourceId};
use phos_render::thread::{EditTarget, EditorView, MonitorViews, SlideThumbs};

use anyhow::{Context as _, Result, anyhow};
use winit::dpi::PhysicalSize;
use winit::window::Window;

/// The wgpu instance, adapter, device and queue.
pub(crate) struct Gpu {
    pub(crate) instance: wgpu::Instance,
    pub(crate) adapter: wgpu::Adapter,
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
}

impl Gpu {
    /// Creates the GPU device for a window, plus that window's surface.
    pub(crate) fn for_window(window: Arc<Window>) -> Result<(Self, WindowSurface)> {
        let instance = new_instance();
        let surface = instance
            .create_surface(Arc::clone(&window))
            .context("could not create a drawing surface for the window")?;
        let gpu = Self::request(instance, Some(&surface))?;
        let surface = WindowSurface::new(&gpu, surface, &window)?;
        Ok((gpu, surface))
    }

    /// Creates a GPU device without any window, for offscreen rendering and tests.
    #[cfg(test)]
    pub(crate) fn headless() -> Result<Self> {
        Self::request(new_instance(), None)
    }

    fn request(instance: wgpu::Instance, surface: Option<&wgpu::Surface<'_>>) -> Result<Self> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            ..Default::default()
        }))
        .context("no compatible GPU found")?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("Phos device"),
            // Everything the GPU offers, e.g. 16k textures for large stills (M2).
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .context("could not open the GPU device")?;

        Ok(Self {
            instance,
            adapter,
            device,
            queue,
        })
    }

    /// A short description for the About box and status bar, e.g. "Apple M1 Pro · Metal".
    pub(crate) fn description(&self) -> String {
        let info = self.adapter.get_info();
        format!("{} · {:?}", info.name, info.backend)
    }
}

fn new_instance() -> wgpu::Instance {
    // `WGPU_BACKEND` and friends can still override this for debugging.
    wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env())
}

/// The result of asking a window surface for a frame.
pub(crate) enum Acquired {
    /// Draw into this frame and present it.
    Frame(wgpu::SurfaceTexture),
    /// No frame now, but the surface was repaired: redraw right away.
    Retry,
    /// No frame, and retrying now is pointless (e.g. the window is hidden).
    Skip,
}

/// A configured swapchain surface for one window.
pub(crate) struct WindowSurface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    window: Arc<Window>,
    /// Its last configure failed (FB-64): done again before drawing.
    stale: bool,
}

impl WindowSurface {
    fn new(gpu: &Gpu, surface: wgpu::Surface<'static>, window: &Arc<Window>) -> Result<Self> {
        let caps = surface.get_capabilities(&gpu.adapter);
        // egui blends in gamma space, so it wants a non-sRGB target.
        let format = egui_wgpu::preferred_framebuffer_format(&caps.formats)
            .map_err(|err| anyhow!("no usable surface format: {err}"))?;
        let size = window.inner_size();
        // Start from wgpu's defaults (colour space, alpha mode, …) and set what we need.
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .context("the window surface is not supported by this GPU")?;
        config.format = format;
        config.present_mode = wgpu::PresentMode::AutoVsync;
        config.desired_maximum_frame_latency = 2;
        config.view_formats.clear();
        let stale = !phos_render::surface::configure(&surface, &gpu.device, &config);
        Ok(Self {
            surface,
            config,
            window: Arc::clone(window),
            stale,
        })
    }

    fn configure(&mut self, gpu: &Gpu) {
        self.stale = !phos_render::surface::configure(&self.surface, &gpu.device, &self.config);
    }

    pub(crate) fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    pub(crate) fn size_in_pixels(&self) -> [u32; 2] {
        [self.config.width, self.config.height]
    }

    /// Reconfigures the surface after the window was resized. A zero size
    /// (minimised window) is ignored; the next real size reconfigures.
    pub(crate) fn resize(&mut self, gpu: &Gpu, size: PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.config.width = size.width;
        self.config.height = size.height;
        self.configure(gpu);
    }

    /// Gets the next frame to draw into, recovering from an outdated or lost surface.
    pub(crate) fn acquire(&mut self, gpu: &Gpu) -> Acquired {
        if self.stale {
            self.configure(gpu);
            if self.stale {
                return Acquired::Retry;
            }
        }
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => Acquired::Frame(frame),
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                // Use this frame, then reconfigure for the next one.
                self.configure(gpu);
                Acquired::Frame(frame)
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.configure(gpu);
                Acquired::Retry
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                // Reconfiguring a lost surface is not enough: make a new one.
                match gpu.instance.create_surface(Arc::clone(&self.window)) {
                    Ok(surface) => {
                        self.surface = surface;
                        self.configure(gpu);
                    }
                    Err(err) => {
                        tracing::warn!("could not recreate the window surface: {err}");
                        return Acquired::Skip;
                    }
                }
                Acquired::Retry
            }
            // No drawable arrived in time: worth another try (each try waits).
            wgpu::CurrentSurfaceTexture::Timeout => Acquired::Retry,
            // The window is hidden: retrying would spin the CPU. When it becomes
            // visible, winit sends `Occluded(false)` and egui asks for a repaint.
            wgpu::CurrentSurfaceTexture::Occluded | wgpu::CurrentSurfaceTexture::Validation => {
                Acquired::Skip
            }
        }
    }

    pub(crate) fn present(&self, gpu: &Gpu, frame: wgpu::SurfaceTexture) {
        self.window.pre_present_notify();
        gpu.queue.present(frame);
    }
}

/// Draws egui output with `egui_wgpu::Renderer`.
/// A screen's program and preview canvases as egui textures.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Canvas {
    generation: u64,
    pub(crate) program: egui::TextureId,
    pub(crate) preview: egui::TextureId,
}

/// The slide tiles' pictures, as egui sees them (FB-10b).
#[derive(Default)]
pub(crate) struct SlideTiles {
    generation: u64,
    pub(crate) source: Option<SourceId>,
    pub(crate) textures: HashMap<SlideId, egui::TextureId>,
}

/// The canvas editor's texture, as egui sees it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EditorCanvas {
    generation: u64,
    pub(crate) target: EditTarget,
    pub(crate) texture: egui::TextureId,
}

pub(crate) struct EguiPainter {
    renderer: egui_wgpu::Renderer,
}

/// One frame of egui output, ready to paint. Painting consumes the texture
/// changes: egui checks (in debug builds) that none is dropped unapplied.
pub(crate) struct EguiFrame<'a> {
    pub(crate) primitives: &'a [egui::ClippedPrimitive],
    pub(crate) textures: egui::TexturesDelta,
    pub(crate) pixels_per_point: f32,
}

impl EguiPainter {
    pub(crate) fn new(gpu: &Gpu, target_format: wgpu::TextureFormat) -> Self {
        Self {
            renderer: egui_wgpu::Renderer::new(
                &gpu.device,
                target_format,
                egui_wgpu::RendererOptions::default(),
            ),
        }
    }

    /// Makes the render thread's canvas textures available to egui: new ones
    /// are registered, recreated ones re-pointed, removed ones freed.
    pub(crate) fn sync_canvases(
        &mut self,
        gpu: &Gpu,
        monitors: &HashMap<ScreenId, MonitorViews>,
        canvases: &mut HashMap<ScreenId, Canvas>,
    ) {
        canvases.retain(|id, canvas| {
            let keep = monitors.contains_key(id);
            if !keep {
                self.renderer.free_texture(&canvas.program);
                self.renderer.free_texture(&canvas.preview);
            }
            keep
        });
        let filter = wgpu::FilterMode::Linear;
        for (id, views) in monitors {
            match canvases.get_mut(id) {
                Some(canvas) if canvas.generation == views.generation => {}
                Some(canvas) => {
                    self.renderer.update_egui_texture_from_wgpu_texture(
                        &gpu.device,
                        &views.program,
                        filter,
                        canvas.program,
                    );
                    self.renderer.update_egui_texture_from_wgpu_texture(
                        &gpu.device,
                        &views.preview,
                        filter,
                        canvas.preview,
                    );
                    canvas.generation = views.generation;
                }
                None => {
                    let canvas = Canvas {
                        generation: views.generation,
                        program: self.renderer.register_native_texture(
                            &gpu.device,
                            &views.program,
                            filter,
                        ),
                        preview: self.renderer.register_native_texture(
                            &gpu.device,
                            &views.preview,
                            filter,
                        ),
                    };
                    canvases.insert(*id, canvas);
                }
            }
        }
    }

    /// Keeps the slide tiles' egui textures in step with the render thread.
    pub(crate) fn sync_slide_tiles(
        &mut self,
        gpu: &Gpu,
        view: Option<&SlideThumbs>,
        tiles: &mut SlideTiles,
    ) {
        if let Some(view) = view
            && tiles.source == Some(view.source)
            && tiles.generation == view.generation
        {
            return;
        }
        for (_, texture) in tiles.textures.drain() {
            self.renderer.free_texture(&texture);
        }
        *tiles = SlideTiles::default();
        if let Some(view) = view {
            tiles.source = Some(view.source);
            tiles.generation = view.generation;
            for (slide, texture) in &view.slides {
                let id = self.renderer.register_native_texture(
                    &gpu.device,
                    texture,
                    wgpu::FilterMode::Linear,
                );
                tiles.textures.insert(*slide, id);
            }
        }
    }

    /// Keeps the canvas editor's egui texture in step with the render thread.
    pub(crate) fn sync_editor(
        &mut self,
        gpu: &Gpu,
        view: Option<&EditorView>,
        canvas: &mut Option<EditorCanvas>,
    ) {
        let filter = wgpu::FilterMode::Linear;
        match (view, canvas.as_mut()) {
            (None, None) => {}
            (None, Some(old)) => {
                self.renderer.free_texture(&old.texture);
                *canvas = None;
            }
            (Some(view), Some(old)) if old.generation == view.generation => {}
            (Some(view), Some(old)) => {
                self.renderer.update_egui_texture_from_wgpu_texture(
                    &gpu.device,
                    &view.view,
                    filter,
                    old.texture,
                );
                old.generation = view.generation;
                old.target = view.target;
            }
            (Some(view), None) => {
                *canvas = Some(EditorCanvas {
                    generation: view.generation,
                    target: view.target,
                    texture: self
                        .renderer
                        .register_native_texture(&gpu.device, &view.view, filter),
                });
            }
        }
    }

    /// Uploads texture changes and, if there is a target, draws the frame into
    /// it and submits. Texture changes are applied even without a target, so
    /// a skipped frame never loses the font atlas or an image.
    pub(crate) fn paint(
        &mut self,
        gpu: &Gpu,
        target: Option<(&wgpu::TextureView, [u32; 2])>,
        mut frame: EguiFrame<'_>,
    ) {
        for (id, deltas) in frame.textures.set.drain() {
            for delta in &deltas {
                self.renderer
                    .update_texture(&gpu.device, &gpu.queue, id, delta);
            }
        }

        if let Some((view, size_in_pixels)) = target {
            let screen = egui_wgpu::ScreenDescriptor {
                size_in_pixels,
                pixels_per_point: frame.pixels_per_point,
            };
            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("egui"),
                });
            let user_commands = self.renderer.update_buffers(
                &gpu.device,
                &gpu.queue,
                &mut encoder,
                frame.primitives,
                &screen,
            );
            {
                let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("egui"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(crate::theme::clear_color()),
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                // The pass is not used after `render`, and the encoder is only
                // touched again once the pass is dropped at the end of this block.
                self.renderer
                    .render(&mut pass.forget_lifetime(), frame.primitives, &screen);
            }
            gpu.queue
                .submit(user_commands.into_iter().chain([encoder.finish()]));
        }

        // After submit: wgpu keeps a texture alive while the GPU still uses it.
        for id in frame.textures.free.drain() {
            self.renderer.free_texture(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use phos_updater::{Asset, Progress, Release};

    use super::{EguiFrame, EguiPainter, Gpu};
    use crate::settings::Settings;
    use crate::theme::palette;
    use crate::ui;
    use crate::update::{Phase, UpdateController};

    const SIZE: [u32; 2] = [1280, 800];
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

    /// Renders one UI frame into `view` through the same painter as the window.
    /// `time` advances egui's clock so fade-in animations finish; `events`
    /// are this frame's input (a click in the interaction checks).
    #[expect(clippy::too_many_arguments, reason = "a test helper")]
    fn render(
        target: &Target<'_>,
        painter: &mut EguiPainter,
        ctx: &egui::Context,
        state: &mut ui::UiState,
        updates: &mut UpdateController,
        info: &ui::AppInfo,
        time: f64,
        events: Vec<egui::Event>,
    ) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(SIZE[0] as f32, SIZE[1] as f32),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |root| ui::show(root, state, info, updates));
        let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        assert!(!primitives.is_empty(), "the UI drew nothing");
        painter.paint(
            target.gpu,
            Some((&target.view, SIZE)),
            EguiFrame {
                primitives: &primitives,
                textures: output.textures_delta,
                pixels_per_point: output.pixels_per_point,
            },
        );
    }

    /// An engine with two screens, a few scenes and layers, one scene live.
    fn sample_engine(
        library: &std::sync::Arc<phos_lyrics::Library>,
        bibles: &std::sync::Arc<phos_bible::Bibles>,
    ) -> phos_core::Engine {
        use phos_core::{Command, Origin};
        let engine = phos_core::Engine::start(
            phos_core::model::Project::default(),
            None,
            phos_core::EngineConfig {
                library: Some(library.clone()),
                bibles: Some(bibles.clone()),
                ..phos_core::EngineConfig::default()
            },
        );
        let h = engine.handle();
        for json in [
            r#"{"type":"screen.create","name":"LED wall","width":3840,"height":1080}"#,
            r#"{"type":"screen.create","name":"Side screen"}"#,
            r#"{"type":"screen.create","name":"Stage","fps":"60"}"#,
            r#"{"type":"screen.update","screen":"Stage","mode":"direct"}"#,
            r##"{"type":"scene.create","name":"Welcome","color":"#8ab4f8"}"##,
            r##"{"type":"scene.create","name":"Worship","color":"#6fdc9f"}"##,
            r#"{"type":"scene.create","name":"Sermon"}"#,
            r#"{"type":"scene.set_excluded","screen":"Stage","scene":"Welcome","excluded":true}"#,
            r##"{"type":"source.create","name":"Background","kind":{"type":"color"},"props":{"color":{"color":"#203050"}}}"##,
            r#"{"type":"source.create","name":"Lyrics","kind":{"type":"lyrics_current"}}"#,
            r#"{"type":"source.create","name":"Title","kind":{"type":"text"},"props":{"text":{"text":"Welcome home"}}}"#,
            r#"{"type":"item.add","screen":"LED wall","scene":"Welcome","source":"Background"}"#,
            r#"{"type":"item.add","screen":"LED wall","scene":"Welcome","source":"Title","transform":{"x":960,"y":300,"width":1920,"height":480}}"#,
            r#"{"type":"items.copy_to_screen","scene":"Welcome","from":"LED wall","to":"Side screen"}"#,
            r#"{"type":"item.add","screen":"Side screen","scene":"Worship","source":"Lyrics"}"#,
            r#"{"type":"project.update","transition":{"kind":"cut","duration_ms":0}}"#,
            r#"{"type":"scene.take","scene":"Welcome"}"#,
            r#"{"type":"scene.cue","scene":"Worship"}"#,
            r##"{"type":"screen.update","screen":"Side screen","transition":{"kind":"dip","duration_ms":1000,"color":"#ffffff"}}"##,
            r#"{"type":"screen.panic","screen":"Stage","to":"black"}"#,
            r#"{"type":"output.add","screen":"LED wall","target":{"type":"display","uuid":"0000-TEST","name":"LED processor"}}"#,
            r#"{"type":"output.engage","screen":"LED wall"}"#,
        ] {
            let command: Command = serde_json::from_str(json).unwrap();
            h.execute(command, Origin::Ui).unwrap();
        }
        engine
    }

    /// A release like the ones `cargo xtask dist` publishes.
    fn sample_release(prerelease: bool) -> Release {
        let version =
            semver::Version::parse(if prerelease { "1.3.0-rc.2" } else { "1.3.0" }).unwrap();
        let asset = |name: String| Asset {
            url: format!("https://example.invalid/{name}"),
            name,
            size: 5_300_000,
        };
        Release {
            prerelease,
            notes: "### New\n\
                    - Bible: Dutch and English reference parser (“Joh 3:16-18”) (abc1234)\n\
                    - Stage messages component (abc1234)\n\n\
                    ### Fixes\n\
                    - Image reload when Dropbox replaces a file while it is open (abc1234)\n\n\
                    ### Performance\n\
                    - Lower GPU use for hidden preview monitors (abc1234)\n\n\
                    ---\nFirst install: …"
                .into(),
            published_at: "2026-12-12T10:00:00Z".into(),
            page: "https://example.invalid/release".into(),
            zip: asset(Release::zip_name(&version)),
            signature: asset(format!("{}.minisig", Release::zip_name(&version))),
            version,
        }
    }

    /// An offscreen render target the size of a small window.
    struct Target<'a> {
        gpu: &'a Gpu,
        texture: wgpu::Texture,
        view: wgpu::TextureView,
    }

    impl<'a> Target<'a> {
        fn new(gpu: &'a Gpu) -> Self {
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("offscreen target"),
                size: wgpu::Extent3d {
                    width: SIZE[0],
                    height: SIZE[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            Self { gpu, texture, view }
        }

        /// Reads the whole image back as tightly packed BGRA rows.
        fn read(&self) -> Vec<u8> {
            let bytes_per_row = SIZE[0] * 4; // 5120: already a multiple of 256
            let buffer = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("readback"),
                size: u64::from(bytes_per_row * SIZE[1]),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                self.texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bytes_per_row),
                        rows_per_image: None,
                    },
                },
                self.texture.size(),
            );
            self.gpu.queue.submit([encoder.finish()]);
            buffer.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
            self.gpu
                .device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            buffer.get_mapped_range(..).unwrap().to_vec()
        }

        /// Saves the image as `<name>.bmp` when `PHOS_UI_SNAPSHOT_DIR` is set,
        /// so the UI can be looked at without a screen (e.g. by an AI session
        /// that cannot take screenshots). BMP needs no image library.
        fn snapshot(&self, name: &str) {
            let Some(dir) = std::env::var_os("PHOS_UI_SNAPSHOT_DIR") else {
                return;
            };
            let pixels = self.read();
            let image_size = u32::try_from(pixels.len()).unwrap();
            let mut bmp = Vec::with_capacity(pixels.len() + 54);
            bmp.extend_from_slice(b"BM");
            bmp.extend_from_slice(&(54 + image_size).to_le_bytes());
            bmp.extend_from_slice(&0u32.to_le_bytes());
            bmp.extend_from_slice(&54u32.to_le_bytes()); // pixel data offset
            bmp.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER
            bmp.extend_from_slice(&(SIZE[0] as i32).to_le_bytes());
            bmp.extend_from_slice(&(-(SIZE[1] as i32)).to_le_bytes()); // top-down rows
            bmp.extend_from_slice(&1u16.to_le_bytes()); // planes
            bmp.extend_from_slice(&32u16.to_le_bytes()); // BGRX
            bmp.extend_from_slice(&[0; 24]); // no compression, default resolution
            bmp.extend_from_slice(&pixels);
            let path = std::path::Path::new(&dir).join(format!("{name}.bmp"));
            std::fs::write(&path, bmp).unwrap();
            eprintln!("snapshot: {}", path.display());
        }
    }

    /// Draws the real UI offscreen on the GPU: the plain window, each dialog,
    /// and every state of the update dialog. wgpu panics on any validation
    /// error, so this covers the egui pipeline, the theme and every widget we
    /// use. Skipped when there is no GPU.
    #[test]
    fn renders_the_ui_offscreen() {
        let gpu = match Gpu::headless() {
            Ok(gpu) => gpu,
            Err(err) => {
                eprintln!("skipped: no GPU available ({err:#})");
                return;
            }
        };
        let target = Target::new(&gpu);
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        // A character no font can draw shows as a box ("tofu"): fail instead.
        ctx.set_missing_glyph_policy(egui::epaint::text::MissingGlyphPolicy::Panic);
        let painter = std::cell::RefCell::new(EguiPainter::new(&gpu, FORMAT));
        let info = ui::AppInfo {
            version: "1.2.3-rc.4",
            gpu: gpu.description(),
        };
        let new_updates = || {
            let mut updates = UpdateController::new(
                semver::Version::parse(info.version).unwrap(),
                Settings::default(),
            );
            // The test binary is not an app bundle; show the install buttons anyway.
            updates.not_installable = None;
            updates
        };
        let time = std::cell::Cell::new(0.0);
        let frame = |state: &mut ui::UiState, updates: &mut UpdateController, events, dt: f64| {
            time.set(time.get() + dt);
            render(
                &target,
                &mut painter.borrow_mut(),
                &ctx,
                state,
                updates,
                &info,
                time.get(),
                events,
            );
        };
        let show = |state: &mut ui::UiState, updates: &mut UpdateController, name: &str| {
            // A few frames, one second apart, so fade-ins have finished.
            for _ in 0..3 {
                frame(state, updates, Vec::new(), 1.0);
            }
            target.snapshot(name);
        };
        // A click: move there, press, release (quickly, or it is no click),
        // and a frame to settle.
        let click = |state: &mut ui::UiState,
                     updates: &mut UpdateController,
                     at: egui::Pos2,
                     button: egui::PointerButton| {
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(state, updates, vec![egui::Event::PointerMoved(at)], 0.05);
            frame(state, updates, vec![press(true)], 0.05);
            frame(state, updates, vec![press(false)], 0.05);
            frame(state, updates, Vec::new(), 0.05);
        };

        show(&mut ui::UiState::default(), &mut new_updates(), "main");
        // Top-left is the empty workspace: it must show the panel colour.
        let pixels = target.read();
        let (b, g, r) = (
            pixels[8 * 4 * 1280 + 32],
            pixels[8 * 4 * 1280 + 33],
            pixels[8 * 4 * 1280 + 34],
        );
        let [er, eg, eb, _] = palette::BG_PANEL.to_array();
        for (got, want) in [(r, er), (g, eg), (b, eb)] {
            assert!(got.abs_diff(want) <= 2, "pixel {r},{g},{b} is not BG_PANEL");
        }

        // The operator workspace with a sample service, its monitors drawn
        // by the real render thread.
        let library = std::sync::Arc::new(phos_lyrics::Library::in_memory().unwrap());
        let bibles = std::sync::Arc::new(phos_bible::Bibles::in_memory().unwrap());
        phos_bible::bundled::install(&bibles).unwrap();
        let engine = sample_engine(&library, &bibles);
        let render = phos_render::thread::RenderThread::start(
            gpu.device.clone(),
            gpu.queue.clone(),
            engine.handle(),
            Box::new(|| {}),
        );
        // An image (a logo with a transparent background) through the real
        // loader and ImageIO, and an image whose file is missing.
        let dir = std::env::temp_dir().join(format!("phos-ui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let logo = dir.join("logo.png");
        {
            let (w, h) = (240u32, 120u32);
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                for x in 0..w {
                    let inside = (x as f32 - 120.0).powi(2) / 110.0f32.powi(2)
                        + (y as f32 - 60.0).powi(2) / 50.0f32.powi(2)
                        < 1.0;
                    let px = if inside {
                        [0xf2, 0xc9, (x % 256) as u8, 255]
                    } else {
                        [0, 0, 0, 0]
                    };
                    rgba.extend_from_slice(&px);
                }
            }
            let file = std::fs::File::create(&logo).unwrap();
            let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&rgba)
                .unwrap();
        }
        let missing = dir.join("gone.png");
        let h = engine.handle();
        for command in [
            serde_json::json!({"type":"source.create","name":"Logo","kind":{"type":"image","path":logo}}),
            serde_json::json!({"type":"source.create","name":"Old logo","kind":{"type":"image","path":missing}}),
            serde_json::json!({"type":"item.add","screen":"Side screen","scene":"Welcome","source":"Logo",
                "transform":{"x":1320,"y":60,"width":480,"height":240}}),
            // FB-66: its layer has the amber sign, the file is missing.
            serde_json::json!({"type":"item.add","screen":"Side screen","scene":"Welcome","source":"Old logo"}),
        ] {
            let command: phos_core::Command = serde_json::from_value(command).unwrap();
            h.execute(command, phos_core::Origin::Ui).unwrap();
        }
        let sender = render.sender();
        let loader = phos_media::ImageLoader::start(
            std::sync::Arc::new(phos_platform_macos::image::ImageIo),
            Box::new(move |update| {
                if let phos_media::MediaUpdate::Image { path, image } = update {
                    let _ = sender.send(phos_render::thread::RenderMessage::Image {
                        path,
                        width: image.width,
                        height: image.height,
                        rgba: image.rgba,
                    });
                }
            }),
        );
        loader.set_wanted(phos_render::Renderer::image_paths(&h.snapshot().project));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            let statuses = loader.statuses();
            if statuses.get(&logo) == Some(&phos_media::MediaStatus::Ready)
                && statuses.get(&missing) == Some(&phos_media::MediaStatus::Missing)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            loader.statuses().get(&logo),
            Some(&phos_media::MediaStatus::Ready)
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let monitors = loop {
            if render.fonts_ready() || std::time::Instant::now() > deadline {
                // Let every screen draw once more, now with text.
                std::thread::sleep(Duration::from_millis(100));
                break render.monitors.lock().unwrap().clone();
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(monitors.len(), 3, "every screen has canvases");
        let mut canvases = std::collections::HashMap::new();
        painter
            .borrow_mut()
            .sync_canvases(&gpu, &monitors, &mut canvases);
        let mut workspace = crate::workspace::Workspace::new(
            engine.handle(),
            crate::workspace::WorkspacePrefs::default(),
            Some(library.clone()),
            Some(bibles.clone()),
        );
        workspace.canvases = canvases
            .iter()
            .map(|(id, c)| (*id, [c.program, c.preview]))
            .collect();
        workspace.render_stats = render.stats.lock().unwrap().clone();
        workspace.media_status = loader.statuses();
        // The screen dots (FB-12): the LED wall on air (its display is
        // connected here), the side screen on air with its display
        // unplugged, the stage a placeholder (off).
        for command in [
            serde_json::json!({"type":"output.add","screen":"Side screen",
                "target":{"type":"display","uuid":"side-uuid","name":"Side TV"}}),
            serde_json::json!({"type":"output.engage","screen":"Side screen"}),
        ] {
            let command: phos_core::Command = serde_json::from_value(command).unwrap();
            h.execute(command, phos_core::Origin::Ui).unwrap();
        }
        workspace.displays = vec![
            crate::workspace::DisplayChoice {
                uuid: "built-in".into(),
                name: "Built-in Retina Display".into(),
                size: [3024, 1964],
                hosts_control: true,
                frame: [0.0, 0.0, 1512.0, 982.0],
                hz: Some(120),
            },
            crate::workspace::DisplayChoice {
                uuid: "0000-TEST".into(),
                name: "LED processor".into(),
                size: [3840, 1080],
                hosts_control: false,
                frame: [1512.0, -200.0, 3840.0, 1080.0],
                hz: Some(50),
            },
        ];
        let mut workspace = ui::UiState {
            workspace: Some(workspace),
            ..ui::UiState::default()
        };
        show(&mut workspace, &mut new_updates(), "workspace");

        // Long names and many elements (FB-02, FB-03): the columns keep
        // their width, names are cut off, every element tile has the same
        // size; selecting an element shows the inspector again (FB-05).
        let long = "Announcements, church family news and the offering before the sermon";
        let mut commands = vec![
            serde_json::json!({"type":"scene.create","name":long}),
            serde_json::json!({"type":"scene.duplicate","scene":"Worship"}),
            serde_json::json!({"type":"item.add","screen":"LED wall","scene":"Welcome","source":"Lyrics"}),
        ];
        for n in 1..=14 {
            let name = if n % 3 == 0 {
                format!("{long} {n}")
            } else {
                format!("Element {n}")
            };
            commands.push(
                serde_json::json!({"type":"source.create","name":name,"kind":{"type":"text"}}),
            );
        }
        // Sections (FB-08): one open with a colour, one collapsed holding
        // the live scene's neighbour, so its header shows dots and a count.
        commands.extend([
            serde_json::json!({"type":"section.create","name":"Worship set","color":"#6fdc9f","scene":"Worship"}),
            serde_json::json!({"type":"section.create","name":"After the service","scene":long}),
            serde_json::json!({"type":"section.set_collapsed","section":"After the service","collapsed":true}),
        ]);
        for command in commands {
            let command: phos_core::Command = serde_json::from_value(command).unwrap();
            h.execute(command, phos_core::Origin::Ui).unwrap();
        }
        let lyrics = h
            .snapshot()
            .project
            .sources
            .values()
            .find(|s| s.name == "Lyrics")
            .unwrap()
            .id;
        if let Some(w) = &mut workspace.workspace {
            w.select_source_for_test(lyrics);
        }
        show(&mut workspace, &mut new_updates(), "workspace-long-names");
        if let Some(w) = &mut workspace.workspace {
            w.clear_selection_for_test();
        }

        // The canvas editor on the Side screen's Welcome scene, logo selected.
        let snap = h.snapshot();
        let side = snap
            .project
            .screens
            .iter()
            .find(|s| s.name == "Side screen")
            .unwrap();
        let welcome = snap
            .project
            .scenes
            .iter()
            .find(|s| s.name == "Welcome")
            .unwrap()
            .id;
        let logo_item = side.instances[&welcome]
            .items
            .iter()
            .find(|i| snap.project.sources[&i.source].name == "Logo")
            .unwrap()
            .id;
        // FB-23: the layer rows show a locked layer (the logo) and a hidden
        // one by their icons.
        let other = side.instances[&welcome]
            .items
            .iter()
            .find(|i| i.id != logo_item)
            .map(|i| i.id);
        for (item, visible, locked) in [
            (Some(logo_item), None, Some(true)),
            (other, Some(false), None),
        ] {
            if let Some(item) = item {
                h.execute(
                    phos_core::Command::ItemUpdate {
                        item,
                        name: None,
                        transform: None,
                        opacity: None,
                        visible,
                        locked,
                        blend: None,
                    },
                    phos_core::Origin::Ui,
                )
                .expect("updates the layer");
            }
        }
        render
            .sender()
            .send(phos_render::thread::RenderMessage::Editor(Some(
                phos_render::thread::EditTarget::Scene(side.id, welcome),
            )))
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while render.editor.lock().unwrap().is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(100));
        let view = render.editor.lock().unwrap().clone();
        assert!(view.is_some(), "the editor canvas is drawn");
        let mut editor = None;
        painter
            .borrow_mut()
            .sync_editor(&gpu, view.as_ref(), &mut editor);
        if let Some(w) = workspace.workspace.as_mut() {
            w.editor_canvas = editor.map(|e| (e.target, e.texture));
            w.edit_for_test(side.id, welcome, logo_item);
        }
        show(&mut workspace, &mut new_updates(), "canvas-editor");

        // FB-31: a layer moved off the canvas zooms the editor out.
        let logo_at = side.instances[&welcome]
            .items
            .iter()
            .find(|i| i.id == logo_item)
            .unwrap()
            .transform;
        let move_logo = |h: &phos_core::EngineHandle, transform| {
            h.execute(
                phos_core::Command::ItemUpdate {
                    item: logo_item,
                    name: None,
                    transform: Some(transform),
                    opacity: None,
                    visible: None,
                    locked: None,
                    blend: None,
                },
                phos_core::Origin::Ui,
            )
            .expect("moves the logo");
        };
        move_logo(
            &h,
            phos_core::model::Transform {
                x: side.canvas.width as f32 + 150.0,
                y: -250.0,
                ..logo_at
            },
        );
        // FB-36: the Inspector's Hide after row, on.
        let hide = |h: &phos_core::EngineHandle, hide_after| {
            h.execute(
                phos_core::Command::ItemSetHideAfter {
                    item: logo_item,
                    hide_after,
                },
                phos_core::Origin::Ui,
            )
            .expect("sets hide after");
        };
        // Welcome went on air at the start, more than a second ago: the
        // logo has faded out on air, so its layer row is greyed (FB-36).
        hide(
            &h,
            Some(phos_core::model::HideAfter {
                after_ms: 1000,
                fade_ms: 0,
            }),
        );
        std::thread::sleep(Duration::from_millis(1100));
        show(
            &mut workspace,
            &mut new_updates(),
            "canvas-editor-off-canvas",
        );
        hide(&h, None);
        move_logo(&h, logo_at);

        // FB-27: files from Finder over the canvas light it up.
        if let Some(w) = workspace.workspace.as_mut() {
            w.hover_files_for_test = true;
        }
        let over = egui::pos2(700.0, 380.0);
        frame(
            &mut workspace,
            &mut new_updates(),
            vec![egui::Event::PointerMoved(over)],
            0.05,
        );
        show(&mut workspace, &mut new_updates(), "drop-files");
        if let Some(w) = workspace.workspace.as_mut() {
            w.hover_files_for_test = false;
        }

        // FB-01: Done closes the editor, and the render thread lets go of the
        // editor's canvas before the UI paints its last frame with it. That
        // frame must still paint: destroying the texture made the submission
        // a wgpu validation error, and the app crashed on Done.
        render
            .sender()
            .send(phos_render::thread::RenderMessage::Editor(None))
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while render.editor.lock().unwrap().is_some() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            render.editor.lock().unwrap().is_none(),
            "the editor stopped"
        );
        show(&mut workspace, &mut new_updates(), "canvas-editor-closing");

        // A slideshow of two images, selected: its inspector.
        let command: phos_core::Command = serde_json::from_value(serde_json::json!({
            "type":"source.create","name":"Announcements","kind":{"type":"slideshow",
            "files":[logo, missing],"interval_ms":8000,"fade_ms":1000}}))
        .unwrap();
        let show_id = h
            .execute(command, phos_core::Origin::Ui)
            .unwrap()
            .created
            .unwrap()
            .parse()
            .unwrap();
        if let Some(w) = workspace.workspace.as_mut() {
            w.select_source_for_test(show_id);
        }
        show(&mut workspace, &mut new_updates(), "slideshow");

        // FB-10: a designed slide first, with a colour and a text layer, its
        // own name and time, selected in the list; then in the slide editor.
        let created = |json: serde_json::Value| -> String {
            let command: phos_core::Command = serde_json::from_value(json).unwrap();
            h.execute(command, phos_core::Origin::Ui)
                .unwrap()
                .created
                .unwrap_or_default()
        };
        let source = show_id.to_string();
        let slide: phos_core::ids::SlideId = created(serde_json::json!({
            "type":"slideshow.slide_add","source":source,"at":0}))
        .parse()
        .unwrap();
        created(
            serde_json::json!({"type":"slideshow.item_create","source":source,
            "slide":slide,"kind":{"type":"color"},"name":"Backdrop",
            "props":{"color":{"color":"#203050"}}}),
        );
        let text_layer: phos_core::ids::ItemId = created(
            serde_json::json!({"type":"slideshow.item_create","source":source,
            "slide":slide,"kind":{"type":"text"},"name":"Welcome text",
            "props":{"text":{"text":"Welcome home"}}}),
        )
        .parse()
        .unwrap();
        created(
            serde_json::json!({"type":"slideshow.slide_update","source":source,
            "slide":slide,"name":"Welcome","time":{"ms":10000}}),
        );
        // FB-10b: the slides as tiles, drawn by the render thread.
        render
            .sender()
            .send(phos_render::thread::RenderMessage::SlideThumbs(Some(
                show_id,
            )))
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while render
            .slide_thumbs
            .lock()
            .unwrap()
            .as_ref()
            .is_none_or(|t| t.slides.len() < 3)
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        // Text arrives from the text thread and redraws the tiles.
        std::thread::sleep(Duration::from_millis(700));
        let tiles = render.slide_thumbs.lock().unwrap().clone();
        assert_eq!(
            tiles.as_ref().map(|t| t.slides.len()),
            Some(3),
            "a tile per slide: the designed one and one per image"
        );
        let mut slide_tiles = super::SlideTiles::default();
        painter
            .borrow_mut()
            .sync_slide_tiles(&gpu, tiles.as_ref(), &mut slide_tiles);
        if let Some(w) = workspace.workspace.as_mut() {
            w.select_slide_for_test(show_id, slide);
            w.slide_tiles = slide_tiles
                .source
                .map(|source| (source, slide_tiles.textures.clone()));
        }
        show(&mut workspace, &mut new_updates(), "slideshow-slides");
        // The slideshow editor: its slides in a column below the layers.
        let edited = phos_render::thread::EditTarget::Slide(show_id, slide);
        render
            .sender()
            .send(phos_render::thread::RenderMessage::Editor(Some(edited)))
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while render
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .is_none_or(|v| v.target != edited)
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(300));
        let view = render.editor.lock().unwrap().clone();
        assert!(
            view.as_ref().is_some_and(|v| v.target == edited),
            "the slide is drawn for the editor"
        );
        painter
            .borrow_mut()
            .sync_editor(&gpu, view.as_ref(), &mut editor);
        if let Some(w) = workspace.workspace.as_mut() {
            w.editor_canvas = editor.map(|e| (e.target, e.texture));
            w.edit_slide_for_test(show_id, slide, text_layer);
        }
        show(&mut workspace, &mut new_updates(), "slide-editor");
        render
            .sender()
            .send(phos_render::thread::RenderMessage::SlideThumbs(None))
            .unwrap();
        // A slide's layer selected keeps the Inspector open, showing it.
        assert!(
            workspace
                .workspace
                .as_ref()
                .is_some_and(|w| w.inspector_shown()),
            "the Inspector shows the slide's layer"
        );
        render
            .sender()
            .send(phos_render::thread::RenderMessage::Editor(None))
            .unwrap();
        if let Some(w) = workspace.workspace.as_mut() {
            w.select_source_for_test(show_id);
        }

        // Timers & Messages, with a running countdown, a stopwatch, a saved
        // message on air, and a timer element selected (its Text style).
        for json in [
            r#"{"type":"timer.create","name":"Walk-in","kind":{"type":"countdown","seconds":600}}"#,
            r#"{"type":"timer.create","name":"Sermon","kind":{"type":"stopwatch"}}"#,
            r#"{"type":"timer.create","name":"Doors","kind":{"type":"countdown_to","time":"10:00"},"overrun":true}"#,
            r#"{"type":"timer.start","timer":"Walk-in"}"#,
            r#"{"type":"message.create","name":"Wrap up","text":"Please wrap up: {Walk-in} left"}"#,
            r#"{"type":"message.create","name":"Car","text":"Car AB-12 is blocking the exit"}"#,
            r#"{"type":"message.show","message":"Wrap up"}"#,
        ] {
            let command: phos_core::Command = serde_json::from_str(json).unwrap();
            h.execute(command, phos_core::Origin::Ui).unwrap();
        }
        let walk_in = *h.snapshot().project.timers.keys().next().unwrap();
        let command: phos_core::Command = serde_json::from_value(serde_json::json!({
            "type":"source.create","name":"Walk-in timer","kind":{"type":"timer","timer":walk_in}}))
        .unwrap();
        let timer_source = h
            .execute(command, phos_core::Origin::Ui)
            .unwrap()
            .created
            .unwrap()
            .parse()
            .unwrap();
        if let Some(w) = workspace.workspace.as_mut() {
            w.select_source_for_test(timer_source);
            w.show_tab_for_test(crate::workspace::Tab::Timers);
        }
        show(&mut workspace, &mut new_updates(), "timers");
        // FB-30: a custom pattern shows Custom… and the pattern.
        let custom: phos_core::Command = serde_json::from_value(serde_json::json!({
            "type":"source.set_prop","source":timer_source.to_string(),"key":"format",
            "value":{"text":"'T-'mm:ss"}}))
        .unwrap();
        h.execute(custom, phos_core::Origin::Ui).unwrap();
        show(&mut workspace, &mut new_updates(), "timer-format-custom");
        // FB-55: a timer card opens the timer in the Inspector; Messages
        // has a tab of its own.
        if let Some(w) = workspace.workspace.as_mut() {
            w.select_timer_for_test(walk_in);
        }
        show(&mut workspace, &mut new_updates(), "timer-inspector");
        if let Some(w) = workspace.workspace.as_mut() {
            w.show_tab_for_test(crate::workspace::Tab::Messages);
        }
        show(&mut workspace, &mut new_updates(), "messages");

        // FB-29: a trimmed video that fades to black, 3:45 long, 18 s in.
        let clip: phos_core::Command = serde_json::from_value(serde_json::json!({
            "type":"source.create","name":"Announcements clip","kind":{"type":"video",
            "path":"/Videos/announcements.mov",
            "playback":{"in_ms":12000,"out_ms":180000,"end":"fade_black","end_fade_ms":2000}}}))
        .unwrap();
        let clip: phos_core::ids::SourceId = h
            .execute(clip, phos_core::Origin::Ui)
            .unwrap()
            .created
            .unwrap()
            .parse()
            .unwrap();
        let seek: phos_core::Command = serde_json::from_value(serde_json::json!({
            "type":"media.seek","source":clip.to_string(),"position_ms":18000}))
        .unwrap();
        h.execute(seek, phos_core::Origin::Ui).unwrap();
        if let Some(w) = workspace.workspace.as_mut() {
            w.video_status.insert(
                clip,
                crate::media::PlayStatus::Ready {
                    duration_ms: 225_000,
                },
            );
            w.select_source_for_test(clip);
        }
        show(&mut workspace, &mut new_updates(), "video-inspector");

        // FB-29: the video countdown's Inspector, with its Text style.
        let countdown: phos_core::Command = serde_json::from_value(serde_json::json!({
            "type":"source.create","name":"Clip countdown",
            "kind":{"type":"video_countdown","video":clip.to_string()}}))
        .unwrap();
        let countdown: phos_core::ids::SourceId = h
            .execute(countdown, phos_core::Origin::Ui)
            .unwrap()
            .created
            .unwrap()
            .parse()
            .unwrap();
        if let Some(w) = workspace.workspace.as_mut() {
            w.select_source_for_test(countdown);
        }
        show(&mut workspace, &mut new_updates(), "video-countdown");

        // FB-38: a text element with a URL and padding (own top padding,
        // so the sides show).
        let nursery: phos_core::ids::SourceId = h
            .execute(
                serde_json::from_value(serde_json::json!({"type":"source.create","name":"Nursery",
                    "kind":{"type":"text"},
                    "props":{"text":{"text":""},
                        "text_url":{"text":"http://nursery.local/api/now"},
                        "text_url_path":{"text":"number"},
                        "padding":{"number":40.0},"padding_top":{"number":24.0}}}))
                .unwrap(),
                phos_core::Origin::Ui,
            )
            .unwrap()
            .created
            .unwrap()
            .parse()
            .unwrap();
        if let Some(w) = workspace.workspace.as_mut() {
            w.select_source_for_test(nursery);
        }
        show(&mut workspace, &mut new_updates(), "text-url");
        // FB-52: a typeface of the family, underlined: the Font group's
        // Family, Typeface and quick toggles.
        for (key, value) in [
            ("font_family", serde_json::json!({"text":"Helvetica Neue"})),
            ("font_weight", serde_json::json!({"number":500.0})),
            ("underline", serde_json::json!({"bool":true})),
        ] {
            let command: phos_core::Command = serde_json::from_value(serde_json::json!({
                "type":"source.set_prop","source":nursery.to_string(),"key":key,"value":value}))
            .unwrap();
            h.execute(command, phos_core::Origin::Ui).unwrap();
        }
        show(&mut workspace, &mut new_updates(), "text-font");
        // FB-50: an image whose file is not at its path: the sign by its
        // file name.
        let old_logo = h
            .snapshot()
            .project
            .sources
            .values()
            .find(|s| s.name == "Old logo")
            .map(|s| s.id)
            .unwrap();
        if let Some(w) = workspace.workspace.as_mut() {
            w.select_source_for_test(old_logo);
        }
        show(&mut workspace, &mut new_updates(), "image-missing");
        // FB-53: View ▸ Scene Bar: one scene list left of the linked
        // screens, Transition All on top; Fill previews.
        if let Some(w) = workspace.workspace.as_mut() {
            w.clear_selection_for_test();
            w.prefs.scene_bar = true;
            w.prefs.previews_fill = true;
        }
        show(&mut workspace, &mut new_updates(), "scene-bar");
        if let Some(w) = workspace.workspace.as_mut() {
            w.prefs.scene_bar = false;
            w.prefs.previews_fill = false;
        }

        // Themes (FB-20): two themes, the logo with a Sermon file, the
        // Worship scene setting Sermon and starting the walk-in countdown.
        let sermon = h
            .execute(
                serde_json::from_str(r#"{"type":"theme.create","name":"Sermon"}"#).unwrap(),
                phos_core::Origin::Ui,
            )
            .unwrap()
            .created
            .unwrap();
        for command in [
            serde_json::json!({"type":"theme.create","name":"Easter"}),
            serde_json::json!({"type":"source.set_theme_file","source":"Logo","theme":"Sermon","path":logo}),
            serde_json::json!({"type":"scene.add_action","scene":"Worship",
                "action":{"type":"set_theme","theme":sermon}}),
            serde_json::json!({"type":"scene.add_action","scene":"Worship",
                "action":{"type":"timer","timer":walk_in,"op":"start"}}),
            serde_json::json!({"type":"theme.set","theme":"Sermon"}),
            // FB-25: the logo shows on Default and Easter only, so it is
            // hidden (and its layers greyed out) while Sermon is on air.
            serde_json::json!({"type":"source.set_themes","source":"Logo","themes":["Default","Easter"]}),
        ] {
            let command: phos_core::Command = serde_json::from_value(command).unwrap();
            h.execute(command, phos_core::Origin::Ui).unwrap();
        }
        let logo_source = h
            .snapshot()
            .project
            .sources
            .values()
            .find(|s| s.name == "Logo")
            .unwrap()
            .id;
        if let Some(w) = workspace.workspace.as_mut() {
            w.select_source_for_test(logo_source);
            w.show_tab_for_test(crate::workspace::Tab::Themes);
        }
        show(&mut workspace, &mut new_updates(), "themes");
        h.execute(
            serde_json::from_str(r#"{"type":"source.set_themes","source":"Logo"}"#).unwrap(),
            phos_core::Origin::Ui,
        )
        .unwrap();

        // Lyrics: a song (invented text) with an arrangement, its second
        // slide on air, a Next lyrics element selected.
        for json in [
            r#"{"type":"song.create","song":{"title":"Morning Light","authors":"Ann Writer","ccli":"1234567","sections":[
                {"label":"Verse 1","slides":["Morning light is on the hills\nbirds are singing in the trees","All the fields awake again\nand the river runs with ease"]},
                {"label":"Chorus","slides":["Sing a song of morning\nsing it loud and clear"]},
                {"label":"Verse 2","slides":["Evening comes and stars appear\nquiet settles on the land"]},
                {"label":"Bridge","slides":["Every day a new beginning"]}],
                "arrangements":[{"name":"Default","sections":["Verse 1","Chorus","Verse 2","Chorus","Bridge","Chorus"]}],
                "arrangement":"Default"}}"#,
            r#"{"type":"song.create","song":{"title":"Evening Hymn","authors":"Bob Maker","sections":[{"label":"Verse 1","slides":["The day is over"]}]}}"#,
            r#"{"type":"song.create","song":{"title":"Één Lied","sections":[{"label":"Couplet 1","slides":["Een nieuw lied"]}]}}"#,
            r#"{"type":"playlist.add_song","song":"Morning Light"}"#,
            r#"{"type":"playlist.add_song","song":"Evening Hymn"}"#,
            r#"{"type":"playlist.add_song","song":"Één Lied"}"#,
            r#"{"type":"playlist.next"}"#,
            r#"{"type":"lyrics.show_slide","position":1}"#,
            r#"{"type":"source.create","name":"Next lyrics","kind":{"type":"lyrics_next"}}"#,
        ] {
            let command: phos_core::Command = serde_json::from_str(json).unwrap();
            h.execute(command, phos_core::Origin::Ui).unwrap();
        }
        let next = h
            .snapshot()
            .project
            .sources
            .values()
            .find(|s| s.name == "Next lyrics")
            .unwrap()
            .id;
        if let Some(w) = workspace.workspace.as_mut() {
            w.select_source_for_test(next);
            w.show_tab_for_test(crate::workspace::Tab::Lyrics);
        }
        show(&mut workspace, &mut new_updates(), "lyrics");

        // Bible: a passage in the Statenvertaling, its second verse on air,
        // a Reference element selected.
        for json in [
            r#"{"type":"bible.select","reference":"Joh 3:14-18","translation":"SV"}"#,
            r#"{"type":"playlist.add_passage","reference":"Joh 3:14-18"}"#,
            r#"{"type":"playlist.add_passage","reference":"Ps 23"}"#,
            r#"{"type":"playlist.add_passage","reference":"1 Kor 13:4-7"}"#,
            r#"{"type":"playlist.next","list":"passages"}"#,
            r#"{"type":"bible.show_slide","position":2}"#,
            r#"{"type":"source.create","name":"Scripture","kind":{"type":"bible_reference"}}"#,
        ] {
            let command: phos_core::Command = serde_json::from_str(json).unwrap();
            h.execute(command, phos_core::Origin::Ui).unwrap();
        }
        let scripture = h
            .snapshot()
            .project
            .sources
            .values()
            .find(|s| s.name == "Scripture")
            .unwrap()
            .id;
        if let Some(w) = workspace.workspace.as_mut() {
            w.select_source_for_test(scripture);
            w.show_tab_for_test(crate::workspace::Tab::Bible);
        }
        show(&mut workspace, &mut new_updates(), "bible");
        // FB-13: + Passage and the gear's settings, then the Song Library.
        if let Some(w) = workspace.workspace.as_mut() {
            w.open_bible_windows_for_test("Ps 23");
        }
        show(&mut workspace, &mut new_updates(), "bible-windows");
        // FB-49: a sermon's references from Vertaling.
        if let Some(w) = workspace.workspace.as_mut() {
            w.close_bible_windows_for_test();
            w.open_sermon_import_for_test();
        }
        show(&mut workspace, &mut new_updates(), "import-vertaling");
        if let Some(w) = workspace.workspace.as_mut() {
            w.open_setlist_import_for_test();
            w.show_tab_for_test(crate::workspace::Tab::Lyrics);
        }
        show(&mut workspace, &mut new_updates(), "import-voordienst");
        if let Some(w) = workspace.workspace.as_mut() {
            w.close_imports_for_test();
        }
        if let Some(w) = workspace.workspace.as_mut() {
            w.open_song_library_for_test();
            w.show_tab_for_test(crate::workspace::Tab::Lyrics);
        }
        show(&mut workspace, &mut new_updates(), "song-library");
        if let Some(w) = workspace.workspace.as_mut() {
            w.close_song_library_for_test();
            w.edit_song_for_test(Some("Morning Light"));
        }
        show(&mut workspace, &mut new_updates(), "song-editor");
        if let Some(w) = workspace.workspace.as_mut() {
            w.edit_song_for_test(None);
        }
        // FB-69: cards whose text is cut off; the one shown lies over the
        // rows below it, and the grid scrolls for one in the last row.
        let long: Vec<String> = (1..=14)
            .map(|n| {
                let lines = if n % 3 == 1 { 9 } else { 2 };
                let text: Vec<String> = (1..=lines)
                    .map(|l| format!("Slide {n}, line {l}"))
                    .collect();
                text.join("\n")
            })
            .collect();
        for json in [
            serde_json::json!({"type":"song.create","song":{"title":"Long Lines",
                "sections":[{"label":"Verse 1","slides":long}]}}),
            serde_json::json!({"type":"lyrics.select_song","song":"Long Lines"}),
            serde_json::json!({"type":"lyrics.show_slide","position":0}),
        ] {
            let command: phos_core::Command = serde_json::from_value(json).unwrap();
            h.execute(command, phos_core::Origin::Ui).unwrap();
        }
        show(&mut workspace, &mut new_updates(), "lyrics-cut-off");
        h.execute(
            serde_json::from_str(r#"{"type":"lyrics.show_slide","position":12}"#).unwrap(),
            phos_core::Origin::Ui,
        )
        .unwrap();
        show(&mut workspace, &mut new_updates(), "lyrics-cut-off-last");
        drop(render);

        let mut about = ui::UiState {
            about_open: true,
            ..Default::default()
        };
        show(&mut about, &mut new_updates(), "about");
        assert!(about.about_open, "the About dialog closed on its own");

        let mut licences = ui::UiState {
            licences_open: true,
            ..Default::default()
        };
        show(&mut licences, &mut new_updates(), "licences");
        assert!(
            licences.licences_open,
            "the Licences dialog closed on its own"
        );

        // A screen's settings, with the details the header used to show.
        let led = h
            .snapshot()
            .project
            .screens
            .iter()
            .find(|s| s.name == "LED wall")
            .unwrap()
            .id;
        // An NDI output on air with two receivers watching (M7-04), and a
        // DeckLink connector playing the mode that fits the screen (M7-02).
        for command in [
            serde_json::json!({"type":"output.add","screen":"LED wall","target":{"type":"ndi"}}),
            serde_json::json!({"type":"output.add","screen":"LED wall","target":{
                "type":"decklink","device":"1234ABCD-0","name":"DeckLink 8K Pro (1)"}}),
            serde_json::json!({"type":"output.engage","screen":"LED wall"}),
            // L-03: a livestream on air for 12 minutes.
            serde_json::json!({"type":"output.add","screen":"LED wall","target":{
                "type":"stream","name":"YouTube","server":"rtmps://a.rtmps.youtube.com:443/live2"}}),
            serde_json::json!({"type":"stream.start"}),
        ] {
            let command: phos_core::Command = serde_json::from_value(command).unwrap();
            h.execute(command, phos_core::Origin::Ui).unwrap();
        }
        let ndi_output = h
            .snapshot()
            .outputs
            .bindings
            .iter()
            .find(|b| matches!(b.target, phos_core::outputs::OutputTarget::Ndi { .. }))
            .unwrap()
            .id;
        let decklink_output = h
            .snapshot()
            .outputs
            .bindings
            .iter()
            .find(|b| matches!(b.target, phos_core::outputs::OutputTarget::DeckLink { .. }))
            .unwrap()
            .id;
        let mode = |code: &str, name: &str, width, height, scale| phos_decklink_sys::DisplayMode {
            code: phos_decklink_sys::parse_fourcc(code).unwrap(),
            name: name.into(),
            width,
            height,
            duration: 1000,
            scale,
            progressive: true,
        };
        let modes = vec![
            mode("Hp25", "1080p25", 1920, 1080, 25000),
            mode("Hp50", "1080p50", 1920, 1080, 50000),
            mode("4k50", "2160p50", 3840, 2160, 50000),
        ];
        let connector = |n: usize, output: bool| phos_decklink_sys::Device {
            id: format!("1234ABCD-{n}"),
            name: format!("DeckLink 8K Pro ({})", n + 1),
            model: "DeckLink 8K Pro".into(),
            output_modes: if output { modes.clone() } else { Vec::new() },
            input_modes: modes.clone(),
            detects_input_format: true,
        };
        let stream_output = h
            .snapshot()
            .outputs
            .bindings
            .iter()
            .find(|b| matches!(b.target, phos_core::outputs::OutputTarget::Stream { .. }))
            .unwrap()
            .id;
        if let Some(w) = &mut workspace.workspace {
            w.stream_status.insert(
                stream_output,
                crate::stream_out::StreamOutStatus::Live {
                    since: std::time::Instant::now() - std::time::Duration::from_secs(754),
                    kbps: 6120,
                    dropped: None,
                },
            );
            w.ndi_installed = true;
            w.ndi_status.insert(
                ndi_output,
                crate::ndi_out::NdiOutStatus::Sending { watching: 2 },
            );
            w.devices = std::sync::Arc::new(crate::inputs::Devices {
                decklink: crate::decklink::Driver::Ready {
                    version: "14.2.1".into(),
                    devices: vec![connector(0, true), connector(1, true), connector(2, false)],
                },
                ..Default::default()
            });
            w.decklink_status.insert(
                decklink_output,
                crate::decklink::DeckLinkOutStatus::Playing {
                    mode: "2160p50".into(),
                    missed: 0,
                },
            );
            w.open_screen_settings_for_test(led);
        }
        show(&mut workspace, &mut new_updates(), "screen-settings");
        // L-03 (Samuel's feedback): the stream icon in the LED wall's header,
        // green with its popup open; then orange on a bad connection; then
        // the dot asking before it stops both.
        if let Some(w) = &mut workspace.workspace {
            w.open_stream_popup_for_test();
        }
        show(&mut workspace, &mut new_updates(), "stream-header");
        if let Some(w) = &mut workspace.workspace {
            w.stream_status.insert(
                stream_output,
                crate::stream_out::StreamOutStatus::Live {
                    since: std::time::Instant::now() - std::time::Duration::from_secs(754),
                    kbps: 2210,
                    dropped: Some(std::time::Instant::now()),
                },
            );
            w.open_stream_popup_for_test();
        }
        show(&mut workspace, &mut new_updates(), "stream-header-poor");
        if let Some(w) = &mut workspace.workspace {
            w.ask_stop_both_for_test();
        }
        show(&mut workspace, &mut new_updates(), "stream-stop-both");
        let streaming = &h.snapshot().live.streaming;
        assert!(
            streaming.contains(&stream_output),
            "showing the question stops nothing"
        );
        if let Some(w) = &mut workspace.workspace {
            w.stream_status.insert(
                stream_output,
                crate::stream_out::StreamOutStatus::Live {
                    since: std::time::Instant::now() - std::time::Duration::from_secs(754),
                    kbps: 6120,
                    dropped: None,
                },
            );
        }
        // A screen without outputs: the placeholder row (M7-09 follow-up).
        let stage = h
            .snapshot()
            .project
            .screens
            .iter()
            .find(|s| s.name == "Stage")
            .map(|s| s.id);
        if let (Some(w), Some(stage)) = (&mut workspace.workspace, stage) {
            w.open_screen_settings_for_test(stage);
        }
        show(
            &mut workspace,
            &mut new_updates(),
            "screen-settings-placeholder",
        );
        // A scene's + menu with its submenus (FB-28).
        if let Some(w) = &mut workspace.workspace {
            w.open_add_menu_for_test();
        }
        show(&mut workspace, &mut new_updates(), "add-menu");
        // Duplicate… with an element set to Copy (FB-14).
        if let Some(w) = &mut workspace.workspace {
            w.open_duplicate_for_test(&h.snapshot().project);
        }
        show(&mut workspace, &mut new_updates(), "duplicate-scene");
        // The Elements library (FB-15): a click selects an element, a
        // right-click opens its menu (Rename…, Duplicate, Used in, Delete).
        if let Some(w) = &mut workspace.workspace {
            w.close_duplicate_for_test();
            w.clear_selection_for_test();
            w.show_tab_for_test(crate::workspace::Tab::Elements);
        }
        let mut updates = new_updates();
        // FB-45: built-ins first, then A–Z.
        show(&mut workspace, &mut updates, "elements");
        if let Some(w) = &mut workspace.workspace {
            w.search_elements_for_test("logo");
        }
        show(&mut workspace, &mut updates, "elements-search");
        let logo_id = h
            .snapshot()
            .project
            .sources
            .values()
            .find(|s| s.name == "Logo")
            .unwrap()
            .id;
        let tile = ctx
            .read_response(egui::Id::unique(("element", logo_id)))
            .expect("the Logo tile is drawn")
            .rect
            .center();
        click(
            &mut workspace,
            &mut updates,
            tile,
            egui::PointerButton::Primary,
        );
        assert_eq!(
            workspace
                .workspace
                .as_ref()
                .and_then(crate::workspace::Workspace::selected_source_for_test),
            Some(logo_id),
            "a click selects the element"
        );
        click(
            &mut workspace,
            &mut updates,
            tile,
            egui::PointerButton::Secondary,
        );
        assert!(
            egui::Popup::is_any_open(&ctx),
            "a right-click opens the menu"
        );
        target.snapshot("element-menu");
        frame(
            &mut workspace,
            &mut updates,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            0.05,
        );
        // Live inputs (M7): a camera element with its device, its format
        // and how it is doing; an NDI input without the runtime.
        let made = h
            .execute(
                serde_json::from_value(serde_json::json!({"type":"source.create",
                    "name":"Studio camera","kind":{"type":"camera","device_uid":"cam-1",
                    "name":"Studio camera","format":{"width":1920,"height":1080,"fps":50.0},
                    "sound":true}}))
                .unwrap(),
                phos_core::Origin::Ui,
            )
            .unwrap();
        let camera: phos_core::ids::SourceId = made.created.unwrap().parse().unwrap();
        if let Some(w) = &mut workspace.workspace {
            let mode = |width, height, fps| phos_media::CaptureMode { width, height, fps };
            w.devices = std::sync::Arc::new(crate::inputs::Devices {
                cameras: vec![phos_media::CameraDevice {
                    uid: "cam-1".into(),
                    name: "Studio camera".into(),
                    modes: vec![
                        mode(1920, 1080, 50.0),
                        mode(1920, 1080, 25.0),
                        mode(1280, 720, 50.0),
                    ],
                }],
                windows: None,
                ndi_sources: None,
                sound_inputs: vec![
                    phos_platform_macos::audio::AudioDevice {
                        uid: "studio-audio".into(),
                        name: "Studio camera".into(),
                        channels: 2,
                    },
                    phos_platform_macos::audio::AudioDevice {
                        uid: "dvs".into(),
                        name: "Dante Virtual Soundcard".into(),
                        channels: 64,
                    },
                ],
                decklink: crate::decklink::Driver::default(),
            });
            w.input_status.insert(
                camera,
                crate::inputs::InputStatus::Live {
                    width: 1920,
                    height: 1080,
                },
            );
            w.select_source_for_test(camera);
        }
        show(&mut workspace, &mut new_updates(), "camera-inspector");

        // Live video (FB-21): an element without its input yet, and the
        // Elements tab showing only live video with LIVE badges.
        let made = h
            .execute(
                serde_json::from_value(serde_json::json!({"type":"source.create",
                    "name":"Live video","kind":{"type":"no_input"}}))
                .unwrap(),
                phos_core::Origin::Ui,
            )
            .unwrap();
        let live: phos_core::ids::SourceId = made.created.unwrap().parse().unwrap();
        if let Some(w) = &mut workspace.workspace {
            w.input_status
                .insert(live, crate::inputs::InputStatus::NoInput);
            w.search_elements_for_test("");
            w.select_source_for_test(live);
            w.filter_live_video_for_test();
            w.show_tab_for_test(crate::workspace::Tab::Elements);
        }
        show(&mut workspace, &mut new_updates(), "live-video");

        // Live sound (FB-41): channels 3–4 of a Dante Virtual Soundcard, at
        // -6 dB with 120 ms of delay, its meter moving.
        for json in [
            serde_json::json!({"type":"source.create","name":"Band (Dante)","kind":{
                "type":"live_sound","input":"dvs","name":"Dante Virtual Soundcard","channels":[2,3]}}),
            serde_json::json!({"type":"source.set_sound","source":"Band (Dante)","gain_db":-6,"delay_ms":120}),
        ] {
            h.execute(serde_json::from_value(json).unwrap(), phos_core::Origin::Ui)
                .unwrap();
        }
        let band = h
            .snapshot()
            .project
            .sources
            .values()
            .find(|s| s.name == "Band (Dante)")
            .unwrap()
            .id;
        if let Some(w) = &mut workspace.workspace {
            w.input_sound.insert(
                band,
                crate::inputs::SoundIn::Recording("Dante Virtual Soundcard".into()),
            );
            w.source_meters
                .feed(std::collections::HashMap::from([(band, [0.5, 0.3])]));
            w.select_source_for_test(band);
            w.show_tab_for_test(crate::workspace::Tab::Elements);
        }
        show(&mut workspace, &mut new_updates(), "live-sound");

        // Multi-select (FB-18): two scenes picked in the first column, and
        // three text elements sharing one style editor.
        let snap = h.snapshot();
        let texts: Vec<phos_core::ids::SourceId> = snap
            .project
            .sources
            .values()
            .filter(|s| s.name.starts_with("Element "))
            .take(3)
            .map(|s| s.id)
            .collect();
        let scenes: Vec<phos_core::ids::SceneId> = snap
            .project
            .scenes
            .iter()
            .skip(1)
            .take(2)
            .map(|s| s.id)
            .collect();
        if let Some(w) = &mut workspace.workspace {
            w.pick_for_test(snap.project.screens[0].id, scenes, texts);
        }
        show(&mut workspace, &mut new_updates(), "multi-select");

        // Sound (M7-08): the Audio tab with a strip per screen, one of them
        // with a sound output and a level on its meters.
        let snap = h.snapshot();
        let side = snap.project.screens[1].id;
        h.execute(
            serde_json::from_value(
                serde_json::json!({"type":"output.add","screen":"Side screen",
                "target":{"type":"audio_device","uid":"hall","name":"Hall speakers"}}),
            )
            .unwrap(),
            phos_core::Origin::Ui,
        )
        .unwrap();
        // L-02: a strip per element with sound beside them, one playing
        // and one muted.
        let mut sounding = snap
            .project
            .sources
            .values()
            .filter(|s| s.kind.plays_sound())
            .map(|s| s.id);
        let (playing, muted) = (sounding.next(), sounding.next());
        if let Some(muted) = muted {
            h.execute(
                phos_core::Command::SourceSetSound {
                    source: phos_core::command::Ref::from(muted),
                    gain_db: Some(-6.0),
                    muted: Some(true),
                    delay_ms: None,
                },
                phos_core::Origin::Ui,
            )
            .unwrap();
        }
        if let Some(w) = &mut workspace.workspace {
            w.meters.feed(std::collections::HashMap::from([
                (side, [0.5, 0.35]),
                (snap.project.screens[0].id, [0.9, 0.95]),
            ]));
            w.source_meters.feed(
                playing
                    .into_iter()
                    .chain(muted)
                    .map(|id| (id, [0.6, 0.45]))
                    .collect(),
            );
            w.show_tab_for_test(crate::workspace::Tab::Audio);
        }
        show(&mut workspace, &mut new_updates(), "audio");

        // FB-42, FB-60: a project from another Mac, its files missing here
        // (a row per file: name and folder, Replace…, Ignore); then
        // File → Replace File Paths….
        if let Some(w) = &mut workspace.workspace {
            let file = |path: &str| phos_core::paths::MissingPath {
                path: path.into(),
                folder: false,
            };
            w.show_missing_for_test(vec![
                file("/Users/samuel/Dropbox/Kerk/Media/Achtergronden/Kerst blauw met sterren en lichtjes 4K.mp4"),
                file("/Users/samuel/Dropbox/Kerk/Media/Achtergronden/Pasen.png"),
                phos_core::paths::MissingPath {
                    path: "/Users/samuel/Dropbox/Kerk/Media/Foto's gemeentedag".into(),
                    folder: true,
                },
                file("/Users/samuel/Dropbox/Kerk/Media/Weekly/mededelingen-week-51.mp4"),
                file("/Users/samuel/Pictures/Logos/logo.png"),
            ]);
        }
        show(&mut workspace, &mut new_updates(), "missing-files");
        if let Some(w) = &mut workspace.workspace {
            w.show_replace_paths_for_test(
                "/Users/samuel/Dropbox",
                "/Users/kerk/Library/CloudStorage/Dropbox",
            );
        }
        show(&mut workspace, &mut new_updates(), "replace-paths");

        // FB-60: Settings → Media lists the missing files ignored on this
        // Mac, each with Warn Again.
        if let Some(w) = &mut workspace.workspace {
            w.close_replace_paths_for_test();
            w.prefs.ignored_missing = [
                "/Users/samuel/Dropbox/Kerk/Media/Weekly/mededelingen-week-50.mp4",
                "/Users/samuel/Dropbox/Kerk/Media/Weekly/collecte-doel.png",
            ]
            .into_iter()
            .map(std::path::PathBuf::from)
            .collect();
        }
        workspace.settings_open = true;
        workspace.settings_tab = ui::SettingsTab::Media;
        show(&mut workspace, &mut new_updates(), "settings-media-ignored");
        workspace.settings_open = false;

        let mut settings = ui::UiState {
            settings_open: true,
            ..Default::default()
        };
        settings.api.addr = Some(std::net::SocketAddr::from(([0, 0, 0, 0], 7070)));
        let mut checked = new_updates();
        checked.settings.api.require_token = true;
        checked.settings.api.token = "5f0c2e9a8b7d4c13a6e1f0b2d3c4e5f6".into();
        checked.settings.media_folder =
            Some("/Users/kerk/Library/CloudStorage/Dropbox-Kerk/Media".into());
        checked.phase = Phase::UpToDate;
        checked.last_checked = std::time::Instant::now().checked_sub(Duration::from_secs(180));
        for (tab, name) in [
            (ui::SettingsTab::RemoteControl, "settings-remote"),
            (ui::SettingsTab::Media, "settings-media"),
            (ui::SettingsTab::Integrations, "settings-integrations"),
            (ui::SettingsTab::Updates, "settings-updates"),
            (ui::SettingsTab::Permissions, "settings-permissions"),
        ] {
            settings.settings_tab = tab;
            show(&mut settings, &mut checked, name);
            assert!(
                settings.settings_open,
                "the Settings dialog closed on its own"
            );
        }

        // Every state of the update dialog.
        let states: [(&str, Phase, Option<Release>, bool); 6] = [
            (
                "update-available",
                Phase::Available,
                Some(sample_release(false)),
                false,
            ),
            (
                "update-available-engaged",
                Phase::Available,
                Some(sample_release(true)),
                true,
            ),
            (
                "update-downloading",
                Phase::Downloading(Progress {
                    received: 2_100_000,
                    total: 5_300_000,
                }),
                Some(sample_release(false)),
                false,
            ),
            ("update-up-to-date", Phase::UpToDate, None, false),
            ("update-checking", Phase::Checking, None, false),
            (
                "update-failed",
                Phase::Failed("could not reach GitHub: timed out".into()),
                None,
                false,
            ),
        ];
        for (name, phase, offer, engaged) in states {
            let mut updates = new_updates();
            updates.dialog_open = true;
            updates.phase = phase;
            updates.offer = offer;
            let mut state = ui::UiState {
                outputs_engaged: engaged,
                ..Default::default()
            };
            show(&mut state, &mut updates, name);
            assert!(
                updates.dialog_open,
                "{name}: the update dialog closed on its own"
            );
        }

        // The update badge after an automatic check found something (FB-55:
        // on the start screen here; in the toolbar with a project open).
        let mut updates = new_updates();
        updates.phase = Phase::Available;
        updates.offer = Some(sample_release(false));
        show(&mut ui::UiState::default(), &mut updates, "update-badge");

        // FB-55: a notice is a toast at the bottom, not a status bar line.
        let mut state = ui::UiState {
            app_notice: Some((
                "The remote API could not start: port 7070 is in use".into(),
                std::time::Instant::now(),
            )),
            ..Default::default()
        };
        show(&mut state, &mut new_updates(), "toast");
    }
}
