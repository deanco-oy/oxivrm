//! Pipelines, render targets and the order of passes.

mod apart;
mod host;
mod lamps;
mod layers;
mod lines;
mod objects;
#[cfg(feature = "shaders")]
mod own;
mod shadows;

use std::sync::{Arc, OnceLock, PoisonError};

use bytemuck::{Pod, Zeroable, bytes_of, cast_slice};
use glam::{Mat4, Vec2, Vec3, Vec4};
use oxivrm::{Material, Vrm};
use wgpu::{
    BindGroupLayout, BindingResource, BindingType, BufferUsages, CompareFunction, LoadOp, RenderPipeline,
    ShaderStages, StoreOp, TextureFormat, TextureUsages, TextureView, util::DeviceExt,
};

pub use self::apart::{Apart, ApartShadow};
use self::host::HostPipelines;
pub use self::host::{HostCaster, HostPicture, HostShadow, HostView};
pub use self::layers::{Layer, Place};
pub use self::objects::ApartObjects;
use self::objects::Objects;
#[cfg(feature = "shaders")]
pub use self::own::{Pictures, Setting, Shader, ShaderDescriptor, ShaderError};
use crate::{
    Avatar, Background, Camera, Compression, Light, Lighting, Model, Quality, Scene, Surroundings,
    avatar::{DrawMaterial, NORMAL_SIZE, Needs, PLACE_SIZE, Posed, Traits},
    crowd::{Crowd, Shown, coarser, meters_per_pixel},
    images::ImagePipelines,
    lazy::Lazy,
    memory::{Keeper, Memory, Owned},
    posing::{self, POSED_SIZE, Posing},
    prop::{Bounds, EMPTY, ModelDraw, ModelMaterial, corners, union},
    room::{Look, Maps, Room, RoomPipelines, ShadowView, draw_model, overlaps},
    scene,
};

pub(crate) const COLOR: TextureFormat = TextureFormat::Rgba16Float;
/// For pictures of encoded colors that need none above 1.
const SMALL_COLOR: TextureFormat = TextureFormat::Rgba8Unorm;
pub(crate) const DEPTH: TextureFormat = TextureFormat::Depth32Float;
/// For shadow maps. Every GPU can blend neighboring lookups of this one. Phones often can't with
/// 32 bits, and show the pixels of the map. Its steps are finer than the least bias.
pub(crate) const SHADOW: TextureFormat = TextureFormat::Depth16Unorm;
/// How far from a head everything still belongs to it, in meters. For
/// [`Style::head_shadows`](crate::Style::head_shadows).
const HEAD_REACH: f32 = 0.3;
const GLOW_LEVELS: u32 = 6;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LightUniform {
    /// Where it is and 1, or the direction to it and 0.
    place: Vec4,
    /// The last part is the first shadow map plus 1, or 0 for none.
    color: Vec4,
    aim: Vec4,
    /// Factor and offset for the cone, whether there are six shadow maps, and how large their
    /// pixels are at one meter.
    cone: Vec4,
}

impl LightUniform {
    fn new(light: &Light) -> Self {
        let rgb = |c: [f32; 3]| Vec4::new(c[0], c[1], c[2], 0.0);
        // Everything is in the middle of the cone.
        let (aim, cone) = (Vec4::ZERO, Vec4::new(0.0, 1.0, 0.0, 0.0));
        match *light {
            Light::Directional { direction, color } => {
                Self { place: direction.normalize_or(Vec3::Y).extend(0.0), color: rgb(color), aim, cone }
            }
            Light::Point { position, color } => {
                Self { place: position.extend(1.0), color: rgb(color), aim, cone }
            }
            Light::Spot { position, direction, color, inner, outer } => {
                let outer = outer.clamp(0.0, std::f32::consts::FRAC_PI_2);
                let edge = outer.cos();
                let factor = 1.0 / (inner.clamp(0.0, outer).cos() - edge).max(1e-4);
                Self {
                    place: position.extend(1.0),
                    color: rgb(color),
                    aim: direction.normalize_or(Vec3::NEG_Y).extend(0.0),
                    cone: Vec4::new(factor, -edge * factor, 0.0, 0.0),
                }
            }
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct FrameUniform {
    view_proj: Mat4,
    light_view_proj: Mat4,
    view: Mat4,
    eye: Vec4,
    screen: Vec4,
    key_direction: Vec4,
    key_color: Vec4,
    sky: Vec4,
    ground: Vec4,
    rim: Vec4,
    shadow: Vec4,
    style: Vec4,
    lights: [LightUniform; Lighting::MAX_LIGHTS],
    body_shadow: Vec4,
    far_view_proj: Mat4,
    far_shadow: Vec4,
    room_view_proj: Mat4,
    room_shadow: Vec4,
    /// In its texture, for other engines, and in the whole picture, if this is a part of it.
    origin: Vec4,
    /// How bright they are, or 0 for none, and the cosine and sine of their turn.
    surroundings: Vec4,
}

impl FrameUniform {
    /// Everything but the coarser shadow maps, which stay off. `near` is the fine one, with
    /// `shadow_size` pixels per side. `on` says whether there are shadows and rim light.
    fn new(
        scene: &Scene,
        view_proj: Mat4,
        size: (u32, u32),
        near: ShadowView,
        shadow_size: f32,
        on: (bool, bool),
    ) -> Self {
        let (style, lighting) = (&scene.style, &scene.lighting);
        let rgb = |c: [f32; 3], w: f32| Vec4::new(c[0], c[1], c[2], w);
        let unit = if style.physical_lights { std::f32::consts::FRAC_1_PI } else { 1.0 };
        let light = |c: [f32; 3]| rgb(c.map(|c| c * unit), 0.0);
        let mut lights = [LightUniform::zeroed(); Lighting::MAX_LIGHTS];
        for (slot, lamp) in lights.iter_mut().zip(&lighting.lights) {
            *slot = LightUniform::new(lamp);
            slot.color = slot.color.truncate().map(|c| c * unit).extend(slot.color.w);
        }
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        Self {
            view_proj,
            light_view_proj: near.view_proj,
            view: scene.camera.view,
            eye: match scene.camera.orthographic {
                Some(_) => scene.camera.view.inverse().z_axis.normalize(),
                None => scene.camera.view.inverse().w_axis,
            },
            screen: Vec4::new(
                size.0 as f32,
                size.1 as f32,
                zoom(&scene.camera),
                scene.camera.orthographic.map_or(scene.camera.near, |_| DEPTH_RANGE),
            ),
            key_direction: lighting.direction.normalize_or(Vec3::Y).extend(flag(style.web_mixing)),
            key_color: light(lighting.color),
            sky: light(lighting.sky),
            ground: light(lighting.ground),
            rim: rgb(lighting.rim.color, if on.1 { lighting.rim.width } else { 0.0 }),
            shadow: Vec4::new(
                flag(on.0),
                1.0 / shadow_size,
                near.extent / shadow_size,
                lighting.lights.len().min(Lighting::MAX_LIGHTS) as f32,
            ),
            style: Vec4::new(
                flag(style.extras),
                style.outline_pixels.0,
                style.outline_pixels.1,
                if style.head_shadows { 0.0 } else { HEAD_REACH },
            ),
            lights,
            body_shadow: style.body_shadow.map_or(Vec4::ZERO, |s| rgb(s.color, s.softness.max(0.0))),
            far_view_proj: Mat4::IDENTITY,
            far_shadow: Vec4::ZERO,
            room_view_proj: Mat4::IDENTITY,
            room_shadow: Vec4::ZERO,
            origin: Vec4::ZERO,
            surroundings: Vec4::ZERO,
        }
    }
}

/// Textures that depend on the size of the picture.
struct Targets {
    /// Of all but the glow, which has parts of the size of the whole picture.
    size: (u32, u32),
    whole: (u32, u32),
    /// Which optional textures it has: for rim light and for glow.
    has: (bool, bool),
    /// Whether something else can use what the picture is drawn into, such as passes of the app.
    layered: bool,
    /// Of the colors.
    format: TextureFormat,
    multisampled: Option<TextureView>,
    color: TextureView,
    depth: TextureView,
    scene_depth: Option<TextureView>,
    glow: Vec<TextureView>,
    frame_group: wgpu::BindGroup,
    /// Reads the picture, then each level of the glow.
    post_groups: Vec<wgpu::BindGroup>,
    finish_group: wgpu::BindGroup,
    bytes: u64,
    /// The `targets_age` they were made in.
    age: u32,
    _memory: Memory,
}

/// All that draws avatars with one shader.
struct Pipelines {
    shadow: Early,
    depth: Early,
    /// Draws into the shadow maps of another engine, if there is one.
    cast: Option<Early>,
    pictured: Pictured,
    /// The same for [`SMALL_COLOR`].
    small: Pictured,
}

/// What draws only the depth of avatars, and where to.
#[derive(Clone, Copy)]
enum DepthOf {
    Shadow,
    Depth,
    /// Into that of the picture, for double-sided materials or the others.
    First {
        is_small: bool,
        sided: bool,
    },
    Cast,
}

impl Pipelines {
    fn pictured(&self, is_small: bool) -> &Pictured {
        if is_small { &self.small } else { &self.pictured }
    }

    fn early(&self, map: DepthOf) -> &Early {
        match map {
            DepthOf::Shadow => &self.shadow,
            DepthOf::Depth => &self.depth,
            DepthOf::First { is_small, sided } => &self.pictured(is_small).first[usize::from(sided)],
            DepthOf::Cast => self.cast.as_ref().unwrap_or(&self.depth),
        }
    }

    /// The same for a material that may have a shader of its own.
    #[cfg_attr(not(feature = "shaders"), allow(unused_variables))]
    fn of<'a>(&'a self, material: &'a DrawMaterial) -> &'a Self {
        #[cfg(feature = "shaders")]
        if let Some(shader) = &material.shader {
            return shader.pipelines();
        }
        self
    }
}

/// What draws avatars into a picture of one format.
struct Pictured {
    /// Drawn before the picture, so that hidden parts are never shaded. For
    /// single-sided materials, then for double-sided ones.
    first: [Early; 2],
    outline: [Lazy<RenderPipeline>; 4],
    /// First for most avatars, then for those with [`Loader::neck_shadow`](crate::Loader::neck_shadow).
    shaded: [Shaded; 2],
}

/// What draws the parts themselves.
struct Shaded {
    /// By [`Blending`], then by double-sided or not.
    surface: [[Lazy<RenderPipeline>; 2]; 4],
    /// Cut-out parts after the early depth pass: first what they cover fully,
    /// then their soft edges. By double-sided or not.
    inside: [Lazy<RenderPipeline>; 2],
    soft_edge: [Lazy<RenderPipeline>; 2],
}

impl Pictured {
    fn all(&self) -> impl Iterator<Item = &Lazy<RenderPipeline>> {
        let early = self.first.iter().flat_map(|early| [&early.solid, &early.cutout]);
        let shaded =
            self.shaded.iter().flat_map(|s| s.surface.iter().flatten().chain(&s.inside).chain(&s.soft_edge));
        early.chain(&self.outline).chain(shaded)
    }
}

/// Draws avatars. Make one per output format and keep it.
pub struct Renderer {
    quality: Quality,
    /// For drawing into the picture of another engine.
    host: Option<HostPipelines>,
    /// What shades avatars from outside. Made when an engine first sets it.
    objects: Option<Objects>,
    /// Samples per pixel of the picture that avatars are drawn into.
    samples: u32,
    srgb_output: bool,
    pub(crate) white: TextureView,
    pub(crate) posing: Posing,
    pub(crate) material_layout: BindGroupLayout,
    frame_layout: BindGroupLayout,
    post_layout: BindGroupLayout,
    usual: Pipelines,
    /// Makes them, also for other shaders.
    makes: Arc<AvatarPipelines>,
    /// Whether [`Renderer::render_apart`] may leave out what is above 1.
    clamps: bool,
    /// The exposure of the film curve that it may then apply.
    apart_film: Option<f32>,
    bright: Lazy<RenderPipeline>,
    shrink: Lazy<RenderPipeline>,
    grow: Lazy<RenderPipeline>,
    finish: Lazy<RenderPipeline>,
    frame_buffer: wgpu::Buffer,
    post_buffer: wgpu::Buffer,
    shadow_map: TextureView,
    /// Shadows of everybody else when only the closest avatars fit into the shadow map.
    far_map: Option<TextureView>,
    far_frame_buffer: wgpu::Buffer,
    shadow_sampler: wgpu::Sampler,
    linear_sampler: wgpu::Sampler,
    /// Bound while the shadow map and scene depth are being drawn.
    early_group: wgpu::BindGroup,
    /// The same while the far shadow map is being drawn.
    far_early_group: wgpu::BindGroup,
    no_depth: TextureView,
    surroundings: Option<Surroundings>,
    /// Whether props still show the old ones.
    new_surroundings: bool,
    /// Bound when there are none.
    no_surroundings: TextureView,
    lamps: Option<lamps::Lamps>,
    /// Bound when no lamp casts a shadow.
    no_lamps: TextureView,
    lamp_buffer: wgpu::Buffer,
    targets: Option<Targets>,
    /// Those of the other views, after [`Renderer::choose_apart_view`]. Empty where the chosen one belongs.
    other_targets: Vec<Option<Targets>>,
    /// Which view `targets` belongs to.
    apart_view: usize,
    /// Counts how often everything that targets refer to was replaced.
    targets_age: u32,
    /// Whether [`Renderer::render_apart`] is what draws.
    is_apart: bool,
    /// Whether [`Renderer::render_apart`] may leave it to its caller to copy the depth.
    leaves_depth: bool,
    /// Whether it did so in the last picture.
    left_depth: bool,
    /// Whether the last picture had no avatars in it.
    shown_nobody: bool,
    /// Whether the far shadow map shows everybody, and the matrix and the used part of the map that does.
    shown_shadow: Option<(bool, Mat4, (Vec2, Vec2))>,
    /// What the shadow maps hold, if the next picture may use them again.
    kept_shadows: Option<shadows::Kept>,
    /// Made when [`GpuImages`](crate::GpuImages) first needs them.
    pub(crate) image_pipelines: Arc<OnceLock<ImagePipelines>>,
    /// Made when the first prop is.
    room_pipelines: OnceLock<RoomPipelines>,
    room: Option<Room>,
    /// For [`Background::Picture`].
    picture: Option<TextureView>,
    /// Made when there are some.
    lines: Option<lines::Lines>,
    pub(crate) keeper: Keeper,
    /// What it keeps until the end.
    memory: Memory,
}

pub(crate) fn texture(
    device: &wgpu::Device,
    size: (u32, u32),
    format: TextureFormat,
    samples: u32,
    usage: TextureUsages,
) -> TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("oxivrm target"),
        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
        #[cfg(not(oxivrm_wgpu30))]
        texture_binding_view_dimension: None,
    });
    texture.create_view(&Default::default())
}

