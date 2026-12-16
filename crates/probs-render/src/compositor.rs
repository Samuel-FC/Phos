//! The compositor: draws layers (textured, rotated quads with crop, opacity
//! and blend mode) onto a canvas texture (M2-01).
//!
//! It works in linear light: textures are sRGB with straight alpha, and
//! canvases are `Rgba8UnormSrgb`, so blending happens on linear values.

use std::collections::HashMap;

use wgpu::util::DeviceExt as _;

/// The format of every canvas texture.
pub const CANVAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// The same bytes, read without sRGB decoding (see [`Compositor::gamma_view`]).
pub const GAMMA_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// How a layer combines with what is below it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Blend {
    #[default]
    Normal,
    Add,
    Multiply,
    Screen,
}

/// A texture owned by the compositor. Ids are never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TexId(u64);

impl TexId {
    pub fn raw(self) -> u64 {
        self.0
    }
}

/// What a layer shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Content {
    /// A flat colour: the tint.
    Solid,
    /// A texture, multiplied by the tint.
    Texture(TexId),
}

/// One quad to draw, in canvas pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    pub content: Content,
    /// x, y, width, height.
    pub rect: [f32; 4],
    /// Clockwise, in degrees, around the centre.
    pub rotation: f32,
    /// u0, v0, u1, v1: the part of the texture shown.
    pub uv: [f32; 4],
    /// Linear RGBA, straight alpha.
    pub tint: [f32; 4],
    pub opacity: f32,
    pub blend: Blend,
    /// The texture holds premultiplied colour (a canvas drawn by the
    /// compositor, such as a designed slide), not straight alpha.
    pub premultiplied: bool,
}

impl Layer {
    pub fn solid(rect: [f32; 4], srgba: [u8; 4]) -> Self {
        Self {
            content: Content::Solid,
            rect,
            rotation: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: linear(srgba),
            opacity: 1.0,
            blend: Blend::Normal,
            premultiplied: false,
        }
    }

    pub fn texture(id: TexId, rect: [f32; 4]) -> Self {
        Self {
            content: Content::Texture(id),
            tint: [1.0; 4],
            ..Self::solid(rect, [255; 4])
        }
    }
}

/// sRGB bytes to linear floats (alpha stays linear).
pub fn linear(srgba: [u8; 4]) -> [f32; 4] {
    let decode = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    [
        decode(srgba[0]),
        decode(srgba[1]),
        decode(srgba[2]),
        f32::from(srgba[3]) / 255.0,
    ]
}

struct Texture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
}

pub struct Compositor {
    device: wgpu::Device,
    queue: wgpu::Queue,
    uniform_layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    sampler: wgpu::Sampler,
    pipelines: HashMap<(wgpu::TextureFormat, Blend), wgpu::RenderPipeline>,
    mip_layout: wgpu::BindGroupLayout,
    mip_pipeline: wgpu::RenderPipeline,
    textures: HashMap<TexId, Texture>,
    white: TexId,
    next_id: u64,
}

/// Uniform stride: dynamic offsets must be 256-byte aligned.
const STRIDE: u64 = 256;
const LAYER_BYTES: usize = 80;

