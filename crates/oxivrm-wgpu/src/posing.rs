//! Moves the vertices of avatars.
//!
//! A compute shader does this once per frame, and every pass that draws an avatar reads the result.
//! WebGL 2 has neither compute shaders nor buffers that they could write. There every pass moves the
//! vertices that it draws, with bones from a texture. Only morphs have a step of their own: a fragment
//! shader writes how far they move each vertex into the same texture, and only after they changed.

#[cfg(feature = "webgl")]
mod textures;

use std::{borrow::Cow, sync::Arc};

use bytemuck::cast_slice;
use glam::Mat4;
use wgpu::{BindGroupLayout, BindingResource, BufferUsages, ShaderStages, util::DeviceExt};

use crate::{
    lazy::Lazy,
    renderer::{group, layout},
};

/// Bytes per vertex in a buffer of moved vertices.
pub(crate) const POSED_SIZE: u64 = 20;

/// The shader that moves all vertices.
const POSE: &str = concat!(
    include_str!("shaders/pose.wgsl"),
    "\n",
    include_str!("shaders/normals.wgsl"),
    "\n",
    include_str!("shaders/morphs.wgsl"),
);

/// The one that finds out what morphs do, for WebGL.
#[cfg(feature = "webgl")]
const WEBGL_MORPHS: &str =
    concat!(include_str!("shaders/pose_webgl.wgsl"), "\n", include_str!("shaders/morphs.wgsl"));

/// Draws avatars.
pub(crate) const AVATAR: &str = concat!(
    include_str!("shaders/avatar.wgsl"),
    include_str!("shaders/film.wgsl"),
    include_str!("shaders/usual.wgsl")
);

/// The same without what shaders of an app do in another way.
#[cfg(feature = "shaders")]
pub(crate) const AVATAR_BASE: &str =
    AVATAR.split_at(AVATAR.len() - include_str!("shaders/usual.wgsl").len()).0;

/// What takes the place of the marked parts of avatar.wgsl on WebGL.
pub(crate) const WEBGL_AVATAR: &str =
    concat!(include_str!("shaders/normals.wgsl"), "\n", include_str!("shaders/avatar_webgl.wgsl"));

/// Whether this device can only read numbers from textures.
pub(crate) fn needs_textures(device: &wgpu::Device) -> bool {
    cfg!(feature = "webgl") && device.limits().max_storage_buffers_per_shader_stage == 0
}

/// Makes a shader. Without storage buffers, `other` takes the place of its parts between the
/// lines "// not on WebGL {" and "// }".
pub(crate) fn shader(
    device: &wgpu::Device,
    label: &str,
    source: &'static str,
    other: &str,
) -> wgpu::ShaderModule {
    let source = for_device(device, source, other);
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(Cow::Owned(source)),
    })
}

/// `source`, or what stands for it without storage buffers.
pub(crate) fn for_device(device: &wgpu::Device, source: &str, other: &str) -> String {
    if needs_textures(device) { without_marked(source) + other } else { source.into() }
}

/// Goes by lines, because Git may write files with `\r\n` on Windows.
pub(crate) fn without_marked(source: &str) -> String {
    let mut kept = String::with_capacity(source.len());
    let (mut marks, mut is_marked) = (0, false);
    for line in source.lines() {
        match line {
            "// not on WebGL {" => (marks, is_marked) = (marks + 1, true),
            "// }" if is_marked => is_marked = false,
            _ if is_marked => {}
            _ => {
                kept.push_str(line);
                kept.push('\n');
            }
        }
    }
    assert!(marks > 0 && !is_marked, "a shader has no parts marked for WebGL, or one without an end");
    kept
}

/// Which numbers something holds.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Vertices,
    Joints,
    Ranges,
    Deltas,
    Weights,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Vertices => "oxivrm vertices",
            Self::Joints => "oxivrm joints",
            Self::Ranges => "oxivrm morph ranges",
            Self::Deltas => "oxivrm morphs",
            Self::Weights => "oxivrm morph weights",
        }
    }
}

/// Numbers for the shader that moves vertices.
pub(crate) enum Data {
    Buffer(wgpu::Buffer),
    #[cfg(feature = "webgl")]
    Texture(textures::Table),
}