/// Whether textures can be made that never leave the GPU's own tiles. Browsers refuse what they do
/// not know.
fn has_transient() -> bool {
    #[cfg(target_family = "wasm")]
    {
        let known = |name: &str, from: &js_sys::Object| js_sys::Reflect::get(from, &name.into()).ok();
        known("GPUTextureUsage", &js_sys::global())
            .and_then(|usage| known("TRANSIENT_ATTACHMENT", &usage.into()))
            .and_then(|bit| bit.as_f64())
            .is_some_and(|bit| bit == f64::from(TextureUsages::TRANSIENT_ATTACHMENT.bits()))
    }
    #[cfg(not(target_family = "wasm"))]
    true
}

/// A white pixel, for materials that lack a texture.
fn white(device: &wgpu::Device, queue: &wgpu::Queue) -> TextureView {
    let descriptor = wgpu::TextureDescriptor {
        label: Some("oxivrm white"),
        size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        #[cfg(not(oxivrm_wgpu30))]
        texture_binding_view_dimension: None,
    };
    device
        .create_texture_with_data(queue, &descriptor, Default::default(), &[255; 4])
        .create_view(&Default::default())
}

pub(crate) fn layout(device: &wgpu::Device, stages: ShaderStages, types: &[BindingType]) -> BindGroupLayout {
    let entries = types.iter().enumerate().map(|(i, ty)| wgpu::BindGroupLayoutEntry {
        binding: i as u32,
        visibility: stages,
        ty: *ty,
        count: None,
    });
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("oxivrm layout"),
        entries: &entries.collect::<Vec<_>>(),
    })
}

pub(crate) fn group(
    device: &wgpu::Device,
    layout: &BindGroupLayout,
    resources: &[BindingResource],
) -> wgpu::BindGroup {
    let entries = resources
        .iter()
        .enumerate()
        .map(|(i, resource)| wgpu::BindGroupEntry { binding: i as u32, resource: resource.clone() });
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("oxivrm group"),
        layout,
        entries: &entries.collect::<Vec<_>>(),
    })
}

/// Pipelines that draw only depth.
struct Early {
    solid: Lazy<RenderPipeline>,
    cutout: Lazy<RenderPipeline>,
}

/// What the pipelines that draw avatars have in common.
struct AvatarPipelines {
    device: wgpu::Device,
    shader: wgpu::ShaderModule,
    /// For all that need materials, and for those that draw only depth.
    layouts: [wgpu::PipelineLayout; 2],
    /// Whether they move the vertices too.
    moves: bool,
    /// The format of the picture.
    color: TextureFormat,
    /// Samples per pixel.
    samples: u32,
    /// For drawing into the shadow maps of another engine: whether to keep what is in front of their near
    /// plane, if the device can do that.
    casts: Option<bool>,
    /// Tells the names of its pipelines from those of others.
    suffix: String,
}

/// How a part mixes with what is behind it. Solid parts have their own pipelines, because
/// blending and cutting out keep GPUs from skipping hidden pixels.
#[derive(Clone, Copy, PartialEq)]
enum Blending {
    Solid,
    Cutout,
    SeeThrough,
    SeeThroughWithDepth,
}

impl Blending {
    const ALL: [Self; 4] = [Self::Solid, Self::Cutout, Self::SeeThrough, Self::SeeThroughWithDepth];

    fn of(material: &Traits) -> Self {
        match (material.blend, material.writes_depth) {
            (false, _) if material.cutout => Self::Cutout,
            (false, _) => Self::Solid,
            (true, false) => Self::SeeThrough,
            (true, true) => Self::SeeThroughWithDepth,
        }
    }
}

fn has_rim(scene: &Scene) -> bool {
    let rim = &scene.lighting.rim;
    scene.style.extras && rim.width > 0.0 && rim.color != [0.0; 3]
}

/// Which pixels of a cut-out part to draw.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    All,
    /// What it covers fully. Its depth is there already.
    Inside,
    SoftEdge,
}

