//! Draws rooms and props next to the avatars, and fits the shadow maps.
//!
//! There are two shadow maps. The near one follows the avatars and is redrawn
//! every frame, with everything that can shade them. The other covers the whole
//! room, and is only redrawn when something in it or the light has moved.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable, bytes_of};
use glam::{Mat4, Vec3, Vec4};
use wgpu::{
    BindGroupLayout, BindingResource, BindingType, BufferUsages, CompareFunction, RenderPipeline,
    ShaderStages, StoreOp, TextureUsages, TextureView,
};

use crate::{
    Avatar, Background, Model, Scene,
    avatar::BODY_BALLS,
    lazy::Lazy,
    memory::{Keeper, Memory, Owned},
    posing,
    prop::{Bounds, EMPTY, Foot, ModelDraw, ModelMaterial, PLACE_SIZE, SLOTS, VERTEX_SIZE, corners, union},
    renderer::{COLOR, DEPTH, SHADOW, depth_attachment, group, layout, texture},
    scene,
};

/// Two whole bodies. With more avatars, only those closest to the camera get contact shadows.
const BALLS: usize = 2 * BODY_BALLS;
/// How many small props can have contact shadows at once. Those that look largest go first.
const FEET: usize = 32;
/// Half the width of the part of a large world that has shadows, in meters.
const REACH: f32 = 12.0;
/// How many frames a prop must stay in place before it counts as part of the room.
const SETTLED: u32 = 10;
/// A moving prop up to this size and this close to an avatar belongs to it, in meters.
const CARRIED: f32 = 2.0;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct RoomUniform {
    view_proj: Mat4,
    /// The last part is the exponent that turns the share of light on a holdout into linear light.
    shadow: Vec4,
    /// How many balls there are, how dark they make props, the softness of shadows,
    /// and how many feet there are.
    contact: Vec4,
    low: Vec4,
    high: Vec4,
    balls: [Vec4; BALLS],
    feet_low: Vec4,
    feet_high: Vec4,
    feet: [Foot; FEET],
}

/// How a part of a prop is drawn.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Look {
    Solid,
    Cutout,
    SeeThrough,
    /// Hides what is behind it and is invisible itself.
    Holdout,
}

impl Look {
    const ALL: [Self; 4] = [Self::Solid, Self::Cutout, Self::SeeThrough, Self::Holdout];

    pub fn of(draw: &ModelDraw, material: &ModelMaterial) -> Self {
        match () {
            _ if draw.holdout => Self::Holdout,
            _ if material.blend => Self::SeeThrough,
            _ if material.cutout => Self::Cutout,
            _ => Self::Solid,
        }
    }

    fn fragment(self) -> &'static str {
        match self {
            Self::Solid => "prop_solid",
            Self::Cutout => "prop_cut",
            Self::SeeThrough => "prop_see_through",
            Self::Holdout => "prop_holdout",
        }
    }
}

pub(crate) struct RoomPipelines {
    frame_layout: BindGroupLayout,
    pub material_layout: BindGroupLayout,
    /// By [`Look`], then by double-sided or not.
    pub surface: [[Lazy<RenderPipeline>; 2]; 4],
    /// By cut-out or not, then by double-sided or not.
    shadow: [[Lazy<RenderPipeline>; 2]; 2],
}