impl Data {
    pub fn write(&self, queue: &wgpu::Queue, bytes: &[u8]) {
        match self {
            Self::Buffer(buffer) => queue.write_buffer(buffer, 0, bytes),
            #[cfg(feature = "webgl")]
            Self::Texture(table) => table.write(queue, bytes),
        }
    }

    fn binding(&self) -> BindingResource<'_> {
        match self {
            Self::Buffer(buffer) => buffer.as_entire_binding(),
            #[cfg(feature = "webgl")]
            Self::Texture(table) => BindingResource::TextureView(&table.view),
        }
    }

    /// Sends the matrices of all joints.
    pub fn write_joints(&self, queue: &wgpu::Queue, joints: &[Mat4]) {
        match self {
            Self::Buffer(_) => self.write(queue, cast_slice(joints)),
            #[cfg(feature = "webgl")]
            Self::Texture(_) => {
                // Rows, because the last one is always the same, and shaders then leave it out.
                let rows: Vec<Mat4> = joints.iter().map(Mat4::transpose).collect();
                self.write(queue, cast_slice(&rows));
            }
        }
    }

    /// `None` on WebGL.
    pub fn buffer(&self) -> Option<&wgpu::Buffer> {
        match self {
            Self::Buffer(buffer) => Some(buffer),
            #[cfg(feature = "webgl")]
            Self::Texture(_) => None,
        }
    }

    /// Bytes of GPU memory.
    pub fn bytes(&self) -> u64 {
        match self {
            Self::Buffer(buffer) => buffer.size(),
            #[cfg(feature = "webgl")]
            Self::Texture(table) => table.bytes(),
        }
    }
}

/// What moves the vertices of one avatar, and maybe the result.
pub(crate) struct Mesh {
    group: wgpu::BindGroup,
    result: Moved,
}

enum Moved {
    Buffer(wgpu::Buffer),
    /// Nothing is stored except what morphs do.
    #[cfg(feature = "webgl")]
    Later(textures::Moved),
}

impl Mesh {
    pub fn bind(&self, pass: &mut wgpu::RenderPass) {
        match &self.result {
            Moved::Buffer(buffer) => pass.set_vertex_buffer(0, buffer.slice(..)),
            #[cfg(feature = "webgl")]
            Moved::Later(moved) => pass.set_bind_group(2, &moved.group, &[]),
        }
    }

    /// `None` on WebGL.
    pub fn buffer(&self) -> Option<&wgpu::Buffer> {
        match &self.result {
            Moved::Buffer(buffer) => Some(buffer),
            #[cfg(feature = "webgl")]
            Moved::Later(_) => None,
        }
    }

    /// Whether the result depends on the joints.
    pub fn follows_joints(&self) -> bool {
        self.buffer().is_some()
    }

    /// The settings for the shaders. `count` is the number of vertices to move, and `soften` how much
    /// to calm the shading on faces.
    pub fn settings(&self, count: u32, soften: f32) -> [u32; 8] {
        match &self.result {
            Moved::Buffer(_) => [count, soften.to_bits(), 0, 0, 0, 0, 0, 0],
            #[cfg(feature = "webgl")]
            Moved::Later(moved) => {
                let count = moved.now.len() as u32;
                [count, soften.to_bits(), moved.first_row, moved.now.start, moved.joint_mask, 0, 0, 0]
            }
        }
    }

    /// Says which places morphs change now. Nothing reads the others.
    #[cfg(feature = "webgl")]
    pub fn morph_only(&mut self, places: std::ops::Range<u32>, joint_mask: u32) {
        if let Moved::Later(moved) = &mut self.result {
            moved.now = if places.is_empty() { 0..0 } else { places };
            moved.joint_mask = joint_mask;
        }
    }
}

/// How vertices are moved on this device.
#[derive(Clone)]
pub(crate) struct Posing {
    layout: BindGroupLayout,
    way: Way,
}

#[derive(Clone)]
enum Way {
    Buffers(Arc<Lazy<wgpu::ComputePipeline>>),
    #[cfg(feature = "webgl")]
    Textures(textures::Pipeline),
}