/// What differs between the pipelines that draw avatars.
#[derive(Clone, Copy)]
struct Kind {
    vertex: &'static str,
    fragment: Option<&'static str>,
    /// `None` draws only depth.
    blending: Option<Blending>,
    /// Draws only depth too, but in a pass that has colors.
    unseen: bool,
    cull: Option<wgpu::Face>,
    compare: CompareFunction,
    samples: u32,
    depth: TextureFormat,
    part: Part,
    /// Whether shadows of the avatar itself have a strength of their own on its neck.
    neck: bool,
    /// Whether to keep what is in front of the near plane.
    unclipped: bool,
    /// The format of the picture, if there is one in the same pass.
    color: TextureFormat,
}

impl AvatarPipelines {
    fn make(&self, kind: Kind) -> RenderPipeline {
        let position = wgpu::vertex_attr_array![0 => Float32x3];
        let posed = wgpu::vertex_attr_array![0 => Float32x3, 1 => Uint32, 2 => Uint32];
        let uvs = wgpu::vertex_attr_array![3 => Float32x2];
        let second_uvs = wgpu::vertex_attr_array![4 => Float32x2];
        let vertex_buffer = |array_stride, attributes| {
            let step_mode = wgpu::VertexStepMode::Vertex;
            Some(wgpu::VertexBufferLayout { array_stride, step_mode, attributes })
        };
        // Not moved yet, with the joints and weights, and the other half of these vertices.
        let place = wgpu::vertex_attr_array![0 => Float32x3, 5 => Uint16x4, 6 => Uint16x4];
        let normals = wgpu::vertex_attr_array![1 => Uint32, 2 => Uint32, 7 => Uint32];
        let uvs = [vertex_buffer(8, &uvs), vertex_buffer(8, &second_uvs)];
        let vertex_buffers = match self.moves {
            false => vec![vertex_buffer(POSED_SIZE, &posed), uvs[0].clone(), uvs[1].clone()],
            true => {
                let normals = vertex_buffer(NORMAL_SIZE, &normals);
                vec![vertex_buffer(PLACE_SIZE, &place), uvs[0].clone(), uvs[1].clone(), normals]
            }
        };
        let position_buffer = match self.moves {
            false => [vertex_buffer(POSED_SIZE, &position)],
            true => [vertex_buffer(PLACE_SIZE, &place)],
        };
        let target =
            |blend, write_mask| Some(wgpu::ColorTargetState { format: kind.color, blend, write_mask });
        let inside = kind.part == Part::Inside;
        let target = match kind.blending {
            None => kind.unseen.then(|| target(None, wgpu::ColorWrites::empty())),
            // Mixing would change nothing inside, and only take time.
            Some(_) if inside => Some(target(None, wgpu::ColorWrites::ALL)),
            Some(Blending::Solid) => Some(target(None, wgpu::ColorWrites::ALL)),
            Some(_) => {
                Some(target(Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING), wgpu::ColorWrites::ALL))
            }
        };
        let cutout = f64::from(kind.blending == Some(Blending::Cutout));
        let constants =
            [("CUTOUT", cutout), ("PART", f64::from(kind.part as u32)), ("NECK", f64::from(kind.neck))];
        // Without a fragment shader, positions are all that is needed.
        let solid = matches!(kind.fragment, None | Some("nothing"));
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(&format!("{}{}", kind.fragment.unwrap_or(kind.vertex), self.suffix)),
            layout: Some(&self.layouts[usize::from(solid)]),
            vertex: wgpu::VertexState {
                module: &self.shader,
                entry_point: Some(kind.vertex),
                compilation_options: Default::default(),
                buffers: if solid { &position_buffer } else { &vertex_buffers },
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: kind.cull,
                unclipped_depth: kind.unclipped,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: kind.depth,
                // GPUs can only skip hidden pixels of something that discards some if it writes no depth.
                depth_write_enabled: Some(kind.blending != Some(Blending::SeeThrough) && !inside),
                depth_compare: Some(if inside { CompareFunction::Equal } else { kind.compare }),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState { count: kind.samples, ..Default::default() },
            fragment: kind.fragment.map(|entry| wgpu::FragmentState {
                module: &self.shader,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: if kind.blending.is_some() { &constants } else { &[] },
                    ..Default::default()
                },
                targets: target.as_slice(),
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    /// Prepares all, and makes none yet.
    fn all(self: &Arc<Self>) -> Pipelines {
        let (color, samples) = (self.color, self.samples);
        let make = |kind: Kind| {
            let shared = self.clone();
            Lazy::new(move || shared.make(kind))
        };
        let early_with = |solid, (cutout, fragment), compare, cull, samples, unclipped| {
            let part = Part::All;
            // Depth is only the other way around in shadow maps.
            let depth = if compare == CompareFunction::LessEqual { SHADOW } else { DEPTH };
            let make = |vertex, fragment| {
                make(Kind {
                    vertex,
                    fragment,
                    blending: None,
                    unseen: false,
                    cull,
                    compare,
                    samples,
                    depth,
                    part,
                    neck: false,
                    unclipped,
                    color,
                })
            };
            Early { solid: make(solid, None), cutout: make(cutout, Some(fragment)) }
        };
        let early =
            |solid, cutout, compare, cull, samples| early_with(solid, cutout, compare, cull, samples, false);
        // Depth is reversed: 1 is near and 0 is far, which keeps it precise at any distance.
        let compare = CompareFunction::GreaterEqual;
        let surface = |blending, part, neck, color| {
            [Some(wgpu::Face::Back), None].map(|cull| {
                let (vertex, fragment) = ("surface_vertex", Some("surface_fragment"));
                make(Kind {
                    vertex,
                    fragment,
                    blending: Some(blending),
                    unseen: false,
                    cull,
                    compare,
                    samples,
                    depth: DEPTH,
                    part,
                    neck,
                    unclipped: false,
                    color,
                })
            })
        };
        let outline = |blending, color| {
            let (vertex, fragment, cull) =
                ("outline_vertex", Some("outline_fragment"), Some(wgpu::Face::Front));
            let (blending, part) = (Some(blending), Part::All);
            make(Kind {
                vertex,
                fragment,
                blending,
                unseen: false,
                cull,
                compare,
                samples,
                depth: DEPTH,
                part,
                neck: false,
                unclipped: false,
                color,
            })
        };
        let pictured = |color| Pictured {
            first: [Some(wgpu::Face::Back), None].map(|cull| {
                let make = |vertex, fragment| {
                    make(Kind {
                        vertex,
                        fragment: Some(fragment),
                        blending: None,
                        unseen: true,
                        cull,
                        compare,
                        samples,
                        depth: DEPTH,
                        part: Part::All,
                        neck: false,
                        unclipped: false,
                        color,
                    })
                };
                Early {
                    solid: make("surface_depth", "nothing"),
                    cutout: make("surface_vertex", "cutout_core"),
                }
            }),
            shaded: [false, true].map(|neck| Shaded {
                surface: Blending::ALL.map(|blending| surface(blending, Part::All, neck, color)),
                inside: surface(Blending::Cutout, Part::Inside, neck, color),
                soft_edge: surface(Blending::Cutout, Part::SoftEdge, neck, color),
            }),
            outline: Blending::ALL.map(|blending| outline(blending, color)),
        };
        Pipelines {
            shadow: early("shadow_depth", ("shadow_vertex", "cutout"), CompareFunction::LessEqual, None, 1),
            depth: early("surface_depth", ("surface_vertex", "cutout"), compare, None, 1),
            cast: self.casts.map(|unclipped| {
                early_with("surface_depth", ("surface_vertex", "cutout"), compare, None, 1, unclipped)
            }),
            pictured: pictured(color),
            small: pictured(SMALL_COLOR),
        }
    }
}

/// The bindings of a material: its numbers, its textures, and their samplers.
fn material_types() -> Vec<BindingType> {
    let mut types = vec![BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: None,
    }];
    let image = BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
    };
    types.extend([image; 10]);
    types.extend([BindingType::Sampler(wgpu::SamplerBindingType::Filtering); 10]);
    types
}

