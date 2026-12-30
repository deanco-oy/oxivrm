//! Lines in the world, for looking at what is usually invisible.

use oxivrm::Line;

use super::*;

/// Three times three numbers.
const SIZE: u64 = 36;

pub(super) struct Lines {
    /// Where nothing stands in front of them.
    front: RenderPipeline,
    /// Everywhere, as faint as the blend constant says.
    behind: RenderPipeline,
    buffer: wgpu::Buffer,
    _memory: Memory,
    count: u32,
    /// From 0 to 1.
    strength: f32,
}

impl Lines {
    fn new(device: &wgpu::Device, renderer: &Renderer) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("../shaders/lines.wgsl"));
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("oxivrm lines"),
            bind_group_layouts: &[Some(&renderer.frame_layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3];
        let faint = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::OneMinusConstant,
            operation: wgpu::BlendOperation::Add,
        };
        let make = |depth_compare, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("oxivrm lines"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("line_vertex"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: SIZE,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &attributes,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(depth_compare),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: renderer.samples, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("line_fragment"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: renderer.makes.color,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let buffer = room_for(device, 0);
        Self {
            _memory: renderer.keeper.keep([Owned::from(&buffer)]),
            buffer,
            front: make(CompareFunction::GreaterEqual, None),
            behind: make(CompareFunction::Always, Some(wgpu::BlendState { color: faint, alpha: faint })),
            count: 0,
            strength: 0.0,
        }
    }

    /// Expects the frame in group 0.
    pub fn draw(&self, pass: &mut wgpu::RenderPass) {
        if self.count == 0 {
            return;
        }
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        if self.strength > 0.0 {
            pass.set_pipeline(&self.behind);
            let share = f64::from(self.strength);
            pass.set_blend_constant(wgpu::Color { r: share, g: share, b: share, a: share });
            pass.draw(0..4, 0..self.count);
        }
        if self.strength < 1.0 {
            pass.set_pipeline(&self.front);
            pass.draw(0..4, 0..self.count);
        }
    }
}

fn room_for(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("oxivrm lines"),
        size: count.next_power_of_two().max(256) as u64 * SIZE,
        usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Renderer {
    /// Draws these lines into every picture from now on, such as what
    /// [`oxivrm::PhysicsView`] shows. They are about 1.5 pixels wide at any distance.
    ///
    /// `behind` is how visible they are where something stands in front of them: 0 hides them
    /// there, 1 draws them on top of everything, and 0.3 makes them faint. Call it again when
    /// the lines move. No lines cost nothing.
    pub fn set_lines(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, lines: &[Line], behind: f32) {
        if lines.is_empty() {
            // Keeps the pipelines, for switching the lines on and off.
            self.lines.iter_mut().for_each(|all| all.count = 0);
            return;
        }
        let mut all = self.lines.take().unwrap_or_else(|| Lines::new(device, self));
        if all.buffer.size() < lines.len() as u64 * SIZE {
            all.buffer = room_for(device, lines.len());
            all._memory = self.keeper.keep([Owned::from(&all.buffer)]);
        }
        let numbers: Vec<[[f32; 3]; 3]> =
            lines.iter().map(|line| [line.from.into(), line.to.into(), line.color]).collect();
        queue.write_buffer(&all.buffer, 0, cast_slice(&numbers));
        (all.count, all.strength) = (lines.len() as u32, behind.clamp(0.0, 1.0));
        self.lines = Some(all);
    }
}
