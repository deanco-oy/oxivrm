//! Draws avatars into the picture of another engine, between the engine's own passes.

use super::*;
use crate::crowd::{TOLERANCE, coarser, meters_per_map_pixel};

/// Our shadow maps can stand in for drawing avatars into one of the engine if their pixels are at
/// most this large, compared with its pixels. What it shows is then less than half a pixel off.
const FINE_ENOUGH: f32 = 0.75;

/// The most shadow maps of the engine that shade avatars.
const IMPORTS: usize = 4;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ImportUniform {
    to_theirs: [Mat4; IMPORTS],
    numbers: Vec4,
}

/// What only a renderer for another engine needs.
pub(super) struct HostPipelines {
    /// Draws into the engine's shadow maps.
    cast: Early,
    import: RenderPipeline,
    import_layout: BindGroupLayout,
    share: RenderPipeline,
    share_layout: BindGroupLayout,
}

impl HostPipelines {
    pub fn new(device: &wgpu::Device, cast: Early) -> Self {
        let uniform = BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let map = BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let copying = |name, source, layout: &BindGroupLayout, (vertex, fragment), topology, compare| {
            let shader = device.create_shader_module(source);
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(name),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(name),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState { topology, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: if compare == CompareFunction::LessEqual { SHADOW } else { DEPTH },
                    depth_write_enabled: Some(true),
                    depth_compare: Some(compare),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let import_layout = layout(device, ShaderStages::FRAGMENT, &[uniform, map, map, map, map]);
        let import = copying(
            "oxivrm import",
            wgpu::include_wgsl!("../shaders/import.wgsl"),
            &import_layout,
            ("screen", "import_depth"),
            wgpu::PrimitiveTopology::TriangleList,
            CompareFunction::LessEqual,
        );
        let share_layout = layout(device, ShaderStages::VERTEX_FRAGMENT, &[uniform, map]);
        let share = copying(
            "oxivrm share",
            wgpu::include_wgsl!("../shaders/share.wgsl"),
            &share_layout,
            ("part", "share_depth"),
            wgpu::PrimitiveTopology::TriangleStrip,
            CompareFunction::GreaterEqual,
        );
        Self { cast, import, import_layout, share, share_layout }
    }
}

/// A shadow map that the engine has drawn for a directional light.
#[derive(Clone, Copy)]
pub struct HostShadow<'a> {
    /// A `Depth32Float` texture, where 1 is close to the light.
    pub map: &'a TextureView,
    /// World to clip space of the map.
    pub view_proj: Mat4,
}

/// What one camera of the engine sees.
#[derive(Clone, Copy)]
pub struct HostPicture<'a> {
    /// The light and the style. Glow, the background, the film curve and highlight protection
    /// are not used, because the engine finishes the picture. The camera should be close to
    /// `view_proj`; for a parallel projection, set
    /// [`Camera::orthographic`].
    pub scene: &'a Scene,
    /// The engine's exact world to clip space matrix. Depth must be 1 at the near plane and 0
    /// far away.
    pub view_proj: Mat4,
    /// Size of the part of the texture that the camera draws into, in pixels.
    pub size: (u32, u32),
    /// Its top left corner.
    pub origin: (u32, u32),
    /// Whether the projection has a perspective. Without one, rim light needs a camera that is
    /// [`Camera::orthographic`].
    pub perspective: bool,
    /// Multiplies the brightness of the surroundings, so that they fit the engine's light.
    pub reflections: f32,
    /// Lets the engine's objects shade avatars: the shadow maps of the light that
    /// [`Lighting::direction`] points to, the finest one first. Up to four are used.
    pub shadows: &'a [HostShadow<'a>],
}

struct Map {
    view: TextureView,
    import_buffer: wgpu::Buffer,
    _memory: Memory,
    /// What it shows in this frame.
    shown: Option<Shows>,
}

struct Shows {
    view: ShadowView,
    /// Avatars that are completely in it, and those of which it shows only a part, by address.
    whole: Vec<usize>,
    parts: Vec<usize>,
}