impl Renderer {
    /// Prepares drawing into textures of `format`. The device needs compute
    /// shaders, which every backend except OpenGL ES 3.0 and WebGL 2 has. With the
    /// feature `webgl` it can do without them.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: TextureFormat, quality: Quality) -> Self {
        Self::with_picture(device, queue, format, quality, None)
    }

    /// `host` is the format and the samples per pixel of another engine's picture, if avatars
    /// are drawn into one.
    fn with_picture(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: TextureFormat,
        quality: Quality,
        host: Option<(TextureFormat, u32)>,
    ) -> Self {
        let (color, samples) = host.unwrap_or((COLOR, quality.samples()));
        let uniform = BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let sampled = |sample_type| BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let image = sampled(wgpu::TextureSampleType::Float { filterable: true });
        let depths = BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        };
        let cube = BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::Cube,
            multisampled: false,
        };
        let depth_image = sampled(wgpu::TextureSampleType::Depth);
        let filtering = BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let comparison = BindingType::Sampler(wgpu::SamplerBindingType::Comparison);
        // Read without a sampler. OpenGL can't do that with what is declared as depth.
        let plain = sampled(wgpu::TextureSampleType::Float { filterable: false });
        let posing = Posing::new(device);
        let frame = [
            uniform,
            depth_image,
            comparison,
            plain,
            cube,
            filtering,
            depths,
            uniform,
            depth_image,
            depth_image,
        ];
        let frame_layout = layout(device, ShaderStages::VERTEX_FRAGMENT, &frame[..posing.frame_bindings()]);
        let material_layout = layout(device, ShaderStages::VERTEX_FRAGMENT, &material_types());
        let post_layout = layout(device, ShaderStages::FRAGMENT, &[uniform, filtering, image, image, image]);

        let pipeline_layout = |layouts: &[Option<&BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("oxivrm pipeline"),
                bind_group_layouts: layouts,
                immediate_size: 0,
            })
        };
        let avatar_shader = posing::shader(device, "avatar.wgsl", posing::AVATAR, posing::WEBGL_AVATAR);
        let post_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post.wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("shaders/post.wgsl"), include_str!("shaders/film.wgsl")).into(),
            ),
        });
        let avatar_layout = pipeline_layout(&[Some(&frame_layout), Some(&material_layout), posing.drawn()]);
        let depth_layout = pipeline_layout(&[Some(&frame_layout), None, posing.drawn()]);
        // A light's near plane must not cut off what stands closer to it.
        let casts = host.map(|_| device.features().contains(wgpu::Features::DEPTH_CLIP_CONTROL));
        let makes = Arc::new(AvatarPipelines {
            device: device.clone(),
            shader: avatar_shader,
            layouts: [avatar_layout, depth_layout],
            moves: posing.drawn().is_some(),
            color,
            samples,
            casts,
            suffix: String::new(),
        });

        let screen_layout = pipeline_layout(&[Some(&post_layout)]);
        let post = |entry: &'static str, format, blend| {
            let (device, layout, shader) = (device.clone(), screen_layout.clone(), post_shader.clone());
            let make = move || {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(entry),
                    layout: Some(&layout),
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
                        entry_point: Some(entry),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format,
                            blend,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            };
            Lazy::new(make)
        };
        let sum = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };

        let buffer = |size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("oxivrm settings"),
                size: size as u64,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let frame_buffer = buffer(size_of::<FrameUniform>());
        let linear = wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        };
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            compare: Some(CompareFunction::LessEqual),
            ..linear.clone()
        });
        let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
        let empty = texture(device, (1, 1), SHADOW, 1, usage);
        let far_frame_buffer = buffer(size_of::<FrameUniform>());
        let no_surroundings = crate::surroundings::nothing(device);
        let (no_lamps, lamp_buffer) = (lamps::maps(device, 1, 1).0, lamps::uniform(device));
        let linear_sampler = device.create_sampler(&linear);
        let early_group = |buffer: &wgpu::Buffer| {
            let resources = [
                buffer.as_entire_binding(),
                BindingResource::TextureView(&empty),
                BindingResource::Sampler(&shadow_sampler),
                BindingResource::TextureView(&empty),
                BindingResource::TextureView(&no_surroundings),
                BindingResource::Sampler(&linear_sampler),
                BindingResource::TextureView(&no_lamps),
                lamp_buffer.as_entire_binding(),
                BindingResource::TextureView(&empty),
                BindingResource::TextureView(&empty),
            ];
            group(device, &frame_layout, &resources[..posing.frame_bindings()])
        };
        let (early_group, far_early_group) = (early_group(&frame_buffer), early_group(&far_frame_buffer));
        let host = host.map(|_| HostPipelines::new(device));
        // Each camera of another engine has its own.
        let shadow_size = if host.is_some() { 1 } else { quality.shadow_size() };
        let shadow_map = texture(device, (shadow_size, shadow_size), SHADOW, 1, usage);
        let keeper = Keeper::new(device, queue);
        Self {
            host,
            objects: None,
            quality,
            samples,
            srgb_output: format.remove_srgb_suffix() != format,
            white: white(device, queue),
            usual: makes.all(),
            makes,
            clamps: false,
            apart_film: None,
            bright: post("bright", COLOR, None),
            shrink: post("shrink", COLOR, None),
            grow: post("grow", COLOR, Some(wgpu::BlendState { color: sum, alpha: sum })),
            finish: post("finish", format, None),
            post_buffer: buffer(96),
            linear_sampler,
            shadow_sampler,
            early_group,
            far_early_group,
            far_map: None,
            far_frame_buffer,
            no_depth: empty,
            surroundings: None,
            new_surroundings: false,
            no_surroundings,
            lamps: None,
            no_lamps,
            lamp_buffer,
            frame_buffer,
            posing,
            material_layout,
            frame_layout,
            post_layout,
            targets: None,
            other_targets: Vec::new(),
            apart_view: 0,
            targets_age: 0,
            is_apart: false,
            leaves_depth: false,
            left_depth: false,
            shown_nobody: true,
            shown_shadow: None,
            kept_shadows: None,
            image_pipelines: Arc::default(),
            room_pipelines: OnceLock::new(),
            room: None,
            picture: None,
            lines: None,
            memory: keeper.keep([Owned::from(&shadow_map)]),
            shadow_map,
            keeper,
        }
    }

    /// What drawing this avatar in this scene needs.
    fn needed(&self, scene: &Scene, materials: &[Material], neck_shadow: f32) -> Vec<&Lazy<RenderPipeline>> {
        let neck = neck_shadow < 1.0;
        let traits = materials.iter().map(|material| Traits { neck, ..Traits::of(material) });
        let mut needed = self.needed_of(scene, &self.usual, traits, false);
        needed.extend((!self.is_apart).then_some(&self.finish));
        if scene.glow.strength > 0.0 && self.quality != Quality::Low && !self.is_apart {
            needed.extend([&self.bright, &self.shrink, &self.grow]);
        }
        needed.retain(|pipeline| !pipeline.is_ready());
        needed
    }

    /// Those of `pipelines` that materials need in this scene. `all_cutout` says whether solid ones are
    /// drawn like cut-out ones where only depth is drawn.
    fn needed_of<'a>(
        &self,
        scene: &Scene,
        pipelines: &'a Pipelines,
        materials: impl Iterator<Item = Traits>,
        all_cutout: bool,
    ) -> Vec<&'a Lazy<RenderPipeline>> {
        let (style, fine) = (&scene.style, self.quality != Quality::Low);
        let first = self.visible_first(style);
        let pictured = pipelines.pictured(self.is_small(style));
        let mut needed = Vec::new();
        for material in materials {
            let shaded = &pictured.shaded[usize::from(material.neck)];
            let (blending, sided) = (Blending::of(&material), usize::from(material.double_sided));
            if !material.blend {
                let early = [
                    (style.shadows && fine, &pipelines.shadow),
                    (self.is_apart && !self.leaves_depth || has_rim(scene) && fine, &pipelines.depth),
                    (first, &pictured.first[sided]),
                ];
                let early = early.into_iter().filter(|(wanted, _)| *wanted);
                needed.extend(
                    early.map(|(_, e)| if material.cutout || all_cutout { &e.cutout } else { &e.solid }),
                );
            }
            if first && blending == Blending::Cutout {
                needed.push(&shaded.inside[sided]);
                needed.extend(style.extras.then_some(&shaded.soft_edge[sided]));
            } else {
                needed.push(&shaded.surface[blending as usize][sided]);
            }
            needed.extend(material.outline.then_some(&pictured.outline[blending as usize]));
        }
        needed.sort_by_key(|pipeline| std::ptr::from_ref(*pipeline));
        needed.dedup_by_key(|pipeline| std::ptr::from_ref(*pipeline));
        needed.retain(|pipeline| !pipeline.is_ready());
        needed
    }

    /// Makes the pipelines that drawing this avatar in this scene needs. Otherwise the first
    /// picture that needs one makes it, which can delay that picture.
    pub fn prepare_for(&self, scene: &Scene, vrm: &Vrm) {
        self.prepare_with_neck_shadow(scene, vrm, 1.0);
    }

    /// The same for an avatar that you load with [`Loader::neck_shadow`](crate::Loader::neck_shadow), which
    /// needs others if it is less than 1.
    pub fn prepare_with_neck_shadow(&self, scene: &Scene, vrm: &Vrm, neck_shadow: f32) {
        self.needed(scene, &vrm.materials, neck_shadow).into_iter().for_each(Lazy::prepare);
        self.posing.prepare();
    }

    /// Makes everything that drawing avatars may ever need, for programs in which no picture may
    /// be late, not even the first after a style has turned on something new.
    pub fn prepare_all(&self) {
        self.all().for_each(Lazy::prepare);
        self.posing.prepare();
    }

    /// Whether other engines get this style in [`SMALL_COLOR`].
    fn is_small(&self, style: &crate::Style) -> bool {
        self.is_apart && self.clamps && style.web_mixing && self.host.is_none()
    }

    fn all(&self) -> impl Iterator<Item = &Lazy<RenderPipeline>> {
        let early = [&self.usual.shadow, &self.usual.depth];
        let early = early.into_iter().flat_map(|early| [&early.solid, &early.cutout]);
        let screen = [&self.bright, &self.shrink, &self.grow, &self.finish];
        let small = self.clamps.then_some(&self.usual.small);
        early.chain(screen).chain(self.usual.pictured.all()).chain(small.into_iter().flat_map(Pictured::all))
    }

    /// Does the same as [`prepare_for`](Self::prepare_for), but throws the pipelines away.
    /// oxivrm-web learns from it which ones to ask the browser for, which makes several at once
    /// only if asked in another way than wgpu does.
    #[doc(hidden)]
    pub fn rehearse(&self, scene: &Scene, materials: &[Material], neck_shadow: f32) {
        self.needed(scene, materials, neck_shadow).into_iter().for_each(Lazy::rehearse);
        self.posing.rehearse();
    }

    /// Sets the picture for [`Background::Picture`], such as a painted room. It
    /// fills the output and is cropped where the shapes differ. The view should have
    /// an sRGB format, unless the picture holds linear colors. To play a video, keep
    /// the texture and write each frame into it.
    pub fn set_picture(&mut self, picture: Option<TextureView>) {
        self.picture = picture;
        // They refer to the old picture.
        self.forget_targets();
    }

    /// Sets what shiny surfaces reflect. Without it they show the light from above and below. To
    /// change the brightness or the turn, set them again; that costs nothing.
    pub fn set_surroundings(&mut self, surroundings: Option<Surroundings>) {
        let view = |s: &Option<Surroundings>| s.as_ref().map(|s| s.view.clone());
        if view(&surroundings) != view(&self.surroundings) {
            // They refer to the old ones.
            self.forget_targets();
            self.new_surroundings = true;
        }
        self.surroundings = surroundings;
    }

    /// How much they light cel-shaded parts.
    fn toon_light(&self) -> f32 {
        self.surroundings.as_ref().map_or(0.0, |s| s.brightness * s.toon)
    }

    /// For the shader.
    fn reflected(&self) -> Vec4 {
        let numbers = |s: &Surroundings| Vec4::new(s.brightness, s.turn.cos(), s.turn.sin(), s.diffuse);
        self.surroundings.as_ref().map_or(Vec4::ZERO, numbers)
    }

    fn around(&self) -> &TextureView {
        self.surroundings.as_ref().map_or(&self.no_surroundings, |s| &s.view)
    }

    fn lamp_maps(&self) -> &TextureView {
        self.lamps.as_ref().map_or(&self.no_lamps, |l| l.all())
    }

    fn maps(&self) -> Maps<'_> {
        Maps {
            frame: &self.frame_buffer,
            near: &self.shadow_map,
            far: self.far_map.as_ref().unwrap_or(&self.no_depth),
            shadow_sampler: &self.shadow_sampler,
            surroundings: self.around(),
            sampler: &self.linear_sampler,
            lamps: self.lamp_maps(),
            no_lamps: &self.no_lamps,
            lamp_buffer: &self.lamp_buffer,
        }
    }

    pub(crate) fn props(&self, device: &wgpu::Device) -> &RoomPipelines {
        self.room_pipelines.get_or_init(|| RoomPipelines::new(device, self.samples))
    }

    /// The same as [`rehearse`](Self::rehearse) for [`GpuImages`](crate::GpuImages).
    #[doc(hidden)]
    pub fn rehearse_images(&self, device: &wgpu::Device) {
        let compresses =
            self.quality != Quality::High && Compression::of(device.features()) == Some(Compression::Bc7);
        self.image_pipelines.get_or_init(|| ImagePipelines::new(device)).rehearse(compresses);
    }

    /// The quality this renderer was made with.
    pub fn quality(&self) -> Quality {
        self.quality
    }

    /// Bytes of GPU memory used for the picture and the shadows, without the avatars.
    pub fn gpu_bytes(&self) -> u64 {
        let shadow = self.quality.shadow_size() as u64;
        let maps = 1 + self.room.is_some() as u64 + self.far_map.is_some() as u64;
        let lamps = self.lamps.as_ref().map_or(0, |l| l.gpu_bytes());
        maps * shadow * shadow * 2
            + lamps
            + self.targets.iter().chain(self.other_targets.iter().flatten()).map(|t| t.bytes).sum::<u64>()
    }

    /// For when something that they refer to is replaced. Those of other views may still be shown, so they go when
    /// their turn comes.
    fn forget_targets(&mut self) {
        self.targets = None;
        self.targets_age = self.targets_age.wrapping_add(1);
    }

    fn make_targets(
        &self,
        device: &wgpu::Device,
        size: (u32, u32),
        whole: (u32, u32),
        has: (bool, bool),
        layered: bool,
        format: TextureFormat,
    ) -> Targets {
        let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
        // What only one pass needs takes no memory on GPUs that draw in tiles.
        let in_pass = match !layered && has_transient() {
            true => TextureUsages::RENDER_ATTACHMENT | TextureUsages::TRANSIENT_ATTACHMENT,
            false => TextureUsages::RENDER_ATTACHMENT,
        };
        let samples = self.quality.samples();
        let color = texture(device, size, format, 1, usage);
        let scene_depth = has.0.then(|| texture(device, size, DEPTH, 1, usage));
        let levels = if has.1 { GLOW_LEVELS } else { 0 };
        let glow_size = |k: u32| ((whole.0 >> k).max(1), (whole.1 >> k).max(1));
        let glow: Vec<_> = (1..=levels).map(|k| texture(device, glow_size(k), COLOR, 1, usage)).collect();
        let post = |source: &TextureView, glow: &TextureView| {
            let resources = [
                self.post_buffer.as_entire_binding(),
                BindingResource::Sampler(&self.linear_sampler),
                BindingResource::TextureView(source),
                BindingResource::TextureView(glow),
                BindingResource::TextureView(self.picture.as_ref().unwrap_or(&self.white)),
            ];
            group(device, &self.post_layout, &resources)
        };
        let frame = [
            self.frame_buffer.as_entire_binding(),
            BindingResource::TextureView(&self.shadow_map),
            BindingResource::Sampler(&self.shadow_sampler),
            BindingResource::TextureView(scene_depth.as_ref().unwrap_or(&self.no_depth)),
            BindingResource::TextureView(self.around()),
            BindingResource::Sampler(&self.linear_sampler),
            BindingResource::TextureView(self.lamp_maps()),
            self.lamp_buffer.as_entire_binding(),
            BindingResource::TextureView(self.far_map.as_ref().unwrap_or(&self.no_depth)),
            BindingResource::TextureView(self.room.as_ref().map_or(&self.no_depth, |r| &r.map)),
        ];
        let pixels = size.0 as u64 * size.1 as u64;
        let glow_bytes: u64 = (1..=levels).map(|k| glow_size(k).0 as u64 * glow_size(k).1 as u64 * 8).sum();
        let per_color = if format == SMALL_COLOR { 4 } else { 8 };
        let own = if samples > 1 { pixels * samples as u64 * (per_color + 4) } else { pixels * 4 };
        let depth = texture(device, size, DEPTH, samples, in_pass);
        let multisampled = (samples > 1).then(|| texture(device, size, format, samples, in_pass));
        let owned = [&color, &depth].into_iter().chain(&scene_depth).chain(&multisampled).chain(&glow);
        let memory = self.keeper.keep(owned.map(Owned::from));
        Targets {
            size,
            whole,
            has,
            layered,
            format,
            frame_group: group(device, &self.frame_layout, &frame[..self.posing.frame_bindings()]),
            post_groups: std::iter::once(&color).chain(&glow).map(|v| post(v, &self.white)).collect(),
            finish_group: post(&color, glow.first().unwrap_or(&self.white)),
            multisampled,
            depth,
            color,
            scene_depth,
            glow,
            bytes: pixels * (per_color + if has.0 { 4 } else { 0 }) + own + glow_bytes,
            age: self.targets_age,
            _memory: memory,
        }
    }

    /// Draws the avatars into `view`, which is `size` pixels and gets fully
    /// overwritten.
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &TextureView,
        size: (u32, u32),
        scene: &Scene,
        avatars: &[&Avatar],
    ) {
        self.render_with_props(device, queue, view, size, scene, avatars, &[]);
    }

    /// Like [`Renderer::render`], together with rooms and props. They hide the
    /// avatars where they stand in front, and shade each other.
    #[allow(clippy::too_many_arguments)]
    pub fn render_with_props(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &TextureView,
        size: (u32, u32),
        scene: &Scene,
        avatars: &[&Avatar],
        props: &[&Model],
    ) {
        self.render_all(device, queue, Some(view), size, scene, avatars, props, None);
    }

    /// Without a `view`, only the part that avatars cover is drawn, for [`Renderer::render_apart`].
    #[allow(clippy::too_many_arguments)]
    fn render_all(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: Option<&TextureView>,
        whole: (u32, u32),
        scene: &Scene,
        avatars: &[&Avatar],
        props: &[&Model],
        mut layers: Option<&mut dyn FnMut(&mut Layer)>,
    ) -> Option<apart::Cut> {
        let whole = (whole.0.max(1), whole.1.max(1));
        let (style, lighting) = (&scene.style, &scene.lighting);
        let fine = self.quality != Quality::Low;
        let shadows = style.shadows && fine && !avatars.is_empty();
        let rim = fine && has_rim(scene);
        let glow = scene.glow.strength > 0.0 && fine && view.is_some();
        let has = (rim || view.is_none(), glow);
        if !props.is_empty() && self.room.is_none() {
            self.room = Some(Room::new(
                device,
                &self.keeper,
                self.props(device),
                self.maps(),
                self.quality.shadow_size(),
            ));
            // They refer to its shadow map.
            self.forget_targets();
        }
        let bounds: Vec<Bounds> = avatars.iter().map(|a| a.bounds).collect();
        let light = shadows.then_some(lighting.direction);
        // The engine may have a floor.
        let floor = !props.is_empty() || view.is_none();
        let crowd = Crowd::new(avatars, &scene.camera, whole, light, floor, scene.first_person);
        self.shown_nobody = crowd.seen.is_empty();
        let mut view_proj = scene.camera.view_projection(whole);
        let whole_part = apart::Cut { origin: (0, 0), size: whole };
        // Nothing but avatars leaves the rest of the picture empty, which then needs no memory. Props
        // and layers can be anywhere.
        let part = if props.is_empty() && layers.is_none() {
            let seen: Vec<Bounds> = crowd.seen.iter().map(|s| s.avatar.reach).collect();
            let outline = crowd.seen.iter().map(|s| s.avatar.outline_pixels(style, whole.1));
            let now = self.targets.as_ref().filter(|t| t.whole == whole).map(|t| t.size);
            apart::Cut::around(&seen, view_proj, whole, now, outline.fold(0.0, f32::max), view.is_some())
        } else {
            whole_part
        };
        let size = part.size;
        if part != whole_part {
            view_proj = part.matrix(whole) * view_proj;
        }
        let cut = view.is_none().then_some(part);
        let closest = light.and_then(|light| crowd.closest(&bounds, &scene.camera, light));
        let mut rebind = std::mem::take(&mut self.new_surroundings);
        if closest.is_some() && self.far_map.is_none() {
            let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
            let size = self.quality.shadow_size();
            let map = texture(device, (size, size), SHADOW, 1, usage);
            self.memory.add([Owned::from(&map)]);
            self.far_map = Some(map);
            self.forget_targets();
            rebind = true;
        }
        let lamps = match style.lamp_shadows && fine {
            true => lamps::Plan::new(&lighting.lights, &crowd.seen, !props.is_empty()),
            false => lamps::Plan::default(),
        };
        rebind |= self.fit_lamps(device, &lamps);
        let lamp_casters = lamps.casters(avatars, self.lamps.as_ref().map_or(1, |l| l.side()));
        if rebind && let Some(mut room) = self.room.take() {
            room.bind(device, self.props(device), self.maps());
            self.room = Some(room);
        }
        // Rim light needs the depth before the picture, and props are not in it.
        let leaves_depth =
            self.leaves_depth && view.is_none() && !rim && props.is_empty() && self.quality.samples() > 1;
        let layered = layers.is_some() || leaves_depth;
        // Props and lines are only made for the usual colors.
        let is_small = view.is_none() && self.is_small(style) && props.is_empty() && self.lines.is_none();
        let format = if is_small { SMALL_COLOR } else { COLOR };
        let fits = |t: &Targets| {
            (t.size, t.whole, t.has, t.layered, t.format) == (size, whole, has, layered, format)
        };
        if !self.targets.as_ref().is_some_and(fits) {
            // Free the old ones first, so that a change does not need both at once.
            self.targets = None;
            self.targets = Some(self.make_targets(device, size, whole, has, layered, format));
        }
        let Some(targets) = &self.targets else { return cut };
        let mut room = self.room.take();

        let group = closest.as_deref().unwrap_or(&bounds);
        let (mut near, mut far_shadow) = (ShadowView::around(group, lighting.direction), None);
        if let Some(room) = &mut room {
            (near, far_shadow) = room.plan(group, &bounds, props, scene, style.shadows && fine);
        }
        let shadow_size = self.quality.shadow_size() as f32;
        let mut casters = crowd.casters.clone();
        let mut far = closest.is_some().then(|| {
            // Whoever stands in the light of the closest avatars must be in their map, and whoever
            // stands in their shadow must not be behind its end.
            casters.retain(|s| overlaps(near.view_proj, s.avatar.reach));
            let view_proj = near.view_proj;
            near.cover(crowd.seen.iter().map(|s| s.avatar.reach).filter(|b| overlaps(view_proj, *b)));
            near.cover(casters.iter().map(|s| s.avatar.reach));
            ShadowView::around(&crowd.bounds(), lighting.direction)
        });
        let objects = self.objects.as_ref().filter(|o| shadows && view.is_none() && o.are_there());
        // A map is good for several pictures while avatars hardly move. Nobody says when
        // something else does.
        let reshaped = crowd.casters.iter().any(|s| s.avatar.is_reshaped());
        let kept = self.kept_shadows.take().filter(|_| shadows && !reshaped);
        let casters = coarser(&casters, near.extent / shadow_size);
        let far_casters = far.map(|far| coarser(&crowd.casters, far.extent / shadow_size));
        let mut keeps = false;
        if shadows && props.is_empty() && objects.is_none() {
            let all = casters.iter().chain(far_casters.iter().flatten());
            let mut now = shadows::Kept::new(near, far, lighting.direction, all);
            let pixel = crowd.casters.iter().map(|s| meters_per_pixel(s.avatar.bounds, &scene.camera, whole));
            let pixel = pixel.fold(f32::INFINITY, f32::min);
            keeps = kept.is_some_and(|kept| now.can_stay(kept, shadow_size, pixel));
            (near, far) = (now.near, now.far);
            self.kept_shadows = Some(now);
        }
        if let Some(room) = &room {
            room.write(queue, &near, far_shadow.as_ref(), avatars, props, scene);
        }
        self.shown_shadow = (shadows && view.is_none()).then(|| {
            let matrix = far.as_ref().unwrap_or(&near).view_proj;
            let boxes = crowd.seen.iter().chain(&crowd.casters).map(|s| s.avatar.reach);
            // Props can be anywhere.
            let part = match props {
                [] => apart::lit_part(boxes, matrix, self.quality.shadow_size()),
                _ => (Vec2::ZERO, Vec2::ONE),
            };
            (far.is_some(), matrix, part)
        });
        let rgb = |c: [f32; 3], w: f32| Vec4::new(c[0], c[1], c[2], w);
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        let covers = |view: Option<ShadowView>| {
            let numbers = |v: ShadowView| Vec4::new(1.0, 1.0 / shadow_size, v.extent / shadow_size, 0.0);
            (view.map_or(Mat4::IDENTITY, |v| v.view_proj), view.map_or(Vec4::ZERO, numbers))
        };
        let (far_view_proj, far_numbers) = covers(far);
        let (room_view_proj, room_shadow) = covers(far_shadow);
        let mut frame = FrameUniform {
            far_view_proj,
            far_shadow: far_numbers,
            room_view_proj,
            room_shadow,
            surroundings: self.reflected(),
            ..FrameUniform::new(scene, view_proj, whole, near, shadow_size, (shadows, rim))
        };
        frame.origin.z = part.origin.0 as f32;
        frame.origin.w = part.origin.1 as f32;
        frame.sky.w = self.toon_light();
        if let (true, Some(exposure)) = (is_small, self.apart_film) {
            frame.key_direction.w = 1.0 + exposure.max(1e-4);
        }
        self.write_lamps(queue, &lamps, &mut frame);
        if let Some(room) = room.as_mut().filter(|_| !lamps.is_empty()) {
            self.fit_room_lamps(device, queue, &lamps, room);
        }
        queue.write_buffer(&self.frame_buffer, 0, bytes_of(&frame));
        if far.is_some() {
            frame.light_view_proj = far_view_proj;
            queue.write_buffer(&self.far_frame_buffer, 0, bytes_of(&frame));
        }
        if let Some(objects) = objects {
            objects.write(queue, [Some(near.view_proj), far.map(|far| far.view_proj)]);
        }
        let (top, bottom) = match scene.background {
            Background::Transparent => (Vec4::ZERO, Vec4::ZERO),
            Background::Color(c) => (rgb(c, 1.0), rgb(c, 1.0)),
            Background::Gradient(top, bottom) => (rgb(top, 1.0), rgb(bottom, 1.0)),
            Background::Picture => (Vec4::ONE, Vec4::ONE),
        };
        let picture = self.picture.as_ref().filter(|_| scene.background == Background::Picture);
        let mut picture = picture.map_or(Vec4::ZERO, |picture| {
            let (width, height) = (picture.texture().width() as f32, picture.texture().height() as f32);
            let wider = (whole.0 as f32 / whole.1 as f32) / (width / height);
            Vec4::new(wider.min(1.0), (1.0 / wider).min(1.0), 1.0, 0.0)
        });
        picture.w = style.film.map_or(0.0, |exposure| exposure.max(1e-4));
        let strength = if glow { scene.glow.strength } else { 0.0 };
        let protect = flag(style.protect_highlights);
        let post = [
            Vec4::new(strength, scene.glow.threshold, protect, flag(self.srgb_output)),
            top,
            bottom,
            picture,
            part.place(whole),
            Vec4::new(flag(style.web_mixing), 0.0, 0.0, 0.0),
        ];
        queue.write_buffer(&self.post_buffer, 0, cast_slice(&post));
        let mut encoder = device.create_command_encoder(&Default::default());
        let soften = Self::softening(style);
        self.pose(
            queue,
            &mut encoder,
            crowd
                .seen
                .iter()
                .chain(crowd.casters.iter().filter(|_| !keeps))
                .chain(lamp_casters.iter().flatten()),
            soften,
        );
        let pipelines = self.room_pipelines.get();
        if shadows && !keeps {
            let all = [(None, DepthOf::Shadow)];
            let group = &self.early_group;
            let mut pass = Self::begin_early(&mut encoder, &self.shadow_map, LoadOp::Clear(1.0));
            if let Some(objects) = objects {
                objects.draw(&mut pass, 0);
            }
            self.draw_depth(&mut pass, &all, &casters, group);
            if let (Some(room), Some(pipelines)) = (&room, pipelines) {
                room.draw_near_shadows(&mut pass, pipelines, &near, props);
            }
        }
        if let (Some(map), Some(casters)) = (&self.far_map, far_casters.filter(|_| !keeps)) {
            let maps = [(None, DepthOf::Shadow)];
            let mut pass = Self::begin_early(&mut encoder, map, LoadOp::Clear(1.0));
            if let Some(objects) = objects {
                objects.draw(&mut pass, 1);
            }
            self.draw_depth(&mut pass, &maps, &casters, &self.far_early_group);
        }
        if let (Some(room), Some(pipelines), Some(shadow)) = (&room, pipelines, &far_shadow) {
            room.draw_room_shadows(&mut encoder, pipelines, shadow, props);
        }
        self.draw_lamps(&mut encoder, &lamps, &lamp_casters, room.as_ref().zip(pipelines), props);
        if let Some(scene_depth) = targets.scene_depth.as_ref().filter(|_| !leaves_depth) {
            let maps = [(None, DepthOf::Depth)];
            self.draw_early(
                &mut encoder,
                scene_depth,
                LoadOp::Clear(0.0),
                &maps,
                &crowd.seen,
                &self.early_group,
            );
        }
        if let Some(layers) = &mut layers {
            targets.begin_layers(&mut encoder);
            layers(&mut targets.layer(&mut encoder, Place::Behind, view_proj));
        }
        let things = (props, room.as_ref());
        self.draw_scene(
            &mut encoder,
            targets,
            scene,
            view_proj,
            &crowd.seen,
            things,
            (layers.is_some(), leaves_depth),
        );
        if let Some(layers) = &mut layers {
            layers(&mut targets.layer(&mut encoder, Place::Front, view_proj));
            targets.end_layers(&mut encoder);
        }
        let clear = LoadOp::Clear(wgpu::Color::TRANSPARENT);
        if glow {
            let levels = &targets.glow;
            fullscreen(&mut encoder, &levels[0], clear, &self.bright, &targets.post_groups[0]);
            for k in 1..levels.len() {
                fullscreen(&mut encoder, &levels[k], clear, &self.shrink, &targets.post_groups[k]);
            }
            for k in (0..levels.len() - 1).rev() {
                let source = &targets.post_groups[k + 2];
                fullscreen(&mut encoder, &levels[k], LoadOp::Load, &self.grow, source);
            }
        }
        if let Some(view) = view {
            fullscreen(&mut encoder, view, clear, &self.finish, &targets.finish_group);
        }
        queue.submit([encoder.finish()]);
        self.room = room;
        self.left_depth = leaves_depth;
        cut
    }

    /// How much to calm the shading on faces.
    fn softening(style: &crate::Style) -> f32 {
        if style.extras { style.soft_face.clamp(0.0, 1.0) } else { 0.0 }
    }

    /// Moves the vertices of all avatars that have changed since the last picture.
    fn pose<'a>(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        avatars: impl Iterator<Item = &'a Shown<'a>>,
        soften: f32,
    ) {
        let mut meshes = Vec::new();
        for Shown { avatar, level, .. } in avatars {
            let count = avatar.vertices(*level);
            let mut posed = avatar.posed_state.lock().unwrap_or_else(PoisonError::into_inner);
            if posed.count >= count && posed.soften == soften {
                continue;
            }
            *posed = Posed { count, soften };
            let settings = avatar.mesh.settings(count, soften);
            queue.write_buffer(&avatar.pose_params, 0, bytes_of(&settings));
            meshes.push((&avatar.mesh, count));
        }
        self.posing.run(encoder, &meshes);
    }

    /// Depth only: for the shadow map, for finding the avatar's edges, or to
    /// know what is visible. Each set of pipelines draws the materials that
    /// are double-sided or not, or all of them.
    fn draw_early<'a>(
        &self,
        encoder: &'a mut wgpu::CommandEncoder,
        view: &TextureView,
        load: LoadOp<f32>,
        maps: &[(Option<bool>, DepthOf)],
        avatars: &[Shown],
        frame_group: &wgpu::BindGroup,
    ) -> wgpu::RenderPass<'a> {
        let mut pass = Self::begin_early(encoder, view, load);
        self.draw_depth(&mut pass, maps, avatars, frame_group);
        pass
    }

    fn begin_early<'a>(
        encoder: &'a mut wgpu::CommandEncoder,
        view: &TextureView,
        load: LoadOp<f32>,
    ) -> wgpu::RenderPass<'a> {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            depth_stencil_attachment: depth_attachment(view, load, StoreOp::Store),
            ..Default::default()
        })
    }

    /// Draws what [`Renderer::draw_early`] does into a pass that has already begun.
    fn draw_depth(
        &self,
        pass: &mut wgpu::RenderPass,
        maps: &[(Option<bool>, DepthOf)],
        avatars: &[Shown],
        frame_group: &wgpu::BindGroup,
    ) {
        pass.set_bind_group(0, frame_group, &[]);
        for Shown { avatar, level, own } in avatars {
            let mut bound = avatar.bind(pass);
            for (sided, map) in maps {
                let parts = avatar.solid(*level, *own, *sided);
                if !parts.is_empty() {
                    pass.set_pipeline(&self.usual.early(*map).solid);
                }
                for part in parts {
                    avatar.draw(pass, &mut bound, Needs::Places, &part);
                }
            }
            for (sided, map) in maps {
                let wanted = |m: &DrawMaterial| m.needs_pixels() && sided.is_none_or(|s| s == m.double_sided);
                let mut last = None;
                for (part, material) in avatar.visible(*level, *own).filter(|(_, m)| wanted(m)) {
                    let pipeline = &self.usual.of(material).early(*map).cutout;
                    if last.replace(std::ptr::from_ref(pipeline)) != Some(std::ptr::from_ref(pipeline)) {
                        pass.set_pipeline(pipeline);
                    }
                    pass.set_bind_group(1, &material.group, &[]);
                    avatar.draw(pass, &mut bound, Needs::All, &part);
                }
            }
        }
    }

    /// Whether to find out what is visible before shading it. One more pass over
    /// all triangles costs time too, and saves more only if shading is expensive, as with body
    /// shadows, or with the many lookups that shadows need without the crisp edges of the extras.
    fn visible_first(&self, style: &crate::Style) -> bool {
        let body_shadow = style.body_shadow.is_some_and(|s| s.softness > 0.0);
        self.quality != Quality::Low && style.shadows && (body_shadow || !style.extras)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_scene(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        targets: &Targets,
        scene: &Scene,
        view_proj: Mat4,
        avatars: &[Shown],
        (props, room): (&[&Model], Option<&Room>),
        (layered, leaves_depth): (bool, bool),
    ) {
        let (view, resolve_target, store) = match &targets.multisampled {
            Some(multisampled) if !layered => (multisampled, Some(&targets.color), StoreOp::Discard),
            Some(multisampled) => (multisampled, None, StoreOp::Store),
            None => (&targets.color, None, StoreOp::Store),
        };
        let visible_first = self.visible_first(&scene.style);
        let load = if layered { LoadOp::Load } else { LoadOp::Clear(0.0) };
        let load_color = if layered { LoadOp::Load } else { LoadOp::Clear(wgpu::Color::TRANSPARENT) };
        let store_depth = if layered || leaves_depth { StoreOp::Store } else { StoreOp::Discard };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("oxivrm scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target,
                ops: wgpu::Operations { load: load_color, store },
            })],
            depth_stencil_attachment: depth_attachment(&targets.depth, load, store_depth),
            ..Default::default()
        });
        self.draw_in(
            &mut pass,
            targets.format == SMALL_COLOR,
            &targets.frame_group,
            visible_first,
            scene,
            view_proj,
            avatars,
            (props, room),
        );
    }

    /// Draws avatars and props into a pass that has already begun. `visible_first` says whether
    /// to draw only the depth of the avatars before anything else. A pass of its own for that would
    /// make GPUs that work in tiles write all depth to memory and read it again.
    #[allow(clippy::too_many_arguments)]
    fn draw_in(
        &self,
        pass: &mut wgpu::RenderPass,
        is_small: bool,
        frame_group: &wgpu::BindGroup,
        visible_first: bool,
        scene: &Scene,
        view_proj: Mat4,
        avatars: &[Shown],
        (props, room): (&[&Model], Option<&Room>),
    ) {
        if visible_first {
            let first = [false, true].map(|sided| (Some(sided), DepthOf::First { is_small, sided }));
            self.draw_depth(pass, &first, avatars, frame_group);
        }
        let room = room.zip(self.room_pipelines.get());
        if let Some((room, pipelines)) = room {
            room.draw(pass, pipelines, Look::Holdout, view_proj, props);
        }
        pass.set_bind_group(0, frame_group, &[]);
        #[derive(Clone, Copy)]
        enum Step {
            Surface,
            SoftEdge,
            Outline,
        }
        // Soft edges mix with what is behind them, so that must be there first.
        for step in [Step::Surface, Step::SoftEdge, Step::Outline] {
            let wanted = |m: &DrawMaterial| match step {
                Step::Surface => !m.blend,
                Step::SoftEdge => visible_first && m.cutout && !m.blend && scene.style.extras,
                Step::Outline => !m.blend && m.outline,
            };
            for Shown { avatar, level, own } in avatars {
                let mut bound = avatar.bind(pass);
                for (part, material) in avatar.visible(*level, *own).filter(|(_, m)| wanted(m)) {
                    let (blending, sided) = (Blending::of(material) as usize, material.double_sided as usize);
                    let pictured = self.usual.of(material).pictured(is_small);
                    let shaded = &pictured.shaded[usize::from(material.neck)];
                    pass.set_pipeline(match step {
                        Step::Surface if visible_first && material.cutout => &shaded.inside[sided],
                        Step::Surface => &shaded.surface[blending][sided],
                        Step::SoftEdge => &shaded.soft_edge[sided],
                        Step::Outline => &pictured.outline[blending],
                    });
                    pass.set_bind_group(1, &material.group, &[]);
                    avatar.draw(pass, &mut bound, Needs::All, &part);
                }
            }
        }
        if let Some((room, pipelines)) = room {
            room.draw(pass, pipelines, Look::Solid, view_proj, props);
            room.draw(pass, pipelines, Look::Cutout, view_proj, props);
        }

        // See-through parts need everything behind them to be there already.
        enum SeeThrough<'a> {
            Avatar(&'a Shown<'a>),
            Prop(&'a Model, &'a ModelDraw, &'a ModelMaterial),
        }
        let depth = |bounds: Bounds| scene.camera.view.transform_point3((bounds.0 + bounds.1) * 0.5).z;
        let avatars = avatars.iter().map(|a| (depth(a.avatar.bounds), SeeThrough::Avatar(a)));
        let props = props.iter().flat_map(|p| p.visible().map(move |(d, m)| (p, d, m)));
        let props =
            props.filter(|(_, d, m)| Look::of(d, m) == Look::SeeThrough && overlaps(view_proj, d.bounds));
        let mut far_to_near: Vec<_> =
            avatars.chain(props.map(|(p, d, m)| (depth(d.bounds), SeeThrough::Prop(p, d, m)))).collect();
        far_to_near.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, item) in far_to_near {
            let Shown { avatar, level, own } = match item {
                SeeThrough::Avatar(shown) => shown,
                SeeThrough::Prop(prop, draw, material) => {
                    let Some((room, pipelines)) = room else { continue };
                    room.begin(pass, prop);
                    pass.set_pipeline(
                        &pipelines.surface[Look::SeeThrough as usize][material.double_sided as usize],
                    );
                    draw_model(pass, draw, material);
                    continue;
                }
            };
            pass.set_bind_group(0, frame_group, &[]);
            let mut bound = avatar.bind(pass);
            for (part, material) in avatar.visible(*level, *own).filter(|(_, m)| m.blend) {
                let blending = Blending::of(material) as usize;
                pass.set_bind_group(1, &material.group, &[]);
                let pictured = self.usual.of(material).pictured(is_small);
                let shaded = &pictured.shaded[usize::from(material.neck)];
                pass.set_pipeline(&shaded.surface[blending][material.double_sided as usize]);
                avatar.draw(pass, &mut bound, Needs::All, &part);
                if material.outline {
                    pass.set_pipeline(&pictured.outline[blending]);
                    avatar.draw(pass, &mut bound, Needs::All, &part);
                }
            }
        }
        if let Some(lines) = &self.lines {
            pass.set_bind_group(0, frame_group, &[]);
            lines.draw(pass);
        }
    }
}