impl Posing {
    pub fn new(device: &wgpu::Device) -> Self {
        #[cfg(feature = "webgl")]
        if needs_textures(device) {
            let (layout, pipeline) = textures::pipeline(device);
            return Self { layout, way: Way::Textures(pipeline) };
        }
        let buffer = |ty| wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None };
        let storage = |read_only| buffer(wgpu::BufferBindingType::Storage { read_only });
        let (read, uniform) = (storage(true), buffer(wgpu::BufferBindingType::Uniform));
        let types = [read, read, read, read, read, uniform, storage(false)];
        let layout = layout(device, ShaderStages::COMPUTE, &types);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pose.wgsl"),
            source: wgpu::ShaderSource::Wgsl(POSE.into()),
        });
        let whole = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("oxivrm pose"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let device = device.clone();
        let pipeline = Arc::new(Lazy::new(move || {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("oxivrm pose"),
                layout: Some(&whole),
                module: &shader,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            })
        }));
        Self { layout, way: Way::Buffers(pipeline) }
    }

    /// Makes the pipeline now instead of with the first picture.
    pub fn prepare(&self) {
        match &self.way {
            Way::Buffers(pipeline) => pipeline.prepare(),
            // It exists already.
            #[cfg(feature = "webgl")]
            Way::Textures(_) => {}
        }
    }

    /// Makes it without keeping it.
    pub fn rehearse(&self) {
        match &self.way {
            Way::Buffers(pipeline) => pipeline.rehearse(),
            // It exists already.
            #[cfg(feature = "webgl")]
            Way::Textures(_) => {}
        }
    }

    /// For the pipelines that draw avatars, if they move the vertices.
    pub fn drawn(&self) -> Option<&BindGroupLayout> {
        match &self.way {
            Way::Buffers(_) => None,
            #[cfg(feature = "webgl")]
            Way::Textures(pipeline) => Some(&pipeline.drawn),
        }
    }

    /// How many bindings avatars share. The last is the shadow map of the room, for those who are
    /// not near the closest avatars. WebGL 2 allows 16 textures for everything together, and
    /// what moves the vertices needs its place.
    pub fn frame_bindings(&self) -> usize {
        if self.drawn().is_some() { 9 } else { 10 }
    }

    /// Whether there are storage buffers. Without them, draws can't add a number to their indices either.
    pub fn has_buffers(&self) -> bool {
        self.drawn().is_none()
    }

    /// The most bytes that one piece of [`Data`] can have.
    pub fn most(&self, device: &wgpu::Device) -> u64 {
        let limits = device.limits();
        match &self.way {
            Way::Buffers(_) => limits.max_buffer_size.min(limits.max_storage_buffer_binding_size),
            #[cfg(feature = "webgl")]
            Way::Textures(_) => limits.max_buffer_size.min(textures::most(&limits)),
        }
    }

    /// Numbers that change.
    pub fn empty(&self, device: &wgpu::Device, kind: Kind, size: usize) -> Data {
        match &self.way {
            Way::Buffers(_) => Data::Buffer(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(kind.label()),
                size: size as u64,
                usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })),
            #[cfg(feature = "webgl")]
            Way::Textures(_) => Data::Texture(textures::Table::new(device, kind, size)),
        }
    }

    /// Numbers that stay the same.
    pub fn filled(&self, device: &wgpu::Device, queue: &wgpu::Queue, kind: Kind, contents: &[u8]) -> Data {
        let contents = if contents.is_empty() { &[0u8; 16] } else { contents };
        if self.has_buffers() {
            return Data::Buffer(filled_buffer(device, queue, kind.label(), contents, BufferUsages::STORAGE));
        }
        let data = self.empty(device, kind, contents.len());
        data.write(queue, contents);
        data
    }

    /// Room for the matrices of joints, and on WebGL for what morphs do to so many vertices.
    #[cfg_attr(not(feature = "webgl"), allow(unused_variables))]
    pub fn joints(&self, device: &wgpu::Device, count: usize, morphed: u32) -> Data {
        match &self.way {
            Way::Buffers(_) => self.empty(device, Kind::Joints, count * size_of::<Mat4>()),
            #[cfg(feature = "webgl")]
            Way::Textures(_) => Data::Texture(textures::Table::for_moves(device, count, morphed)),
        }
    }

    /// `vertices` are `None` on WebGL, where they are in vertex buffers. `data` has the morph ranges,
    /// morphs and morph weights. `count` is the number of vertices, or on WebGL of those with morphs.
    pub fn mesh(
        &self,
        device: &wgpu::Device,
        vertices: Option<&Data>,
        joints: &Data,
        data: [&Data; 3],
        params: &wgpu::Buffer,
        count: u32,
    ) -> Mesh {
        let first = vertices.into_iter().chain(vertices.map(|_| joints));
        let mut resources: Vec<_> = first.chain(data).map(|d| d.binding()).collect();
        resources.push(params.as_entire_binding());
        let result = match &self.way {
            Way::Buffers(_) => Moved::Buffer(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("oxivrm posed vertices"),
                size: count as u64 * POSED_SIZE,
                usage: BufferUsages::STORAGE | BufferUsages::VERTEX,
                mapped_at_creation: false,
            })),
            #[cfg(feature = "webgl")]
            Way::Textures(pipeline) => {
                Moved::Later(textures::Moved::new(device, pipeline, joints, params, count))
            }
        };
        #[allow(irrefutable_let_patterns)]
        if let Moved::Buffer(buffer) = &result {
            resources.push(buffer.as_entire_binding());
        }
        Mesh { group: group(device, &self.layout, &resources), result }
    }

    /// Moves the first vertices of each mesh, as many as the number says. On WebGL, only finds out what
    /// morphs do, and to all vertices that any of them moves now.
    pub fn run(&self, encoder: &mut wgpu::CommandEncoder, meshes: &[(&Mesh, u32)]) {
        const MOST: u32 = 65535;
        if meshes.is_empty() {
            return;
        }
        match &self.way {
            Way::Buffers(pipeline) => {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(pipeline);
                for (mesh, count) in meshes {
                    let groups = count.div_ceil(64);
                    pass.set_bind_group(0, &mesh.group, &[]);
                    pass.dispatch_workgroups(groups.min(MOST), groups.div_ceil(MOST), 1);
                }
            }
            #[cfg(feature = "webgl")]
            Way::Textures(pipeline) => {
                for (mesh, _) in meshes {
                    if let Moved::Later(moved) = &mesh.result {
                        moved.run(encoder, &pipeline.morph, &mesh.group);
                    }
                }
            }
        }
    }
}