impl Shows {
    fn new(view: ShadowView, casters: &[Shown]) -> Self {
        let inside = |c: Vec3| {
            let p = view.view_proj.transform_point3(c);
            p.x.abs() <= 1.0 && p.y.abs() <= 1.0 && (-1e-3..=1.001).contains(&p.z)
        };
        let is_whole = |s: &&Shown| crate::prop::corners(s.avatar.reach).into_iter().all(inside);
        let (whole, parts): (Vec<&Shown>, Vec<&Shown>) = casters.iter().partition(is_whole);
        let address = |s: Vec<&Shown>| s.into_iter().map(|s| address(s.avatar)).collect();
        Self { view, whole: address(whole), parts: address(parts) }
    }
}

fn address(avatar: &Avatar) -> usize {
    std::ptr::from_ref(avatar).addr()
}

impl Map {
    fn new(device: &wgpu::Device, keeper: &Keeper, size: u32) -> Self {
        let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
        let import_buffer = settings(device, size_of::<ImportUniform>());
        let view = texture(device, (size, size), SHADOW, 1, usage);
        let memory = keeper.keep([Owned::from(&view), Owned::from(&import_buffer)]);
        Self { view, import_buffer, _memory: memory, shown: None }
    }
}

/// What the renderer keeps for each camera of another engine. Make one for each with
/// [`Renderer::host_view`].
pub struct HostView {
    frame_buffer: wgpu::Buffer,
    far_frame_buffer: wgpu::Buffer,
    early_group: wgpu::BindGroup,
    far_early_group: wgpu::BindGroup,
    /// Made when there are shadows.
    near_map: Option<Map>,
    far_map: Option<Map>,
    /// For rim light.
    scene_depth: Option<(TextureView, Memory)>,
    /// The surroundings in the group.
    around: Option<TextureView>,
    /// `None` if one of the textures has changed.
    frame_group: Option<wgpu::BindGroup>,
    /// Avatars in the picture as their index, mesh level, and whether these are its own eyes.
    seen: Vec<(usize, usize, bool)>,
    /// Whether they have shadows.
    shadows: bool,
}

impl HostView {
    /// Whether the last [`Renderer::prepare`] found no avatar in the picture.
    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }

    /// Bytes of GPU memory that it uses.
    pub fn gpu_bytes(&self) -> u64 {
        let maps = [&self.near_map, &self.far_map].map(|m| m.as_ref().map(|m| &m.view));
        let textures = maps.into_iter().chain([self.scene_depth.as_ref().map(|(d, _)| d)]).flatten();
        textures.map(|t| t.texture().width() as u64 * t.texture().height() as u64 * 4).sum()
    }
}

/// Lets avatars cast shadows into one shadow map of another engine. Make one for each map with
/// [`Renderer::host_caster`], and keep it.
pub struct HostCaster {
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
    /// For copying from the two maps of a camera.
    share_buffers: [wgpu::Buffer; 2],
}

