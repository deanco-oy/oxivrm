//! Shadow maps of lamps.
//!
//! A lamp that shines only on avatars gets one map, which looks at them. With a room around them,
//! a lamp that shines to all sides gets six, one for each side of a cube.

use super::*;
use crate::crowd::{TOLERANCE, meters_per_map_pixel};

const SIDES: usize = 6;
/// The most maps. avatar.wgsl and prop.wgsl know this number.
const MOST: usize = Lighting::MAX_LIGHTS * SIDES;
/// What is closer to a lamp than this casts no shadow, in meters.
const NEAR: f32 = 0.03;
/// A map can look at most this far to each side of its middle, as a tangent. Wider ones would
/// waste their pixels at the edges.
const WIDEST: f32 = 2.0;
/// The same for the side of a cube, with a little room for soft edges.
const CUBE: f32 = 1.02;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LampsUniform {
    views: [Mat4; MOST],
    step: Vec4,
}

struct Layer {
    view: TextureView,
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
}

/// Made when lamps first cast shadows.
pub(super) struct Lamps {
    all: TextureView,
    layers: Vec<Layer>,
    side: u32,
    _memory: Memory,
}

/// What one map looks at.
struct View {
    view_proj: Mat4,
    /// The tangent of half its width.
    half: f32,
}

/// The maps of all lamps in one picture.
#[derive(Default)]
pub(super) struct Plan {
    views: Vec<View>,
    /// By light, its first map and how many it has.
    ranges: [(usize, usize); Lighting::MAX_LIGHTS],
}

impl View {
    fn new(from: Vec3, direction: Vec3, half: f32) -> Self {
        let lens = Mat4::from_cols(
            Vec4::X / half,
            Vec4::Y / half,
            Vec4::new(0.0, 0.0, -1.0, -1.0),
            Vec4::new(0.0, 0.0, -NEAR, 0.0),
        );
        Self { view_proj: lens * scene::look_at(from, direction), half }
    }

    /// The narrowest that holds the boxes. `None` if they are all around the lamp.
    fn around(from: Vec3, boxes: &[Bounds]) -> Option<Self> {
        let (low, high) = boxes.iter().copied().fold(EMPTY, union);
        let direction = (low + high) * 0.5 - from;
        let view = scene::look_at(from, direction);
        let mut half = 0.05f32;
        for corner in boxes.iter().flat_map(|b| corners(*b)) {
            let p = view.transform_point3(corner);
            if p.z > -NEAR {
                return None;
            }
            half = half.max(p.x.abs().max(p.y.abs()) / -p.z);
        }
        (half * CUBE <= WIDEST).then(|| Self::new(from, direction, half * CUBE))
    }
}

impl Plan {
    /// `seen` are the avatars in the picture, and `room` says whether anything else is there.
    pub fn new(lights: &[Light], seen: &[Shown], room: bool) -> Self {
        let mut plan = Self::default();
        let boxes: Vec<Bounds> =
            seen.iter().map(|s| s.avatar.reach).filter(|b| b.0.is_finite() && b.1.is_finite()).collect();
        if boxes.is_empty() && !room {
            return plan;
        }
        for (range, light) in plan.ranges.iter_mut().zip(lights) {
            let (from, cone) = match *light {
                Light::Directional { .. } => continue,
                Light::Point { position, .. } => (position, None),
                Light::Spot { position, direction, outer, .. } => {
                    let half = outer.clamp(0.01, 1.5).tan() * CUBE;
                    (position, (half <= WIDEST).then(|| View::new(position, direction, half)))
                }
            };
            let start = plan.views.len();
            let fit = if room { None } else { View::around(from, &boxes) };
            match (cone, fit) {
                (Some(cone), Some(fit)) if fit.half < cone.half => plan.views.push(fit),
                (Some(view), _) | (None, Some(view)) => plan.views.push(view),
                (None, None) => {
                    let axes = [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z];
                    plan.views.extend(axes.map(|axis| View::new(from, axis, CUBE)));
                }
            }
            *range = (start, plan.views.len() - start);
        }
        plan
    }

    pub fn is_empty(&self) -> bool {
        self.views.is_empty()
    }

    /// The avatars that each map shows, and how finely.
    pub fn casters<'a>(&self, avatars: &[&'a Avatar], side: u32) -> Vec<Vec<Shown<'a>>> {
        let shown = |view: &View| {
            let inside = avatars.iter().filter(|a| overlaps(view.view_proj, a.reach));
            let shown = inside.map(|&avatar| {
                let pixel = meters_per_map_pixel(avatar.bounds, view.view_proj, side);
                Shown { avatar, level: avatar.level_for(TOLERANCE * pixel), own: false }
            });
            shown.collect()
        };
        self.views.iter().map(shown).collect()
    }
}

/// For the shader. Must exist even if no lamp casts a shadow.
pub(super) fn uniform(device: &wgpu::Device) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("oxivrm lamps"),
        size: size_of::<LampsUniform>() as u64,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Shadow maps, and a view of all and one of each.
pub(super) fn maps(device: &wgpu::Device, side: u32, count: u32) -> (TextureView, Vec<TextureView>) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("oxivrm lamp shadows"),
        size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: count },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SHADOW,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        // OpenGL wants to know this from the start.
        #[cfg(not(oxivrm_wgpu30))]
        texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2Array),
    });
    let view = |dimension, first, count| {
        texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(dimension),
            base_array_layer: first,
            array_layer_count: Some(count),
            ..Default::default()
        })
    };
    let one = |i| view(wgpu::TextureViewDimension::D2, i, 1);
    (view(wgpu::TextureViewDimension::D2Array, 0, count), (0..count).map(one).collect())
}