impl RoomPipelines {
    pub fn new(device: &wgpu::Device, samples: u32) -> Self {
        let uniform = BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let image = |sample_type| BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let depth = image(wgpu::TextureSampleType::Depth);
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
        let filtering = BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let comparison = BindingType::Sampler(wgpu::SamplerBindingType::Comparison);
        let both = ShaderStages::VERTEX_FRAGMENT;
        let frame_layout = layout(
            device,
            both,
            &[uniform, depth, depth, comparison, uniform, uniform, depth, cube, filtering, depths, uniform],
        );
        let mut types = vec![uniform];
        types.extend([image(wgpu::TextureSampleType::Float { filterable: true }); SLOTS]);
        types.extend([filtering; SLOTS]);
        let material_layout = layout(device, ShaderStages::FRAGMENT, &types);
        let pipeline_layout = |layouts: &[Option<&BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("oxivrm props"),
                bind_group_layouts: layouts,
                immediate_size: 0,
            })
        };
        let full_layout = pipeline_layout(&[Some(&frame_layout), Some(&material_layout)]);
        let plain_layout = pipeline_layout(&[Some(&frame_layout)]);
        let shader = posing::shader(
            device,
            "prop.wgsl",
            include_str!("shaders/prop.wgsl"),
            include_str!("shaders/prop_webgl.wgsl"),
        );
        let make = |look: Option<Look>, fragment: Option<&'static str>, double_sided: bool| {
            let layout = if fragment.is_some() { &full_layout } else { &plain_layout }.clone();
            let (device, shader) = (device.clone(), shader.clone());
            Lazy::new(move || {
                let vertex =
                    wgpu::vertex_attr_array![0 => Float32x3, 1 => Snorm16x2, 2 => Unorm8x4, 3 => Float32x4];
                let place =
                    wgpu::vertex_attr_array![4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4];
                let buffer = |array_stride, step_mode, attributes| {
                    Some(wgpu::VertexBufferLayout { array_stride, step_mode, attributes })
                };
                let buffers = [
                    buffer(VERTEX_SIZE, wgpu::VertexStepMode::Vertex, &vertex[..]),
                    buffer(PLACE_SIZE, wgpu::VertexStepMode::Instance, &place[..]),
                ];
                // Shadows have no look.
                let see_through = look == Some(Look::SeeThrough);
                let target = [Some(wgpu::ColorTargetState {
                    format: COLOR,
                    blend: see_through.then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })];
                let vertex = if look.is_some() { "prop_vertex" } else { "prop_shadow" };
                let samples = if look.is_some() { samples } else { 1 };
                let constants = [("samples", f64::from(samples))];
                let constants = if look == Some(Look::Cutout) && !posing::needs_textures(&device) {
                    &constants[..]
                } else {
                    &[]
                };
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(fragment.unwrap_or(vertex)),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some(vertex),
                        compilation_options: Default::default(),
                        buffers: &buffers,
                    },
                    primitive: wgpu::PrimitiveState {
                        cull_mode: (!double_sided).then_some(wgpu::Face::Back),
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: if look.is_some() { DEPTH } else { SHADOW },
                        depth_write_enabled: Some(!see_through),
                        // In the picture depth is reversed, as for avatars.
                        depth_compare: Some(match look {
                            Some(_) => CompareFunction::GreaterEqual,
                            None => CompareFunction::LessEqual,
                        }),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
                    fragment: fragment.map(|entry| wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(entry),
                        compilation_options: wgpu::PipelineCompilationOptions {
                            constants,
                            ..Default::default()
                        },
                        targets: if look.is_some() { &target } else { &[] },
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            })
        };
        let surface =
            Look::ALL.map(|look| [false, true].map(|double| make(Some(look), Some(look.fragment()), double)));
        // Only the side toward the light casts a shadow. A wall that is open to the
        // outside, as in a doll's house, lets the light in.
        let shadow = [None, Some("prop_cutout")]
            .map(|fragment| [false, true].map(|double| make(None, fragment, double)));
        Self { frame_layout, material_layout, surface, shadow }
    }
}

/// What a shadow map sees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ShadowView {
    pub view_proj: Mat4,
    /// Width in meters.
    pub extent: f32,
}