fn settings(device: &wgpu::Device, size: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("oxivrm settings"),
        size: size as u64,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Drawing into the picture of another engine, such as a game engine.
///
/// For each camera, call [`Renderer::prepare`] after the engine has drawn its shadow maps, then
/// [`Renderer::cast`] for each of these maps, and [`Renderer::draw`] after the engine has drawn
/// its solid objects. The engine's objects and the avatars then hide each other exactly, because
/// they share one depth texture.
impl Renderer {
    /// Prepares drawing into an engine's own picture, which has the format `color` and `samples`
    /// samples per pixel. It should hold linear light, and its depth must be `Depth32Float`.
    pub fn for_host(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        color: TextureFormat,
        samples: u32,
        quality: Quality,
    ) -> Self {
        Self::with_picture(device, queue, color, quality, Some((color, samples)))
    }

    /// What this renderer needs for one more camera.
    pub fn host_view(&self, device: &wgpu::Device) -> HostView {
        let size = size_of::<FrameUniform>();
        let (frame_buffer, far_frame_buffer) = (settings(device, size), settings(device, size));
        HostView {
            early_group: self.group_without_maps(device, &frame_buffer),
            far_early_group: self.group_without_maps(device, &far_frame_buffer),
            frame_buffer,
            far_frame_buffer,
            near_map: None,
            far_map: None,
            scene_depth: None,
            around: None,
            frame_group: None,
            seen: Vec::new(),
            shadows: false,
        }
    }

    /// What this renderer needs for one more shadow map of the engine.
    pub fn host_caster(&self, device: &wgpu::Device) -> HostCaster {
        let buffer = settings(device, size_of::<FrameUniform>());
        let share_buffers = [(); 2].map(|_| settings(device, size_of::<Mat4>()));
        HostCaster { group: self.group_without_maps(device, &buffer), buffer, share_buffers }
    }

    /// For passes that draw a map themselves.
    pub(super) fn group_without_maps(&self, device: &wgpu::Device, buffer: &wgpu::Buffer) -> wgpu::BindGroup {
        let empty = || BindingResource::TextureView(&self.no_depth);
        let sampler = BindingResource::Sampler(&self.shadow_sampler);
        let around = BindingResource::TextureView(&self.no_surroundings);
        let linear = BindingResource::Sampler(&self.linear_sampler);
        let resources = [
            buffer.as_entire_binding(),
            empty(),
            sampler,
            empty(),
            around,
            linear,
            BindingResource::TextureView(&self.no_lamps),
            self.lamp_buffer.as_entire_binding(),
            empty(),
            empty(),
        ];
        group(device, &self.frame_layout, &resources[..self.posing.frame_bindings()])
    }

    /// Finds out which avatars the camera sees, moves their vertices, and draws the shadows that
    /// fall on them. If the engine draws its shadow maps in the same encoder, it must have done
    /// so already.
    pub fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &mut HostView,
        picture: &HostPicture,
        avatars: &[&Avatar],
    ) {
        let HostPicture { scene, size, .. } = *picture;
        let size = (size.0.max(1), size.1.max(1));
        let (style, lighting) = (&scene.style, &scene.lighting);
        let fine = self.quality != Quality::Low;
        let shadows = style.shadows && fine;
        let light = shadows.then_some(lighting.direction);
        let crowd = Crowd::new(avatars, &scene.camera, size, light, false, scene.first_person);
        let index: std::collections::HashMap<*const Avatar, usize> =
            avatars.iter().enumerate().map(|(i, a)| (std::ptr::from_ref(*a), i)).collect();
        view.seen =
            crowd.seen.iter().map(|s| (index[&std::ptr::from_ref(s.avatar)], s.level, s.own)).collect();
        view.shadows = shadows;
        for map in [&mut view.near_map, &mut view.far_map].into_iter().flatten() {
            map.shown = None;
        }
        if view.seen.is_empty() {
            return;
        }
        let parallel = !picture.perspective && scene.camera.orthographic.is_none();
        let rim = fine && super::has_rim(scene) && !parallel;

        let bounds: Vec<Bounds> = avatars.iter().map(|a| a.bounds).collect();
        let closest = light.and_then(|light| crowd.closest(&bounds, &scene.camera, light));
        self.make_maps(device, view, (shadows, closest.is_some()), rim.then_some(size));

        // Only avatars in the picture show shadows here, so the map needs to cover no others.
        let seen: Vec<Bounds> = crowd.seen.iter().map(|s| s.avatar.bounds).collect();
        let mut near = ShadowView::around(closest.as_deref().unwrap_or(&seen), lighting.direction);
        let far = closest.is_some().then(|| ShadowView::around(&crowd.bounds(), lighting.direction));
        let view_proj = near.view_proj;
        let mut casters = crowd.casters.clone();
        casters.retain(|s| overlaps(view_proj, s.avatar.reach));
        near.cover(crowd.seen.iter().map(|s| s.avatar.reach).filter(|b| overlaps(view_proj, *b)));
        near.cover(casters.iter().map(|s| s.avatar.reach));

        let shadow_size = self.quality.shadow_size() as f32;
        let mut frame = FrameUniform::new(scene, picture.view_proj, size, near, shadow_size, (shadows, rim));
        frame.origin = Vec4::new(picture.origin.0 as f32, picture.origin.1 as f32, 0.0, 0.0);
        // The engine mixes the rest of its picture in linear light.
        frame.key_direction.w = 0.0;
        frame.surroundings = self.reflected();
        frame.surroundings.x *= picture.reflections;
        if !picture.perspective {
            // Without one, a pixel is as large everywhere.
            frame.screen.z = picture.view_proj.row(1).truncate().length();
            frame.screen.w = 1.0 / picture.view_proj.row(2).truncate().length().max(1e-9);
        }
        if let Some(far) = far {
            frame.far_view_proj = far.view_proj;
            frame.far_shadow = Vec4::new(1.0, 1.0 / shadow_size, far.extent / shadow_size, 0.0);
        }
        queue.write_buffer(&view.frame_buffer, 0, bytes_of(&frame));

        let soften = Self::softening(style);
        self.pose(queue, encoder, crowd.seen.iter().chain(&crowd.casters), soften);
        if let (true, Some(map)) = (shadows, &mut view.near_map) {
            map.shown = Some(Shows::new(near, &casters));
            let casters = coarser(&casters, near.extent / shadow_size);
            let import = self.import(device, queue, map, near, picture.shadows);
            self.draw_map(encoder, &map.view, import, &casters, &view.early_group);
        }
        if let (Some(far), Some(map)) = (far, &mut view.far_map) {
            map.shown = Some(Shows::new(far, &crowd.casters));
            frame.light_view_proj = far.view_proj;
            queue.write_buffer(&view.far_frame_buffer, 0, bytes_of(&frame));
            let casters = coarser(&crowd.casters, far.extent / shadow_size);
            let import = self.import(device, queue, map, far, picture.shadows);
            self.draw_map(encoder, &map.view, import, &casters, &view.far_early_group);
        }
        if let (true, Some((depth, _))) = (rim, &view.scene_depth) {
            let pipelines = [(None, &self.depth)];
            self.draw_early(encoder, depth, LoadOp::Clear(0.0), &pipelines, &crowd.seen, &view.early_group);
        }
    }

    /// Makes the textures that are missing. `rim` is the size of the picture if there is rim light.
    fn make_maps(
        &self,
        device: &wgpu::Device,
        view: &mut HostView,
        (near, far): (bool, bool),
        rim: Option<(u32, u32)>,
    ) {
        let size = self.quality.shadow_size();
        for (map, _) in [(&mut view.near_map, near), (&mut view.far_map, far)]
            .into_iter()
            .filter(|(map, wanted)| *wanted && map.is_none())
        {
            *map = Some(Map::new(device, &self.keeper, size));
            view.frame_group = None;
        }
        let now = view.scene_depth.as_ref().map(|(d, _)| (d.texture().width(), d.texture().height()));
        if rim.is_some() && now != rim {
            let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
            view.scene_depth = None;
            view.frame_group = None;
            view.scene_depth = rim.map(|size| {
                let depth = texture(device, size, DEPTH, 1, usage);
                let memory = self.keeper.keep([Owned::from(&depth)]);
                (depth, memory)
            });
        }
        if view.around.as_ref() != Some(self.around()) {
            view.around = Some(self.around().clone());
            view.frame_group = None;
        }
        if view.frame_group.is_none() {
            let or_none = |t: Option<&'_ TextureView>| t.unwrap_or(&self.no_depth).clone();
            let near = or_none(view.near_map.as_ref().map(|m| &m.view));
            let far = or_none(view.far_map.as_ref().map(|m| &m.view));
            let depth = or_none(view.scene_depth.as_ref().map(|(d, _)| d));
            let resources = [
                view.frame_buffer.as_entire_binding(),
                BindingResource::TextureView(&near),
                BindingResource::Sampler(&self.shadow_sampler),
                BindingResource::TextureView(&depth),
                BindingResource::TextureView(self.around()),
                BindingResource::Sampler(&self.linear_sampler),
                BindingResource::TextureView(&self.no_lamps),
                self.lamp_buffer.as_entire_binding(),
                BindingResource::TextureView(&far),
                BindingResource::TextureView(&self.no_depth),
            ];
            view.frame_group =
                Some(group(device, &self.frame_layout, &resources[..self.posing.frame_bindings()]));
        }
    }

    /// What brings the engine's shadows into a map that looks at `ours`, if there are any.
    fn import(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        map: &Map,
        ours: ShadowView,
        theirs: &[HostShadow],
    ) -> Option<wgpu::BindGroup> {
        let host = self.host.as_ref()?;
        let to_world = ours.view_proj.inverse();
        // Only maps for the same light can be copied. In those, depth moves no pixel.
        let theirs = theirs.iter().map(|s| (s.map, s.view_proj * to_world));
        let theirs = theirs.filter(|(_, m)| {
            m.is_finite() && m.z_axis.truncate().truncate().length() < 1e-2 && m.z_axis.z < 0.0
        });
        let theirs: Vec<(&TextureView, Mat4)> = theirs.take(IMPORTS).collect();
        if theirs.is_empty() {
            return None;
        }
        let mut uniform = ImportUniform {
            to_theirs: [Mat4::IDENTITY; IMPORTS],
            // Two pixels of our map, as in `shadow_at`, but in depth.
            numbers: Vec4::new(
                theirs.len() as f32,
                2.0 * ours.extent / self.quality.shadow_size() as f32 * depth_per_meter(ours),
                0.0,
                0.0,
            ),
        };
        for (slot, (_, matrix)) in uniform.to_theirs.iter_mut().zip(&theirs) {
            *slot = *matrix;
        }
        queue.write_buffer(&map.import_buffer, 0, bytes_of(&uniform));
        let map_at =
            |i: usize| BindingResource::TextureView(theirs.get(i).map_or(&self.no_depth, |(map, _)| map));
        let resources = [map.import_buffer.as_entire_binding(), map_at(0), map_at(1), map_at(2), map_at(3)];
        Some(group(device, &host.import_layout, &resources))
    }

    fn draw_map(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        map: &TextureView,
        import: Option<wgpu::BindGroup>,
        casters: &[Shown],
        frame_group: &wgpu::BindGroup,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("oxivrm shadows"),
            depth_stencil_attachment: depth_attachment(map, wgpu::LoadOp::Clear(1.0), StoreOp::Store),
            ..Default::default()
        });
        if let (Some(import), Some(host)) = (&import, &self.host) {
            pass.set_pipeline(&host.import);
            pass.set_bind_group(0, import, &[]);
            pass.draw(0..3, 0..1);
        }
        Self::draw_depth(&mut pass, &[(None, &self.shadow)], casters, frame_group);
    }

    /// Lets avatars cast shadows into a shadow map of the engine, on top of what it has drawn
    /// there. `view_proj` is the map's world to clip space matrix, with a depth of 1 close to the
    /// light, and `size` the pixels along one side. Call it after [`Renderer::prepare`] if you use
    /// the same map there, or avatars will shade themselves twice.
    ///
    /// `camera` is what [`Renderer::prepare`] has made in the same encoder, if this map is only for
    /// the picture of that camera. If its shadows are at least as fine as this map and come from the
    /// same light, they are copied, which is much faster than drawing avatars again.
    #[allow(clippy::too_many_arguments)]
    pub fn cast(
        &self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        caster: &HostCaster,
        camera: Option<&HostView>,
        map: wgpu::RenderPassDepthStencilAttachment,
        view_proj: Mat4,
        size: u32,
        style: &crate::Style,
        avatars: &[&Avatar],
    ) {
        let Some(host) = &self.host else { return };
        let copied = camera.map_or(Vec::new(), |c| self.can_copy(c, view_proj, size, avatars));
        let done = |a: &Avatar| copied.iter().any(|(_, shows, _)| shows.whole.contains(&address(a)));
        let inside = avatars.iter().filter(|a| overlaps(view_proj, a.reach) && !done(a));
        let casters: Vec<Shown> = inside
            .map(|&avatar| {
                let level =
                    avatar.level_for(TOLERANCE * meters_per_map_pixel(avatar.bounds, view_proj, size));
                Shown { avatar, level, own: false }
            })
            .collect();
        if casters.is_empty() && copied.is_empty() {
            return;
        }
        let copies: Vec<wgpu::BindGroup> = (copied.iter().zip(&caster.share_buffers))
            .map(|((map, _, to_theirs), buffer)| {
                queue.write_buffer(buffer, 0, bytes_of(to_theirs));
                let map = BindingResource::TextureView(map);
                group(device, &host.share_layout, &[buffer.as_entire_binding(), map])
            })
            .collect();
        let near = ShadowView { view_proj, extent: 1.0 };
        let frame = FrameUniform::new(&Scene::default(), view_proj, (size, size), near, 1.0, (false, false));
        queue.write_buffer(&caster.buffer, 0, bytes_of(&frame));
        self.pose(queue, encoder, casters.iter(), Self::softening(style));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("oxivrm cast shadows"),
            depth_stencil_attachment: Some(map),
            ..Default::default()
        });
        for copy in &copies {
            pass.set_pipeline(&host.share);
            pass.set_bind_group(0, copy, &[]);
            pass.draw(0..4, 0..1);
        }
        Self::draw_depth(&mut pass, &[(None, &host.cast)], &casters, &caster.group);
    }

    /// The maps of a camera that can stand in for drawing avatars into a map of the engine, and how
    /// to get from one to the other.
    fn can_copy<'a>(
        &self,
        camera: &'a HostView,
        view_proj: Mat4,
        size: u32,
        avatars: &[&Avatar],
    ) -> Vec<(&'a TextureView, &'a Shows, Mat4)> {
        let theirs = 2.0 / (view_proj.row(0).truncate().length() * size.max(1) as f32);
        let casting = |a: &usize| avatars.iter().any(|b| address(b) == *a);
        let maps = [&camera.near_map, &camera.far_map].into_iter().flatten();
        maps.filter_map(|map| Some((&map.view, map.shown.as_ref()?)))
            .filter(|(_, shows)| !shows.whole.is_empty())
            .filter(|(_, shows)| {
                shows.view.extent / self.quality.shadow_size() as f32 <= theirs * FINE_ENOUGH
            })
            // Somebody in it may not cast shadows into the world.
            .filter(|(_, shows)| shows.whole.iter().chain(&shows.parts).all(casting))
            .map(|(map, shows)| (map, shows, view_proj * shows.view.view_proj.inverse()))
            .filter(|(_, _, m)| {
                // Light from another direction would move pixels with their depth.
                let moves = m.z_axis.truncate().truncate().length() * size as f32 * 0.5;
                m.is_finite() && m.row(3).abs_diff_eq(Vec4::W, 1e-4) && moves < 0.1 && m.z_axis.z < 0.0
            })
            .collect()
    }

    /// Draws the avatars that [`Renderer::prepare`] found into the engine's picture. `picture` and
    /// `avatars` must be the same as there. Both attachments must load what the engine has drawn.
    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &HostView,
        picture: &HostPicture,
        color: wgpu::RenderPassColorAttachment,
        depth: wgpu::RenderPassDepthStencilAttachment,
        avatars: &[&Avatar],
    ) {
        let Some(frame_group) = view.frame_group.as_ref().filter(|_| !view.seen.is_empty()) else { return };
        let seen: Vec<Shown> = view
            .seen
            .iter()
            .filter_map(|&(i, level, own)| Some(Shown { avatar: avatars.get(i)?, level, own }))
            .collect();
        let part = |pass: &mut wgpu::RenderPass| {
            let corner = (picture.origin.0 as f32, picture.origin.1 as f32);
            let size = (picture.size.0.max(1) as f32, picture.size.1.max(1) as f32);
            pass.set_viewport(corner.0, corner.1, size.0, size.1, 0.0, 1.0);
        };
        let visible_first = view.shadows && self.visible_first(&picture.scene.style);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("oxivrm avatars"),
            color_attachments: &[Some(color)],
            depth_stencil_attachment: Some(depth),
            ..Default::default()
        });
        part(&mut pass);
        let props = (&[][..], None);
        self.draw_in(
            &mut pass,
            &self.pictured,
            frame_group,
            visible_first,
            picture.scene,
            picture.view_proj,
            &seen,
            props,
        );
    }
}

/// How much the depth of a shadow map changes per meter.
fn depth_per_meter(view: ShadowView) -> f32 {
    view.view_proj.row(2).truncate().length()
}