impl Compositor {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("probs layer uniforms"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(LAYER_BYTES as u64),
                },
                count: None,
            }],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("probs layer texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("probs layer pipeline"),
            bind_group_layouts: &[Some(&uniform_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("probs layer shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("layer.wgsl").into()),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("probs layer sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let mip_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("probs mip source"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let mip_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("probs mip shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("mip.wgsl").into()),
        });
        let mip_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("probs mip"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("probs mip"),
                    bind_group_layouts: &[Some(&mip_layout)],
                    immediate_size: 0,
                }),
            ),
            vertex: wgpu::VertexState {
                module: &mip_shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &mip_shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: CANVAS_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let mut compositor = Self {
            device: device.clone(),
            queue: queue.clone(),
            uniform_layout,
            texture_layout,
            pipeline_layout,
            shader,
            sampler,
            pipelines: HashMap::new(),
            mip_layout,
            mip_pipeline,
            textures: HashMap::new(),
            white: TexId(0),
            next_id: 1,
        };
        compositor.white = compositor.texture_from_rgba(1, 1, &[255, 255, 255, 255]);
        compositor
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    fn insert(&mut self, texture: wgpu::Texture) -> TexId {
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("probs layer texture"),
            layout: &self.texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        let id = TexId(self.next_id);
        self.next_id += 1;
        self.textures.insert(
            id,
            Texture {
                texture,
                view,
                bind_group,
            },
        );
        id
    }

    /// A texture from sRGB RGBA bytes with straight alpha.
    pub fn texture_from_rgba(&mut self, width: u32, height: u32, rgba: &[u8]) -> TexId {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("probs image"),
            size: extent(width, height),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: CANVAS_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.write(&texture, width, height, rgba);
        self.insert(texture)
    }

    /// A texture for an image (sRGB RGBA, straight alpha) with mipmaps, so
    /// it stays smooth when drawn smaller than its pixel size.
    pub fn image_from_rgba(&mut self, width: u32, height: u32, rgba: &[u8]) -> TexId {
        let levels = 32 - width.max(height).max(1).leading_zeros();
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("probs image (mipmapped)"),
            size: extent(width, height),
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: CANVAS_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        self.write(&texture, width, height, rgba);
        self.generate_mips(&texture);
        self.insert(texture)
    }

    /// Replaces an image's pixels (see [`Self::image_from_rgba`]).
    pub fn update_image(&mut self, id: TexId, width: u32, height: u32, rgba: &[u8]) -> TexId {
        match self.textures.get(&id) {
            Some(t)
                if t.texture.width() == width
                    && t.texture.height() == height
                    && t.texture.mip_level_count() > 1 =>
            {
                let texture = t.texture.clone();
                self.write(&texture, width, height, rgba);
                self.generate_mips(&texture);
                id
            }
            _ => {
                self.remove(id);
                self.image_from_rgba(width, height, rgba)
            }
        }
    }

    fn generate_mips(&self, texture: &wgpu::Texture) {
        let levels = texture.mip_level_count();
        if levels < 2 {
            return;
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("probs mips"),
            });
        let level_view = |level: u32| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("probs mip level"),
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        for level in 1..levels {
            let source = level_view(level - 1);
            let target = level_view(level);
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("probs mip source"),
                layout: &self.mip_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&source),
                }],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("probs mip"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.mip_pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
    }

    /// Replaces a texture's pixels; recreates it when the size changed.
    pub fn update_rgba(&mut self, id: TexId, width: u32, height: u32, rgba: &[u8]) -> TexId {
        match self.textures.get(&id) {
            Some(t) if t.texture.width() == width && t.texture.height() == height => {
                let texture = t.texture.clone();
                self.write(&texture, width, height, rgba);
                id
            }
            _ => {
                self.remove(id);
                self.texture_from_rgba(width, height, rgba)
            }
        }
    }

    /// A texture for video frames (sRGB BGRA rows, as VideoToolbox decodes
    /// them). Frames replace each other, so there are no mipmaps.
    pub fn video_from_bgra(&mut self, width: u32, height: u32, bgra: &[u8]) -> TexId {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("probs video"),
            size: extent(width, height),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.write(&texture, width, height, bgra);
        self.insert(texture)
    }

    /// Shows the next frame of a video (see [`Self::video_from_bgra`]).
    pub fn update_video(&mut self, id: TexId, width: u32, height: u32, bgra: &[u8]) -> TexId {
        match self.textures.get(&id) {
            Some(t) if t.texture.width() == width && t.texture.height() == height => {
                let texture = t.texture.clone();
                self.write(&texture, width, height, bgra);
                id
            }
            _ => {
                self.remove(id);
                self.video_from_bgra(width, height, bgra)
            }
        }
    }

    fn write(&self, texture: &wgpu::Texture, width: u32, height: u32, rgba: &[u8]) {
        let expected = (width as usize) * (height as usize) * 4;
        if rgba.len() < expected {
            return;
        }
        self.queue.write_texture(
            texture.as_image_copy(),
            &rgba[..expected],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * width),
                rows_per_image: Some(height),
            },
            extent(width, height),
        );
    }

    /// A texture the compositor can draw into (a canvas or a scene buffer).
    pub fn render_target(&mut self, width: u32, height: u32) -> TexId {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("probs canvas"),
            size: extent(width, height),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: CANVAS_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[GAMMA_FORMAT],
        });
        self.insert(texture)
    }

    pub fn remove(&mut self, id: TexId) {
        if id != self.white
            && let Some(t) = self.textures.remove(&id)
        {
            t.texture.destroy();
        }
    }

    /// Forgets a texture that another thread may still draw, such as a
    /// render target the UI shows as a monitor or in the canvas editor.
    /// Unlike [`Self::remove`] it does not destroy the texture: wgpu frees
    /// it once the last bind group and submission using it are gone. The
    /// UI can submit a frame that samples it after the render thread has
    /// moved on, and a destroyed texture in a submission is a validation
    /// error, which panics (the crash when closing the canvas editor).
    pub fn release(&mut self, id: TexId) {
        if id != self.white {
            self.textures.remove(&id);
        }
    }

    pub fn size(&self, id: TexId) -> Option<[u32; 2]> {
        self.textures
            .get(&id)
            .map(|t| [t.texture.width(), t.texture.height()])
    }

    pub fn view(&self, id: TexId) -> Option<&wgpu::TextureView> {
        self.textures.get(&id).map(|t| &t.view)
    }

    /// A view of a render target that reads the stored sRGB bytes as they
    /// are, without decoding to linear: for painters that expect
    /// gamma-encoded textures, such as egui.
    pub fn gamma_view(&self, id: TexId) -> Option<wgpu::TextureView> {
        let t = self.textures.get(&id)?;
        if !t
            .texture
            .usage()
            .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
        {
            return None;
        }
        Some(t.texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("probs canvas (gamma)"),
            format: Some(GAMMA_FORMAT),
            ..Default::default()
        }))
    }

    pub fn texture(&self, id: TexId) -> Option<&wgpu::Texture> {
        self.textures.get(&id).map(|t| &t.texture)
    }

    /// Draws `layers` (bottom first) into one of our render targets, cleared
    /// to `clear` (linear RGBA, premultiplied).
    pub fn draw_into(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: TexId,
        clear: [f32; 4],
        layers: &[Layer],
    ) {
        let Some(t) = self.textures.get(&target) else {
            return;
        };
        let view = t.view.clone();
        let size = [t.texture.width(), t.texture.height()];
        self.draw(encoder, &view, CANVAS_FORMAT, size, Some(clear), layers);
    }

    /// Draws `layers` into any view. `canvas` is the coordinate space of the
    /// layers; it is stretched over the whole view.
    pub fn draw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        canvas: [u32; 2],
        clear: Option<[f32; 4]>,
        layers: &[Layer],
    ) {
        // Pipelines first: they need `&mut self`.
        for layer in layers {
            self.pipeline(format, layer.blend);
        }
        let mut uniforms = vec![0u8; (STRIDE as usize) * layers.len().max(1)];
        for (i, layer) in layers.iter().enumerate() {
            let start = i * STRIDE as usize;
            let rotation = layer.rotation.to_radians();
            let values = [
                layer.rect[0],
                layer.rect[1],
                layer.rect[2],
                layer.rect[3],
                layer.uv[0],
                layer.uv[1],
                layer.uv[2],
                layer.uv[3],
                layer.tint[0],
                layer.tint[1],
                layer.tint[2],
                layer.tint[3],
                canvas[0] as f32,
                canvas[1] as f32,
                rotation,
                layer.opacity.clamp(0.0, 1.0),
                if layer.premultiplied { 1.0 } else { 0.0 },
                0.0,
                0.0,
                0.0,
            ];
            for (j, v) in values.iter().enumerate() {
                uniforms[start + j * 4..start + j * 4 + 4].copy_from_slice(&v.to_ne_bytes());
            }
        }
        let buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("probs layers"),
                contents: &uniforms,
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let uniform_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("probs layers"),
            layout: &self.uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(LAYER_BYTES as u64),
                }),
            }],
        });

        let [r, g, b, a] = clear.unwrap_or([0.0; 4]);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("probs compositor"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: match clear {
                        Some(_) => wgpu::LoadOp::Clear(wgpu::Color {
                            r: f64::from(r),
                            g: f64::from(g),
                            b: f64::from(b),
                            a: f64::from(a),
                        }),
                        None => wgpu::LoadOp::Load,
                    },
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        for (i, layer) in layers.iter().enumerate() {
            let texture = match layer.content {
                Content::Solid => self.white,
                Content::Texture(id) => id,
            };
            let (Some(pipeline), Some(t)) = (
                self.pipelines.get(&(format, layer.blend)),
                self.textures.get(&texture),
            ) else {
                continue;
            };
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &uniform_group, &[(i as u64 * STRIDE) as u32]);
            pass.set_bind_group(1, &t.bind_group, &[]);
            pass.draw(0..6, 0..1);
        }
    }

    fn pipeline(&mut self, format: wgpu::TextureFormat, blend: Blend) {
        if self.pipelines.contains_key(&(format, blend)) {
            return;
        }
        use wgpu::{BlendComponent as C, BlendFactor as F, BlendOperation as O};
        let over_alpha = C {
            src_factor: F::One,
            dst_factor: F::OneMinusSrcAlpha,
            operation: O::Add,
        };
        let color = match blend {
            Blend::Normal => over_alpha,
            Blend::Add => C {
                src_factor: F::One,
                dst_factor: F::One,
                operation: O::Add,
            },
            Blend::Multiply => C {
                src_factor: F::Dst,
                dst_factor: F::OneMinusSrcAlpha,
                operation: O::Add,
            },
            Blend::Screen => C {
                src_factor: F::One,
                dst_factor: F::OneMinusSrc,
                operation: O::Add,
            },
        };
        let alpha = if blend == Blend::Add {
            C {
                src_factor: F::One,
                dst_factor: F::One,
                operation: O::Add,
            }
        } else {
            over_alpha
        };
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("probs layer"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_main"),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState { color, alpha }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                multiview_mask: None,
                cache: None,
            });
        self.pipelines.insert((format, blend), pipeline);
    }

    /// Reads a render target back as sRGB RGBA bytes (tests and thumbnails).
    pub fn read_rgba(&self, id: TexId) -> Option<Vec<u8>> {
        let t = self.textures.get(&id)?;
        let [width, height] = [t.texture.width(), t.texture.height()];
        let unpadded = width * 4;
        let padded = unpadded.div_ceil(256) * 256;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("probs readback"),
            size: u64::from(padded * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            t.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: None,
                },
            },
            extent(width, height),
        );
        self.queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        rx.recv().ok()?.ok()?;
        let data = buffer.get_mapped_range(..).ok()?;
        let mut out = Vec::with_capacity((unpadded * height) as usize);
        for row in 0..height as usize {
            let start = row * padded as usize;
            out.extend_from_slice(&data[start..start + unpadded as usize]);
        }
        Some(out)
    }
}

fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: width.max(1),
        height: height.max(1),
        depth_or_array_layers: 1,
    }
}