impl ShadowView {
    /// Fits everything in the boxes, at the same size from every side.
    pub fn around(bounds: &[Bounds], direction: Vec3) -> Self {
        let (low, high) = bounds.iter().copied().fold(EMPTY, union);
        let (low, high) =
            if low.is_finite() && high.is_finite() { (low, high) } else { (Vec3::ZERO, Vec3::ONE) };
        let radius = (high - low).length() * 0.5;
        let direction = direction.normalize_or(Vec3::Y);
        let eye = (low + high) * 0.5 + direction * radius;
        let scale =
            Mat4::from_cols(Vec4::X / radius, Vec4::Y / radius, Vec4::NEG_Z / (2.0 * radius), Vec4::W);
        Self { view_proj: scale * scene::look_at(eye, -direction), extent: 2.0 * radius }
    }

    /// Whether a map of `size` pixels per side for this view can still be used for the other one.
    pub fn is_close_to(&self, other: &Self, size: f32) -> bool {
        // There is room for more than this around avatars.
        const PIXELS: f32 = 8.0;
        let to_other = other.view_proj * self.view_proj.inverse();
        (0..8).all(|i| {
            let side = |bit: i32| if i >> bit & 1 == 0 { -1.0 } else { 1.0 };
            let corner = Vec3::new(side(0), side(1), (side(2) + 1.0) * 0.5);
            let off = (to_other.transform_point3(corner) - corner).abs();
            off.x.max(off.y) <= PIXELS * 2.0 / size && off.z <= 0.01
        })
    }

    /// Fits one box tightly, and in depth also everything in `casters`.
    fn tight(bounds: Bounds, casters: Bounds, direction: Vec3) -> Self {
        let view = scene::look_at(Vec3::ZERO, -direction.normalize_or(Vec3::Y));
        let seen = |bounds| {
            corners(bounds).map(|c| view.transform_point3(c)).into_iter().fold(EMPTY, |a, p| union(a, (p, p)))
        };
        let ((low, high), depth) = (seen(bounds), seen(union(bounds, casters)));
        let middle = (low + high) * 0.5;
        // A little room for soft edges.
        let half = ((high - low).truncate().max_element() * 0.51).max(0.1);
        let (near, far) = (-depth.1.z - 0.01, -depth.0.z + 0.01);
        let scale = 1.0 / (far - near);
        let fit = Mat4::from_cols(
            Vec4::X / half,
            Vec4::Y / half,
            Vec4::NEG_Z * scale,
            Vec4::new(-middle.x / half, -middle.y / half, -near * scale, 1.0),
        );
        Self { view_proj: fit * view, extent: 2.0 * half }
    }

    /// Lets the map start closer to the light, so that it holds everything that
    /// can shade what it covers.
    fn reach(&mut self, casters: impl Iterator<Item = Bounds>) {
        let depth = |b: Bounds| corners(b).map(|c| self.view_proj.transform_point3(c).z);
        self.stretch(casters.flat_map(depth).fold(0.0, f32::min), 1.0);
    }

    /// The same in both directions, so that nothing in the boxes is behind its end either.
    pub fn cover(&mut self, boxes: impl Iterator<Item = Bounds>) {
        let depth = |b: Bounds| corners(b).map(|c| self.view_proj.transform_point3(c).z);
        let (near, far) =
            boxes.flat_map(depth).fold((0f32, 1f32), |(near, far), z| (near.min(z), far.max(z)));
        self.stretch(near, far);
    }

    /// Makes the map start and end at other depths.
    fn stretch(&mut self, near: f32, far: f32) {
        if near < 0.0 || far > 1.0 {
            let scale = 1.0 / (far - near);
            let shift =
                Mat4::from_cols(Vec4::X, Vec4::Y, Vec4::Z * scale, Vec4::new(0.0, 0.0, -near * scale, 1.0));
            self.view_proj = shift * self.view_proj;
        }
    }
}

/// Whether a camera or a light may see something of a box. How far away it is does not count.
pub(crate) fn overlaps(view_proj: Mat4, bounds: Bounds) -> bool {
    bounds.0.is_finite() && bounds.1.is_finite() && overlaps_hull(view_proj, corners(bounds))
}