impl Lamps {
    pub fn all(&self) -> &TextureView {
        &self.all
    }

    pub fn side(&self) -> u32 {
        self.side
    }

    pub fn gpu_bytes(&self) -> u64 {
        self.layers.len() as u64 * self.side as u64 * self.side as u64 * 2
    }
}

impl Renderer {
    /// Makes room for the maps. Returns whether they are new.
    pub(super) fn fit_lamps(&mut self, device: &wgpu::Device, plan: &Plan) -> bool {
        let count = plan.views.len();
        if count == 0 {
            return false;
        }
        // One lamp in a room should not take more than four that shine on avatars.
        let side = self.quality.shadow_size() / if count > Lighting::MAX_LIGHTS { 2 } else { 1 };
        if self.lamps.as_ref().is_some_and(|l| l.side == side && l.layers.len() >= count) {
            return false;
        }
        // Free the old ones first.
        self.lamps = None;
        self.forget_targets();
        let (all, views) = maps(device, side, count as u32);
        let layer = |view| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("oxivrm settings"),
                size: size_of::<FrameUniform>() as u64,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            Layer { view, group: self.group_without_maps(device, &buffer), buffer }
        };
        let layers: Vec<_> = views.into_iter().map(layer).collect();
        let owned = std::iter::once(Owned::from(&all)).chain(layers.iter().map(|l| Owned::from(&l.buffer)));
        self.lamps = Some(Lamps { _memory: self.keeper.keep(owned), all, layers, side });
        true
    }

    /// Tells the shaders which maps belong to which lamp.
    pub(super) fn write_lamps(&self, queue: &wgpu::Queue, plan: &Plan, frame: &mut FrameUniform) {
        let Some(lamps) = self.lamps.as_ref().filter(|_| !plan.is_empty()) else { return };
        let mut uniform = LampsUniform::zeroed();
        uniform.step.x = 1.2 / lamps.side as f32;
        for ((slot, view), layer) in uniform.views.iter_mut().zip(&plan.views).zip(&lamps.layers) {
            *slot = view.view_proj;
            let own = FrameUniform { light_view_proj: view.view_proj, ..*frame };
            queue.write_buffer(&layer.buffer, 0, bytes_of(&own));
        }
        queue.write_buffer(&self.lamp_buffer, 0, bytes_of(&uniform));
        for (light, (first, count)) in frame.lights.iter_mut().zip(plan.ranges) {
            if count > 0 {
                light.color.w = first as f32 + 1.0;
                light.cone.z = if count == SIDES { 1.0 } else { 0.0 };
                light.cone.w = 2.0 * plan.views[first].half / lamps.side as f32;
            }
        }
    }

    pub(super) fn draw_lamps(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        plan: &Plan,
        casters: &[Vec<Shown>],
        room: Option<(&Room, &RoomPipelines)>,
        props: &[&Model],
    ) {
        let Some(lamps) = &self.lamps else { return };
        for (i, ((view, casters), layer)) in plan.views.iter().zip(casters).zip(&lamps.layers).enumerate() {
            let all = [(None, DepthOf::Shadow)];
            let mut pass =
                self.draw_early(encoder, &layer.view, LoadOp::Clear(1.0), &all, casters, &layer.group);
            if let Some((room, pipelines)) = room {
                room.draw_lamp_shadows(&mut pass, pipelines, i, view.view_proj, props);
            }
        }
    }

    /// Lets the room draw into the same maps.
    pub(super) fn fit_room_lamps(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        plan: &Plan,
        room: &mut Room,
    ) {
        let views: Vec<Mat4> = plan.views.iter().map(|v| v.view_proj).collect();
        room.fit_lamps(device, queue, self.props(device), self.maps(), &views);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_holds_what_it_is_for() {
        let bounds = (Vec3::new(-0.5, 0.0, -0.3), Vec3::new(0.5, 1.8, 0.3));
        let from = Vec3::new(1.0, 2.5, 2.0);
        let view = View::around(from, &[bounds]).unwrap();
        let mut widest = 0f32;
        for corner in corners(bounds) {
            let p = view.view_proj * corner.extend(1.0);
            assert!(p.w > 0.0 && (0.0..1.0).contains(&(p.z / p.w)));
            widest = widest.max((p.x / p.w).abs()).max((p.y / p.w).abs());
        }
        assert!((0.95..1.0).contains(&widest), "tight, with a little room: {widest}");
        assert!(View::around(Vec3::new(0.0, 1.0, 0.0), &[bounds]).is_none(), "from the inside");
    }

    #[test]
    fn the_sides_of_a_cube_leave_no_gap() {
        let plan = Plan::new(&[Light::Point { position: Vec3::ONE, color: [1.0; 3] }], &[], true);
        assert_eq!(plan.ranges[0], (0, 6));
        for i in 0..500 {
            // As in the shader.
            let (up, turn) = (1.0 - (i as f32 + 0.5) / 250.0, i as f32 * 2.4);
            let away = Vec3::new(turn.cos(), 0.0, turn.sin()) * (1.0 - up * up).sqrt() + Vec3::Y * up;
            let (a, side) = (away.abs(), |v: f32| (v < 0.0) as usize);
            let layer = match () {
                _ if a.x >= a.y && a.x >= a.z => side(away.x),
                _ if a.y >= a.z => 2 + side(away.y),
                _ => 4 + side(away.z),
            };
            let p = plan.views[layer].view_proj * (Vec3::ONE + away * 3.0).extend(1.0);
            assert!(p.w > 0.0 && p.x.abs() <= p.w && p.y.abs() <= p.w, "{away} {layer}");
        }
    }
}
