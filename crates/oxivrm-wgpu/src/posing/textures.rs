//! For WebGL 2: numbers in textures instead of buffers.

use wgpu::{BindGroupLayout, BindingType, ShaderStages, TextureFormat, TextureUsages, TextureView};

use super::{Kind, shader};
use crate::renderer::{group, layout};

/// Pixels in a row. The shaders for moved vertices know this number, others ask the texture.
/// Every device with WebGL 2 allows it.
const WIDTH: u32 = 2048;
const MOVED: TextureFormat = TextureFormat::Rgba32Uint;

/// The most bytes that one table can have.
pub(super) fn most(limits: &wgpu::Limits) -> u64 {
    let side = limits.max_texture_dimension_2d as u64;
    // For 4 bytes per pixel, and for vertices, which need 40 bytes before and a pixel after.
    4 * side * side.min(10 * WIDTH as u64)
}

/// Numbers in rows of pixels.
pub(crate) struct Table {
    texture: wgpu::Texture,
    pub view: TextureView,
    /// Bytes.
    pixel: u32,
}

impl Table {
    pub fn new(device: &wgpu::Device, kind: Kind, size: usize) -> Self {
        let (format, pixel) = match kind {
            Kind::Vertices => (TextureFormat::Rg32Uint, 8),
            Kind::Joints => (TextureFormat::Rgba32Float, 16),
            Kind::Ranges | Kind::Deltas => (TextureFormat::R32Uint, 4),
            Kind::Weights => (TextureFormat::Rg32Float, 8),
        };
        let pixels = (size as u32).div_ceil(pixel).max(1);
        let side = device.limits().max_texture_dimension_2d;
        let width = if pixels.div_ceil(WIDTH) > side { side } else { WIDTH.min(pixels) };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(kind.label()),
            size: wgpu::Extent3d { width, height: pixels.div_ceil(width), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
            #[cfg(not(oxivrm_wgpu30))]
            texture_binding_view_dimension: None,
        });
        Self { view: texture.create_view(&Default::default()), texture, pixel }
    }

    pub fn write(&self, queue: &wgpu::Queue, bytes: &[u8]) {
        let width = self.texture.width();
        let row = (width * self.pixel) as usize;
        let (rows, rest) = bytes.split_at(bytes.len() / row * row);
        let full = (rows.len() / row) as u32;
        for (bytes, y, width, height) in
            [(rows, 0, width, full), (rest, full, rest.len() as u32 / self.pixel, 1)]
        {
            if bytes.is_empty() {
                continue;
            }
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * self.pixel),
                    rows_per_image: None,
                },
                wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            );
        }
    }

    pub fn bytes(&self) -> u64 {
        self.texture.width() as u64 * self.texture.height() as u64 * self.pixel as u64
    }
}

/// Moved vertices, one per pixel: the place and the normal in the first layer, the rest in the
/// second.
pub(super) struct Moved {
    layers: [TextureView; 2],
    pub group: wgpu::BindGroup,
    pub bytes: u64,
}

impl Moved {
    pub fn new(device: &wgpu::Device, pipeline: &Pipeline, count: u32) -> Self {
        let height = count.div_ceil(WIDTH).max(1);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("oxivrm posed vertices"),
            size: wgpu::Extent3d { width: WIDTH, height, depth_or_array_layers: 2 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: MOVED,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            #[cfg(not(oxivrm_wgpu30))]
            texture_binding_view_dimension: None,
        });
        let layers = [0, 1].map(|base_array_layer| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        });
        let both = texture.create_view(&Default::default());
        Self {
            layers,
            group: group(
                device,
                &pipeline.drawn,
                &[
                    wgpu::BindingResource::TextureView(&both),
                    wgpu::BindingResource::Sampler(&pipeline.nearest),
                ],
            ),
            bytes: WIDTH as u64 * height as u64 * 32,
        }
    }

    pub fn run(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        data: &wgpu::BindGroup,
        count: u32,
    ) {
        let attachments = self.layers.each_ref().map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                // Everything that is drawn later gets overwritten.
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("oxivrm pose"),
            color_attachments: &attachments,
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, data, &[]);
        pass.set_scissor_rect(0, 0, WIDTH, count.div_ceil(WIDTH));
        pass.draw(0..3, 0..1);
    }
}

#[derive(Clone)]
pub(super) struct Pipeline {
    pub pose: wgpu::RenderPipeline,
    /// For drawing with the result.
    pub drawn: BindGroupLayout,
    nearest: wgpu::Sampler,
}

pub(super) fn pipeline(device: &wgpu::Device) -> (BindGroupLayout, Pipeline) {
    let texture = |sample_type, view_dimension| BindingType::Texture {
        sample_type,
        view_dimension,
        multisampled: false,
    };
    let flat = |sample_type| texture(sample_type, wgpu::TextureViewDimension::D2);
    let whole = flat(wgpu::TextureSampleType::Uint);
    let float = flat(wgpu::TextureSampleType::Float { filterable: false });
    let uniform = BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    let data = layout(device, ShaderStages::FRAGMENT, &[whole, float, whole, whole, float, uniform]);
    let moved = texture(wgpu::TextureSampleType::Uint, wgpu::TextureViewDimension::D2Array);
    let nearest = BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering);
    let drawn = layout(device, ShaderStages::VERTEX_FRAGMENT, &[moved, nearest]);
    let shader = shader(
        device,
        "pose.wgsl",
        include_str!("../shaders/pose.wgsl"),
        include_str!("../shaders/pose_webgl.wgsl"),
    );
    let target =
        Some(wgpu::ColorTargetState { format: MOVED, blend: None, write_mask: wgpu::ColorWrites::ALL });
    let pose = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("oxivrm pose"),
        layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("oxivrm pose"),
            bind_group_layouts: &[Some(&data)],
            immediate_size: 0,
        })),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("screen"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("pose_pixel"),
            compilation_options: Default::default(),
            targets: &[target.clone(), target],
        }),
        multiview_mask: None,
        cache: None,
    });
    (data, Pipeline { pose, drawn, nearest: device.create_sampler(&Default::default()) })
}