/// The same for any shape, given by its corners.
pub(crate) fn overlaps_hull(view_proj: Mat4, corners: impl IntoIterator<Item = Vec3>) -> bool {
    let corners: Vec<Vec4> = corners.into_iter().map(|c| view_proj * c.extend(1.0)).collect();
    let outside = |test: fn(&Vec4) -> bool| corners.iter().all(test);
    !(outside(|p| p.x > p.w) || outside(|p| p.x < -p.w) || outside(|p| p.y > p.w) || outside(|p| p.y < -p.w))
}

/// The room's shadow map and what it was drawn from.
pub(crate) struct Room {
    pub map: TextureView,
    room_buffer: wgpu::Buffer,
    /// Matrices of the near and the room's shadow map, for drawing them.
    casters: [wgpu::Buffer; 2],
    frame_group: wgpu::BindGroup,
    /// Used while a shadow map is being drawn, so they leave both maps out.
    early_groups: [wgpu::BindGroup; 2],
    /// The same for each shadow map of the lamps, and what the map sees.
    lamps: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    no_map: TextureView,
    size: f32,
    /// By prop: its version, and for how many frames it has had it.
    seen: HashMap<u64, (u64, u32)>,
    /// What the map in memory shows.
    drawn: Option<Key>,
    stale: bool,
    memory: Memory,
}

#[derive(PartialEq)]
struct Key {
    view: ShadowView,
    props: Vec<(u64, u64)>,
}

/// What props share with avatars.
#[derive(Clone, Copy)]
pub(crate) struct Maps<'a> {
    pub frame: &'a wgpu::Buffer,
    pub near: &'a TextureView,
    pub far: &'a TextureView,
    pub shadow_sampler: &'a wgpu::Sampler,
    pub surroundings: &'a TextureView,
    pub sampler: &'a wgpu::Sampler,
    pub lamps: &'a TextureView,
    /// For passes that draw the maps of lamps.
    pub no_lamps: &'a TextureView,
    pub lamp_buffer: &'a wgpu::Buffer,
}

impl Room {
    pub fn new(
        device: &wgpu::Device,
        keeper: &Keeper,
        pipelines: &RoomPipelines,
        maps: Maps,
        size: u32,
    ) -> Self {
        let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
        let map = texture(device, (size, size), SHADOW, 1, usage);
        let empty = texture(device, (1, 1), SHADOW, 1, usage);
        let buffer = |size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("oxivrm room settings"),
                size: size as u64,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let room_buffer = buffer(size_of::<RoomUniform>());
        let casters = [0, 1].map(|_| buffer(size_of::<Mat4>()));
        let make =
            |near: &TextureView, room: &TextureView, far: &TextureView, caster: &wgpu::Buffer, lamps| {
                let resources = [
                    maps.frame.as_entire_binding(),
                    BindingResource::TextureView(near),
                    BindingResource::TextureView(room),
                    BindingResource::Sampler(maps.shadow_sampler),
                    room_buffer.as_entire_binding(),
                    caster.as_entire_binding(),
                    BindingResource::TextureView(far),
                    BindingResource::TextureView(maps.surroundings),
                    BindingResource::Sampler(maps.sampler),
                    BindingResource::TextureView(lamps),
                    maps.lamp_buffer.as_entire_binding(),
                ];
                group(device, &pipelines.frame_layout, &resources)
            };
        let textures = [&map, &empty].map(Owned::from);
        let buffers = [&room_buffer].into_iter().chain(&casters).map(Owned::from);
        Self {
            memory: keeper.keep(textures.into_iter().chain(buffers)),
            frame_group: make(maps.near, &map, maps.far, &casters[0], maps.lamps),
            early_groups: [0, 1].map(|i| make(&empty, &empty, &empty, &casters[i], maps.no_lamps)),
            lamps: Vec::new(),
            no_map: empty,
            map,
            room_buffer,
            casters,
            size: size as f32,
            seen: HashMap::new(),
            drawn: None,
            stale: false,
        }
    }