pub(crate) fn depth_attachment(
    view: &TextureView,
    load: LoadOp<f32>,
    store: StoreOp,
) -> Option<wgpu::RenderPassDepthStencilAttachment<'_>> {
    let depth_ops = Some(wgpu::Operations { load, store });
    Some(wgpu::RenderPassDepthStencilAttachment { view, depth_ops, stencil_ops: None })
}

fn fullscreen(
    encoder: &mut wgpu::CommandEncoder,
    view: &TextureView,
    load: LoadOp<wgpu::Color>,
    pipeline: &RenderPipeline,
    group: &wgpu::BindGroup,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load, store: StoreOp::Store },
        })],
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..3, 0..1);
}

/// 2 divided by the height of the picture, in meters, at a distance of one meter.
pub(crate) fn zoom(camera: &Camera) -> f32 {
    if let Some(height) = camera.orthographic {
        return 2.0 / height.abs().max(1e-3);
    }
    1.0 / (camera.fov.clamp(0.01, 3.1) * 0.5).tan()
}

/// How deep a picture without perspective is, in meters.
const DEPTH_RANGE: f32 = 1000.0;

/// Reversed depth, with a perspective without a far limit.
pub(crate) fn projection(camera: &Camera, size: (u32, u32)) -> Mat4 {
    let zoom = zoom(camera);
    let aspect = size.0 as f32 / size.1 as f32;
    if camera.orthographic.is_some() {
        let depth = 1.0 / DEPTH_RANGE;
        return Mat4::from_cols(
            Vec4::new(zoom / aspect, 0.0, 0.0, 0.0),
            Vec4::new(0.0, zoom, 0.0, 0.0),
            Vec4::new(0.0, 0.0, depth, 0.0),
            Vec4::new(camera.shift.x, camera.shift.y, 1.0 + camera.near * depth, 1.0),
        );
    }
    Mat4::from_cols(
        Vec4::new(zoom / aspect, 0.0, 0.0, 0.0),
        Vec4::new(0.0, zoom, 0.0, 0.0),
        Vec4::new(-camera.shift.x, -camera.shift.y, 0.0, -1.0),
        Vec4::new(0.0, 0.0, camera.near, 0.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BodyShadow, Glow, RimLight};

    fn made(renderer: &Renderer) -> usize {
        renderer.all().filter(|pipeline| pipeline.is_ready()).count()
    }

    /// Some drivers write out every call in full. Twice as many made avatars show 0.4 s later. `NECK`
    /// leaves only one of the first and third in a pipeline.
    #[test]
    fn long_lookups_are_in_a_pipeline_once() {
        let shader = include_str!("shaders/avatar.wgsl");
        for (name, calls) in [("shadow_at", 2), ("key_open", 1), ("lamp_shadow", 2), ("lamp_open", 2)] {
            let all =
                shader.matches(&format!(" {name}(")).count() + shader.matches(&format!("({name}(")).count();
            assert_eq!(all - 1, calls, "{name}");
        }
    }

    #[test]
    fn body_shadows_look_in_every_direction_first() {
        let shader = include_str!("shaders/avatar.wgsl");
        let start = shader.find("fn body_shadow_at").unwrap();
        let first = &shader[start..start + shader[start..].find("if (lit <= 0.0").unwrap()];
        let lists = first.split("wide * vec4f(").skip(1).map(|rest| rest.split(')').next().unwrap());
        let lists: Vec<Vec<f32>> =
            lists.map(|list| list.split(", ").map(|n| n.parse().unwrap()).collect()).collect();
        let points = lists.chunks(2).flat_map(|xy| xy[0].iter().zip(&xy[1]));
        let mut angles: Vec<f32> = points.map(|(x, y)| y.atan2(*x).to_degrees()).collect();
        angles.sort_by(f32::total_cmp);
        assert_eq!(angles.len(), 8);
        // Otherwise shadows get steps where an edge passes between them.
        angles.push(angles[0] + 360.0);
        assert!(angles.windows(2).all(|pair| pair[1] - pair[0] < 60.0), "{angles:?}");
    }

    #[test]
    fn pictures_need_nothing_that_was_not_prepared() {
        // The Bevy version of this crate is in a deeper folder.
        let folders = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).ancestors();
        let file = folders.skip(2).find_map(|f| std::fs::read(f.join("avatars/sample-a.vrm")).ok());
        let (Some((device, queue)), Some(file)) = (crate::images::tests::gpu(), file) else {
            let missing = "no GPU or software renderer, or no avatars: run scripts/fetch-avatars.sh";
            assert!(std::env::var_os("SKIP_MISSING").is_some(), "{missing}");
            return;
        };
        let gltf = oxivrm::Gltf::from_vec(file).unwrap();
        let vrm = Vrm::from_gltf(&gltf).unwrap();
        let format = TextureFormat::Rgba8Unorm;
        let view = texture(&device, (64, 64), format, 1, TextureUsages::RENDER_ATTACHMENT);
        let camera = Camera::look_at(Vec3::new(0.0, 1.0, 4.0), Vec3::Y);
        let plain = Scene { camera, ..Scene::default() };
        let mut rich = plain.clone();
        rich.style.extras = true;
        rich.style.shadows = true;
        rich.style.body_shadow = Some(BodyShadow { softness: 0.02, ..Default::default() });
        rich.glow = Glow { strength: 0.5, ..Default::default() };
        rich.lighting.rim = RimLight { width: 0.01, color: [1.0; 3] };
        for quality in [Quality::Low, Quality::Medium] {
            for (scene, neck_shadow) in [(&plain, 1.0), (&rich, 1.0), (&rich, 0.5)] {
                let mut renderer = Renderer::new(&device, &queue, format, quality);
                let loader = renderer.loader(&device, &queue).neck_shadow(neck_shadow);
                let avatar = loader.load(&gltf, &vrm).unwrap();
                assert_eq!(made(&renderer), 0);
                renderer.rehearse(scene, &vrm.materials, neck_shadow);
                assert_eq!(made(&renderer), 0);
                renderer.prepare_with_neck_shadow(scene, &vrm, neck_shadow);
                let prepared = made(&renderer);
                assert!(prepared > 0);
                renderer.render(&device, &queue, &view, (64, 64), scene, &[&avatar]);
                assert_eq!(made(&renderer), prepared, "{quality:?}");
                renderer.prepare_all();
                assert_eq!(made(&renderer), renderer.all().count());
            }
        }
    }
}
