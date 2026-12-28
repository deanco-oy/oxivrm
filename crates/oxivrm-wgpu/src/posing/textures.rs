//! For WebGL 2: numbers in textures instead of buffers.
//!
//! One texture of each avatar has all that moves its vertices, because shaders have a place for only one
//! more. It begins with the joints, three pixels for each and one unused. The rows after them say what
//! morphs do, one pixel for each vertex that has any: how far its position moves in the first layer, and
//! its normal in the second.

use std::ops::Range;

use wgpu::{BindGroupLayout, BindingType, ShaderStages, TextureFormat, TextureUsages, TextureView};

use super::{Data, Kind};
use crate::renderer::{group, layout};

/// Pixels in a row. The shaders for moved vertices know this number, others ask the texture.
/// Every device with WebGL 2 allows it.
const WIDTH: u32 = 2048;
const MOVES: TextureFormat = TextureFormat::Rgba32Uint;
/// Pixels.
const JOINT: u32 = 4;

/// The most bytes that one table can have.
pub(super) fn most(limits: &wgpu::Limits) -> u64 {
    let side = limits.max_texture_dimension_2d as u64;
    // For 4 bytes per pixel, and for 40 bytes per vertex, of which each may need a pixel for its morphs.
    4 * side * side.min(9 * WIDTH as u64)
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
            // These are in vertex buffers and in the texture of `for_moves`.
            Kind::Vertices | Kind::Joints => unreachable!(),
            Kind::Ranges | Kind::Deltas => (TextureFormat::R32Uint, 4),
            Kind::Weights => (TextureFormat::Rg32Float, 8),
        };
        let pixels = (size as u32).div_ceil(pixel).max(1);
        let side = device.limits().max_texture_dimension_2d;
        let width = if pixels.div_ceil(WIDTH) > side { side } else { WIDTH.min(pixels) };
        let usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
        Self::with(device, kind.label(), (width, pixels.div_ceil(width), 1), (format, pixel), usage)
    }

    /// For the joints, and for what morphs do.
    pub fn for_moves(device: &wgpu::Device, joints: usize, morphed: u32) -> Self {
        let height = rows(joints as u32 * JOINT) + morphed.div_ceil(WIDTH);
        let usage =
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
        Self::with(device, "oxivrm joints and morphs", (WIDTH, height, 2), (MOVES, 16), usage)
    }

    fn with(
        device: &wgpu::Device,
        label: &str,
        (width, height, layers): (u32, u32, u32),
        (format, pixel): (TextureFormat, u32),
        usage: TextureUsages,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: layers },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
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
        let size = self.texture.size();
        size.width as u64 * size.height as u64 * size.depth_or_array_layers as u64 * self.pixel as u64
    }
}

fn rows(pixels: u32) -> u32 {
    pixels.div_ceil(WIDTH).max(1)
}

/// What the passes that draw an avatar need for moving its vertices.
pub(super) struct Moved {
    /// Of the texture that `for_moves` made.
    layers: [TextureView; 2],
    pub group: wgpu::BindGroup,
    /// Where the pixels for morphs begin.
    pub first_row: u32,
    /// Those that change something now.
    pub now: Range<u32>,
    pub joint_mask: u32,
}

impl Moved {
    pub fn new(
        device: &wgpu::Device,
        pipeline: &Pipeline,
        joints: &Data,
        params: &wgpu::Buffer,
        morphed: u32,
    ) -> Self {
        let Data::Texture(Table { texture, view, .. }) = joints else { unreachable!() };
        let layers = [0, 1].map(|base_array_layer| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        });
        let resources = [
            wgpu::BindingResource::TextureView(view),
            wgpu::BindingResource::Sampler(&pipeline.nearest),
            params.as_entire_binding(),
        ];
        let first_row = texture.height() - morphed.div_ceil(WIDTH);
        Self {
            layers,
            group: group(device, &pipeline.drawn, &resources),
            first_row,
            now: 0..0,
            joint_mask: 0xffff,
        }
    }

    pub fn run(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        data: &wgpu::BindGroup,
    ) {
        if self.now.is_empty() {
            return;
        }
        let attachments = self.layers.each_ref().map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                // The joints must stay.
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("oxivrm morphs"),
            color_attachments: &attachments,
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, data, &[]);
        let (first, end) = (self.now.start / WIDTH, self.now.end.div_ceil(WIDTH));
        pass.set_scissor_rect(0, self.first_row + first, WIDTH, end - first);
        pass.draw(0..3, 0..1);
    }
}

#[derive(Clone)]
pub(super) struct Pipeline {
    pub morph: wgpu::RenderPipeline,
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
    let data = layout(device, ShaderStages::FRAGMENT, &[whole, whole, float, uniform]);
    let moves = texture(wgpu::TextureSampleType::Uint, wgpu::TextureViewDimension::D2Array);
    let nearest = BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering);
    let drawn = layout(device, ShaderStages::VERTEX_FRAGMENT, &[moves, nearest, uniform]);
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("pose_webgl.wgsl"),
        source: wgpu::ShaderSource::Wgsl(super::WEBGL_MORPHS.into()),
    });
    let target =
        Some(wgpu::ColorTargetState { format: MOVES, blend: None, write_mask: wgpu::ColorWrites::ALL });
    let morph = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("oxivrm morphs"),
        layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("oxivrm morphs"),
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
            entry_point: Some("morph_pixel"),
            compilation_options: Default::default(),
            targets: &[target.clone(), target],
        }),
        multiview_mask: None,
        cache: None,
    });
    (data, Pipeline { morph, drawn, nearest: device.create_sampler(&Default::default()) })
}