    /// Lets props show other shadow maps or surroundings.
    pub fn bind(&mut self, device: &wgpu::Device, pipelines: &RoomPipelines, maps: Maps) {
        let resources = [
            maps.frame.as_entire_binding(),
            BindingResource::TextureView(maps.near),
            BindingResource::TextureView(&self.map),
            BindingResource::Sampler(maps.shadow_sampler),
            self.room_buffer.as_entire_binding(),
            self.casters[0].as_entire_binding(),
            BindingResource::TextureView(maps.far),
            BindingResource::TextureView(maps.surroundings),
            BindingResource::Sampler(maps.sampler),
            BindingResource::TextureView(maps.lamps),
            maps.lamp_buffer.as_entire_binding(),
        ];
        self.frame_group = group(device, &pipelines.frame_layout, &resources);
    }

    /// Decides what each shadow map covers. `closest` are the avatars that the first is for.
    /// The second is `None` if the room casts no shadows.
    pub fn plan(
        &mut self,
        closest: &[Bounds],
        avatars: &[Bounds],
        props: &[&Model],
        scene: &Scene,
        shadows: bool,
    ) -> (ShadowView, Option<ShadowView>) {
        let direction = scene.lighting.direction;
        self.seen.retain(|id, _| props.iter().any(|p| p.version.0 == *id));
        for prop in props {
            let (id, version) = prop.version;
            let (last, frames) = self.seen.entry(id).or_insert((version, SETTLED));
            *frames = if *last == version { frames.saturating_add(1) } else { 0 };
            *last = version;
        }
        // Something in a hand moves all the time, and must not redraw the room's shadows.
        let is_close = |prop: &Model, avatars: &[Bounds]| {
            let (low, high) = prop.bounds;
            let close = |a: &Bounds| {
                (low - a.1).max_element() < CARRIED * 0.5 && (a.0 - high).max_element() < CARRIED * 0.5
            };
            avatars.iter().any(close)
        };
        let carried = |prop: &Model| {
            let small = (prop.bounds.1 - prop.bounds.0).max_element() < CARRIED;
            self.seen[&prop.version.0].1 < SETTLED && small && is_close(prop, avatars)
        };
        let (moving, still): (Vec<&Model>, Vec<&Model>) = props.iter().partition(|p| carried(p));
        let held = moving.iter().filter(|p| is_close(p, closest)).map(|p| p.bounds);
        let boxes: Vec<Bounds> = closest.iter().copied().chain(held).collect();
        let mut near = ShadowView::around(&boxes, direction);
        let view_proj = near.view_proj;
        let casters = props.iter().flat_map(|p| p.casters()).map(|(d, _)| d.bounds);
        near.reach(casters.filter(|b| overlaps(view_proj, *b)));

        let casters = still.iter().flat_map(|p| p.casters()).map(|(d, _)| d.bounds).fold(EMPTY, union);
        if !shadows || !casters.0.is_finite() || !casters.1.is_finite() {
            return (near, None);
        }
        // Of a whole city, only the surroundings can have fine shadows.
        let around = closest.iter().copied().fold(EMPTY, union);
        let focus = match avatars.is_empty() {
            true => scene.camera.view.inverse().w_axis.truncate(),
            false => (around.0 + around.1) * 0.5,
        };
        let focus = (focus / 4.0).round() * 4.0;
        let covered = (casters.0.max(focus - REACH), casters.1.min(focus + REACH));
        if covered.0.cmpgt(covered.1).any() {
            return (near, None);
        }
        let view = ShadowView::tight(covered, casters, direction);
        let key = Key { view, props: still.iter().map(|p| p.version).collect() };
        self.stale = self.drawn.as_ref() != Some(&key);
        self.drawn = Some(key);
        (near, Some(view))
    }

