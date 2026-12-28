//! Shadows that objects of another engine cast on avatars, for [`Renderer::render_apart`].

use super::*;

/// What the main light sees of an engine's objects, for [`Renderer::set_apart_objects`].
#[derive(Clone, Copy)]
pub struct ApartObjects<'a> {
    /// A depth texture with one sample per pixel, without the avatars. It must be cleared to the
    /// depth that is farthest from the light.
    pub depth: &'a TextureView,
    /// From the world to places in the texture, without a perspective and along
    /// [`Lighting::direction`]: x and y from 0 at its first pixel to 1, and z as the texture has it.
    /// It decides how far shadows begin behind the objects, so move z away from the light a little.
    pub matrix: Mat4,
}

pub(super) struct Objects {
    pipeline: RenderPipeline,
    layout: BindGroupLayout,
    /// For the map around the closest avatars, and for that around all.
    buffers: [wgpu::Buffer; 2],
    shown: Option<Shown>,
}

struct Shown {
    depth: TextureView,
    groups: [wgpu::BindGroup; 2],
    matrix: Mat4,
}

impl Objects {
    fn new(device: &wgpu::Device) -> Self {
        let uniform = BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let depth = BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let layout = layout(device, ShaderStages::FRAGMENT, &[uniform, depth]);
        let shader = device.create_shader_module(wgpu::include_wgsl!("../shaders/objects.wgsl"));
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("oxivrm objects"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("oxivrm objects"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("screen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: SHADOW,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("objects_depth"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            multiview_mask: None,
            cache: None,
        });
        let buffers = [(); 2].map(|_| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("oxivrm objects"),
                size: size_of::<Mat4>() as u64,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        Self { pipeline, layout, buffers, shown: None }
    }

    pub fn are_there(&self) -> bool {
        self.shown.is_some()
    }

    /// Prepares the maps that look at `views`.
    pub fn write(&self, queue: &wgpu::Queue, views: [Option<Mat4>; 2]) {
        let Some(shown) = &self.shown else { return };
        for (buffer, view_proj) in self.buffers.iter().zip(views) {
            if let Some(view_proj) = view_proj {
                queue.write_buffer(buffer, 0, bytes_of(&(shown.matrix * view_proj.inverse())));
            }
        }
    }

    /// Draws them into an empty shadow map. `map` is the place in `views` before.
    pub fn draw(&self, pass: &mut wgpu::RenderPass, map: usize) {
        if let Some(shown) = &self.shown {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &shown.groups[map], &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

impl Renderer {
    /// Lets objects of the engine shade avatars in [`Renderer::render_apart`], until `None` takes them
    /// away. Set them again when they or the light have moved. What this needs is only made with the
    /// first ones.
    ///
    /// [`ApartShadow::depth`] then contains them too. An engine that draws it into a map in which its
    /// objects already are should leave out what is as far away as in [`ApartObjects::depth`].
    pub fn set_apart_objects(&mut self, device: &wgpu::Device, objects: Option<ApartObjects>) {
        let Some(ApartObjects { depth, matrix }) = objects else {
            if let Some(objects) = &mut self.objects {
                objects.shown = None;
            }
            return;
        };
        let objects = self.objects.get_or_insert_with(|| Objects::new(device));
        if let Some(shown) = objects.shown.as_mut().filter(|shown| shown.depth == *depth) {
            shown.matrix = matrix;
            return;
        }
        let groups = objects.buffers.each_ref().map(|buffer| {
            let resources = [buffer.as_entire_binding(), BindingResource::TextureView(depth)];
            group(device, &objects.layout, &resources)
        });
        objects.shown = Some(Shown { depth: depth.clone(), groups, matrix });
    }
}