/// A buffer that holds something from the start. `contents` must not be empty.
pub(crate) fn filled_buffer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    contents: &[u8],
    usage: BufferUsages,
) -> wgpu::Buffer {
    let label = Some(label);
    if cfg!(not(target_family = "wasm")) {
        return device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label, contents, usage });
    }
    // The other way makes a second copy in the memory of WebAssembly, which never shrinks again, and
    // crashes if the browser has no memory for it.
    let size = contents.len().next_multiple_of(4) as u64;
    let usage = usage | BufferUsages::COPY_DST;
    let buffer =
        device.create_buffer(&wgpu::BufferDescriptor { label, size, usage, mapped_at_creation: false });
    // Sizes have to be multiples of 4.
    let (whole, rest) = contents.as_chunks::<4>();
    queue.write_buffer(&buffer, 0, whole.as_flattened());
    if !rest.is_empty() {
        let mut last = [0; 4];
        last[..rest.len()].copy_from_slice(rest);
        queue.write_buffer(&buffer, whole.as_flattened().len() as u64, &last);
    }
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marked_parts_are_left_out() {
        let source = "a\n// not on WebGL {\nb\n// }\nc\n// not on WebGL {\nd\ne\n// }\nf\n";
        assert_eq!(without_marked(source), "a\nc\nf\n");
        assert_eq!(without_marked(&source.replace('\n', "\r\n")), "a\nc\nf\n");
    }

    #[test]
    fn shaders_work_with_the_line_ends_of_windows() {
        let shaders = [
            (AVATAR, WEBGL_AVATAR),
            (include_str!("shaders/prop.wgsl"), include_str!("shaders/prop_webgl.wgsl")),
        ];
        for (source, other) in shaders {
            let unix = source.replace("\r\n", "\n");
            let windows = unix.replace('\n', "\r\n");
            assert_eq!(without_marked(&windows), without_marked(&unix));
            for text in [without_marked(&windows) + other, windows] {
                wgpu::naga::front::wgsl::parse_str(&text).unwrap();
            }
        }
    }

    #[test]
    #[should_panic(expected = "no parts marked")]
    fn a_shader_without_marks_is_noticed() {
        without_marked("a\nb\n");
    }
}