    pub fn write(
        &self,
        queue: &wgpu::Queue,
        near: &ShadowView,
        room: Option<&ShadowView>,
        avatars: &[&Avatar],
        props: &[&Model],
        scene: &Scene,
    ) {
        let mut uniform = RoomUniform::zeroed();
        if let Some(view) = room {
            uniform.view_proj = view.view_proj;
            uniform.shadow = Vec4::new(1.0, 1.0 / self.size, view.extent / self.size, 0.0);
        }
        // Holdouts darken the colors of a picture as they are stored, as image editors do.
        // Windows and browsers that blend a transparent output already work that way.
        uniform.shadow.w = if scene.background == Background::Transparent { 1.0 } else { 2.2 };
        let contact = scene.style.contact_shadows.clamp(0.0, 1.0);
        uniform.contact.y = contact;
        uniform.contact.z = scene.style.room_shadow_softness.max(0.0);
        let holdouts = props.iter().any(|p| p.draws.iter().any(|d| d.holdout));
        // Holdouts bring their own darkness.
        if contact > 0.0 || holdouts {
            let far = |a: &Avatar| -scene.camera.view.transform_point3((a.bounds.0 + a.bounds.1) * 0.5).z;
            let mut nearest = avatars.to_vec();
            nearest.sort_by(|a, b| far(a).total_cmp(&far(b)));
            let balls = nearest.iter().flat_map(|a| &a.body).take(BALLS);
            let (mut count, mut bounds) = (0, EMPTY);
            for (slot, ball) in uniform.balls.iter_mut().zip(balls) {
                *slot = *ball;
                count += 1;
                // Farther away, a ball darkens almost nothing.
                let reach = Vec3::splat(ball.w * 2.5);
                bounds = union(bounds, (ball.truncate() - reach, ball.truncate() + reach));
            }
            if count > 0 {
                uniform.contact.x = count as f32;
                (uniform.low, uniform.high) = (bounds.0.extend(0.0), bounds.1.extend(0.0));
            }

            let eye = scene.camera.view.inverse().w_axis.truncate();
            let looks = |f: &Foot| f.sides.z.max(f.sides.w) / f.place.truncate().distance(eye).max(0.01);
            let mut feet: Vec<_> =
                props.iter().flat_map(|p| p.casters()).filter_map(|(d, _)| d.foot).collect();
            if feet.len() > FEET {
                feet.select_nth_unstable_by(FEET, |a, b| looks(b).total_cmp(&looks(a)));
                feet.truncate(FEET);
            }
            if !feet.is_empty() {
                let bounds = feet.iter().map(Foot::bounds).fold(EMPTY, union);
                uniform.contact.w = feet.len() as f32;
                (uniform.feet_low, uniform.feet_high) = (bounds.0.extend(0.0), bounds.1.extend(0.0));
                uniform.feet[..feet.len()].copy_from_slice(&feet);
            }
        }
        queue.write_buffer(&self.room_buffer, 0, bytes_of(&uniform));
        queue.write_buffer(&self.casters[0], 0, bytes_of(&near.view_proj));
        queue.write_buffer(&self.casters[1], 0, bytes_of(&uniform.view_proj));
    }

    /// Adds the props that can shade the avatars to their shadow map.
    pub fn draw_near_shadows(
        &self,
        pass: &mut wgpu::RenderPass,
        pipelines: &RoomPipelines,
        near: &ShadowView,
        props: &[&Model],
    ) {
        self.draw_shadows(pass, pipelines, &self.early_groups[0], near.view_proj, props.iter().copied());
    }

    pub fn draw_room_shadows(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &RoomPipelines,
        view: &ShadowView,
        props: &[&Model],
    ) {
        let Some(key) = self.drawn.as_ref().filter(|_| self.stale) else { return };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("oxivrm room shadows"),
            depth_stencil_attachment: depth_attachment(&self.map, wgpu::LoadOp::Clear(1.0), StoreOp::Store),
            ..Default::default()
        });
        let still = props.iter().copied().filter(|p| key.props.contains(&p.version));
        self.draw_shadows(&mut pass, pipelines, &self.early_groups[1], view.view_proj, still);
    }

    /// Prepares drawing into the shadow maps of lamps, given by what they see.
    pub fn fit_lamps(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pipelines: &RoomPipelines,
        maps: Maps,
        views: &[Mat4],
    ) {
        while self.lamps.len() < views.len() {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("oxivrm room settings"),
                size: size_of::<Mat4>() as u64,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let none = BindingResource::TextureView(&self.no_map);
            let resources = [
                maps.frame.as_entire_binding(),
                none.clone(),
                none.clone(),
                BindingResource::Sampler(maps.shadow_sampler),
                self.room_buffer.as_entire_binding(),
                buffer.as_entire_binding(),
                none,
                BindingResource::TextureView(maps.surroundings),
                BindingResource::Sampler(maps.sampler),
                BindingResource::TextureView(maps.no_lamps),
                maps.lamp_buffer.as_entire_binding(),
            ];
            let group = group(device, &pipelines.frame_layout, &resources);
            self.memory.add([Owned::from(&buffer)]);
            self.lamps.push((buffer, group));
        }
        for ((buffer, _), view) in self.lamps.iter().zip(views) {
            queue.write_buffer(buffer, 0, bytes_of(view));
        }
    }

    /// Adds the props to one shadow map of a lamp.
    pub fn draw_lamp_shadows(
        &self,
        pass: &mut wgpu::RenderPass,
        pipelines: &RoomPipelines,
        map: usize,
        view_proj: Mat4,
        props: &[&Model],
    ) {
        self.draw_shadows(pass, pipelines, &self.lamps[map].1, view_proj, props.iter().copied());
    }

    fn draw_shadows<'a>(
        &self,
        pass: &mut wgpu::RenderPass,
        pipelines: &RoomPipelines,
        group: &wgpu::BindGroup,
        view_proj: Mat4,
        props: impl Iterator<Item = &'a Model>,
    ) {
        pass.set_bind_group(0, group, &[]);
        for prop in props {
            bind_model(pass, prop);
            for (draw, material) in prop.casters().filter(|(d, _)| overlaps(view_proj, d.bounds)) {
                pass.set_pipeline(
                    &pipelines.shadow[material.cutout as usize][material.double_sided as usize],
                );
                match material.cutout {
                    true => draw_model(pass, draw, material),
                    false => pass.draw_indexed(draw.indices.clone(), 0, draw.place..draw.place + 1),
                }
            }
        }
    }

    /// Prepares a pass for drawing a prop in the picture.
    pub fn begin(&self, pass: &mut wgpu::RenderPass, model: &Model) {
        pass.set_bind_group(0, &self.frame_group, &[]);
        bind_model(pass, model);
    }

    /// Draws all parts with one look.
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass,
        pipelines: &RoomPipelines,
        look: Look,
        view_proj: Mat4,
        props: &[&Model],
    ) {
        for prop in props {
            let mut begun = false;
            for (draw, material) in prop.visible().filter(|(d, m)| Look::of(d, m) == look) {
                if !overlaps(view_proj, draw.bounds) {
                    continue;
                }
                if !begun {
                    self.begin(pass, prop);
                    begun = true;
                }
                pass.set_pipeline(&pipelines.surface[look as usize][material.double_sided as usize]);
                draw_model(pass, draw, material);
            }
        }
    }
}

fn bind_model(pass: &mut wgpu::RenderPass, model: &Model) {
    pass.set_vertex_buffer(0, model.vertices.slice(..));
    pass.set_vertex_buffer(1, model.places.slice(..));
    pass.set_index_buffer(model.indices.slice(..), wgpu::IndexFormat::Uint32);
}

pub(crate) fn draw_model(pass: &mut wgpu::RenderPass, draw: &ModelDraw, material: &ModelMaterial) {
    pass.set_bind_group(1, &material.group, &[]);
    pass.draw_indexed(draw.indices.clone(), 0, draw.place..draw.place + 1);
}
