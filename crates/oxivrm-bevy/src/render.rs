//! Avatars in the render world. For each camera: after Bevy's shadow maps, avatars take over the
//! shadows on them and add their own, and after Bevy's solid objects they are drawn.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

use bevy::{
    app::App,
    camera::{
        MainPassResolutionOverride,
        visibility::{InheritedVisibility, RenderLayers},
    },
    core_pipeline::{
        Core3d, Core3dSystems,
        core_3d::{main_opaque_pass_3d, main_transparent_pass_3d},
    },
    ecs::prelude::*,
    light::{AmbientLight, NotShadowCaster},
    math::{Mat4, Vec3},
    pbr::{
        LATE_SHADOW_PASS, LightEntity, ShadowView, ViewLightEntities, main_transmissive_pass_3d,
        per_view_shadow_pass, shared_shadow_pass,
    },
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        camera::{ExtractedCamera, TemporalJitter},
        diagnostic::RecordDiagnostics,
        render_resource::{StoreOp, TextureFormat},
        renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery},
        texture::DepthStencilViews,
        view::{ExtractedView, Msaa, ViewDepthStencilTexture, ViewTarget, window::create_surfaces},
    },
    tasks::{AsyncComputeTaskPool, Task, block_on, poll_once},
};
use oxivrm_wgpu::{
    Background, Camera, Glow, HostCaster, HostPicture, HostShadow, HostView, Quality, Renderer, Scene, wgpu,
};

use crate::{
    AvatarLook, AvatarPlugin,
    avatar::{Drawn, FirstPerson, Pace, SharedLoader, Vrm, lock},
    light::{self, Lamps},
    mat4,
};

/// An avatar in this frame.
struct Extracted {
    entity: Entity,
    gpu: Arc<Mutex<oxivrm_wgpu::Avatar>>,
    place: Vec3,
    layers: RenderLayers,
    casts: bool,
}

#[derive(Resource, Default)]
struct Avatars {
    list: Vec<Extracted>,
    /// Cameras, and the avatars at whose eyes they are.
    eyes: HashMap<Entity, Entity>,
}

impl Avatars {
    /// Those that a camera or a light may show.
    fn on<'a>(&'a self, layers: Option<&RenderLayers>, casting: bool) -> Vec<&'a Extracted> {
        let all = RenderLayers::default();
        let layers = layers.unwrap_or(&all);
        self.list.iter().filter(|a| a.layers.intersects(layers) && (a.casts || !casting)).collect()
    }
}

#[derive(Resource, Clone)]
struct Look(AvatarLook);

#[derive(Resource)]
struct Settings {
    quality: Quality,
    crowds: bool,
    loader: SharedLoader,
}

/// The format of Bevy's picture, and its samples per pixel.
type Format = (TextureFormat, u32);

enum Kind {
    Working(Task<Renderer>),
    Ready(Box<Renderer>),
}

/// One for each kind of picture. Apps rarely have more than one.
#[derive(Resource, Default)]
struct Renderers(HashMap<Format, Kind>);

impl Renderers {
    fn ready(&self, format: Format) -> Option<&Renderer> {
        match self.0.get(&format)? {
            Kind::Ready(renderer) => Some(renderer),
            Kind::Working(_) => None,
        }
    }

    /// Any of them can draw shadows.
    fn any(&self) -> Option<&Renderer> {
        self.0.keys().find_map(|format| self.ready(*format))
    }
}

/// What a camera sees in this frame.
struct Seen {
    scene: Scene,
    view_proj: Mat4,
    size: (u32, u32),
    origin: (u32, u32),
    perspective: bool,
    reflections: f32,
}

struct CameraState {
    format: Format,
    view: HostView,
    /// For each of its shadow maps.
    casters: Vec<HostCaster>,
    /// `None` if there is nothing to draw.
    seen: Option<Seen>,
}

#[derive(Resource, Default)]
struct Cameras(HashMap<Entity, CameraState>);

/// For the shadow maps of lamps, which all cameras share.
#[derive(Resource, Default)]
struct LampCasters(HashMap<Entity, HostCaster>);

pub(crate) fn build(app: &mut App, plugin: AvatarPlugin) {
    let (loader, pace) = (app.world().resource::<SharedLoader>().clone(), *app.world().resource::<Pace>());
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .insert_resource(Settings { quality: plugin.quality, crowds: pace.crowds, loader })
        .insert_resource(Look(AvatarLook::default()))
        .init_resource::<Avatars>()
        .init_resource::<Lamps>()
        .init_resource::<Renderers>()
        .init_resource::<Cameras>()
        .init_resource::<LampCasters>()
        .add_systems(ExtractSchedule, (extract, light::extract))
        .add_systems(Render, make_renderers.in_set(RenderSystems::PrepareResources))
        .add_systems(
            Render,
            let_go_of_windows
                .in_set(RenderSystems::PrepareViews)
                // Bevy sends work to the GPU while it prepares meshes and images. If that happens while
                // it changes the size of a window, wgpu fails and the app quits.
                .after(RenderSystems::PrepareAssets)
                .before(create_surfaces),
        )
        .add_systems(
            Core3d,
            (
                cast_from_lamps.after(shared_shadow_pass::<LATE_SHADOW_PASS>).before(Core3dSystems::MainPass),
                prepare.after(per_view_shadow_pass::<LATE_SHADOW_PASS>).before(Core3dSystems::MainPass),
                draw.in_set(Core3dSystems::MainPass)
                    .after(main_opaque_pass_3d)
                    .before(main_transmissive_pass_3d)
                    .before(main_transparent_pass_3d),
            ),
        );
}

/// Works around <https://github.com/bevyengine/bevy/issues/25740>: a camera that is off, or whose window
/// is minimized, keeps the last picture of the window. DirectX 12 then cannot change the size of the
/// window, and the app quits. Bevy makes a new target as soon as the camera draws again.
fn let_go_of_windows(
    idle: Query<Entity, (With<ViewTarget>, Without<ExtractedCamera>)>,
    mut commands: Commands,
) {
    for camera in &idle {
        commands.entity(camera).remove::<ViewTarget>();
    }
}

type Everything<'a> =
    (Entity, &'a Vrm, &'a Drawn, &'a InheritedVisibility, Option<&'a RenderLayers>, Has<NotShadowCaster>);

/// The render world is idle while this runs, so nothing that is sent to the GPU here can end up
/// in the frame before.
#[allow(clippy::too_many_arguments)]
fn extract(
    mut avatars: ResMut<Avatars>,
    mut look: ResMut<Look>,
    settings: Res<Settings>,
    cameras: Res<Cameras>,
    queue: Res<RenderQueue>,
    all: Extract<Query<Everything>>,
    eyes: Extract<Query<(Entity, &FirstPerson)>>,
    main_look: Extract<Res<AvatarLook>>,
    time: Extract<Res<bevy::time::Time>>,
) {
    if main_look.is_changed() {
        look.0 = main_look.clone();
    }
    avatars.list.clear();
    avatars.eyes = eyes.iter().map(|(camera, avatar)| (camera, avatar.0)).collect();
    let step = time.delta_secs();
    let mut views = cameras.0.values().filter_map(|c| c.seen.as_ref());
    // With several cameras, one of them may be close.
    let only = views.next().filter(|_| views.next().is_none());
    for (entity, vrm, drawn, visible, layers, silent) in &all {
        if !visible.get() {
            continue;
        }
        let mut gpu = lock(&drawn.gpu);
        if let Some(moved) = drawn.moved {
            gpu.update(&queue, vrm, moved);
        }
        if settings.crowds {
            let due = match only {
                Some(seen) => gpu.due(step, &seen.scene.camera, seen.size),
                None => Some(step),
            };
            *lock(&drawn.due) = due;
        }
        drop(gpu);
        let at = vrm.nodes.placement;
        avatars.list.push(Extracted {
            entity,
            gpu: drawn.gpu.clone(),
            // About the middle of the body.
            place: Vec3::from_array(
                (at.translation + at.rotation * oxivrm::glam::Vec3::Y * at.scale).to_array(),
            ),
            layers: layers.cloned().unwrap_or_default(),
            casts: !silent,
        });
    }
}

fn make_renderers(
    views: Query<(&ViewTarget, &Msaa), With<ExtractedCamera>>,
    cameras: Query<Entity, With<ExtractedCamera>>,
    lamps: Query<Entity, With<ShadowView>>,
    (settings, look): (Res<Settings>, Res<Look>),
    (device, queue): (Res<RenderDevice>, Res<RenderQueue>),
    mut renderers: ResMut<Renderers>,
    (mut states, mut lamp_casters): (ResMut<Cameras>, ResMut<LampCasters>),
) {
    for (target, msaa) in &views {
        let format = (target.main_texture_format(), msaa.samples());
        renderers.0.entry(format).or_insert_with(|| {
            let (device, queue) = (device.wgpu_device().clone(), (**queue).clone());
            let quality = settings.quality;
            // Compiling shaders takes a moment, and must not stop the game.
            Kind::Working(
                AsyncComputeTaskPool::get()
                    .spawn(async move { Renderer::for_host(&device, &queue, format.0, format.1, quality) }),
            )
        });
    }
    for kind in renderers.0.values_mut() {
        let Kind::Working(task) = kind else { continue };
        let Some(renderer) = block_on(poll_once(task)) else { continue };
        settings.loader.0.get_or_init(|| {
            // The same goes for avatars, which load on another thread at any time.
            let loader = renderer.loader(device.wgpu_device(), &queue).without_submits();
            #[cfg(feature = "crowds")]
            if settings.crowds {
                return loader.for_crowds();
            }
            loader
        });
        *kind = Kind::Ready(Box::new(renderer));
    }
    for kind in renderers.0.values_mut() {
        if let Kind::Ready(renderer) = kind {
            renderer.set_surroundings(look.0.surroundings.clone());
        }
    }
    let alive: HashSet<Entity> = cameras.iter().collect();
    states.0.retain(|entity, _| alive.contains(entity));
    let alive: HashSet<Entity> = lamps.iter().collect();
    lamp_casters.0.retain(|entity, _| alive.contains(entity));
}

/// World to clip space, the camera as the renderer knows it, and whether it has a perspective.
fn camera(view: &ExtractedView, clip_from_view: Mat4) -> (Mat4, Camera, bool) {
    let view_from_world = view.world_from_view.to_matrix().inverse();
    let (exact, p) = (clip_from_view * view_from_world, clip_from_view);
    let zoom = p.y_axis.y;
    let perspective = p.w_axis.w == 0.0;
    let camera = Camera {
        view: mat4(view_from_world),
        fov: 2.0 * (1.0 / zoom).atan(),
        near: if perspective { p.w_axis.z.max(1e-4) } else { (p.w_axis.z - 1.0) / p.z_axis.z },
        shift: match perspective {
            true => oxivrm::glam::Vec2::new(-p.z_axis.x, -p.z_axis.y),
            false => oxivrm::glam::Vec2::new(p.w_axis.x, p.w_axis.y),
        },
        orthographic: (!perspective).then_some(2.0 / zoom),
    };
    (exact, camera, perspective)
}

type CameraParts<'a> = (
    &'a ExtractedView,
    &'a ExtractedCamera,
    &'a ViewTarget,
    &'a Msaa,
    Option<&'a ViewLightEntities>,
    Option<&'a TemporalJitter>,
    Option<&'a RenderLayers>,
    Option<&'a AmbientLight>,
    Option<&'a MainPassResolutionOverride>,
);

#[allow(clippy::too_many_arguments)]
fn prepare(
    current: ViewQuery<CameraParts>,
    shadow_maps: Query<(&ShadowView, &ExtractedView, &LightEntity)>,
    avatars: Res<Avatars>,
    look: Res<Look>,
    lamps: Res<Lamps>,
    renderers: Res<Renderers>,
    mut cameras: ResMut<Cameras>,
    (device, queue): (Res<RenderDevice>, Res<RenderQueue>),
    mut ctx: RenderContext,
) {
    let entity = current.entity();
    let (view, extracted, target, msaa, lights, jitter, layers, ambient, smaller) = current.into_inner();
    let format = (target.main_texture_format(), msaa.samples());
    let Some(renderer) = renderers.ready(format) else { return };
    let device = device.wgpu_device();
    let state = match cameras.0.entry(entity) {
        std::collections::hash_map::Entry::Occupied(entry) if entry.get().format == format => {
            entry.into_mut()
        }
        entry => entry
            .insert_entry(CameraState {
                format,
                view: renderer.host_view(device),
                casters: Vec::new(),
                seen: None,
            })
            .into_mut(),
    };
    state.seen = None;
    let chosen = avatars.on(layers, false);
    let Some(size) = smaller.map(|s| **s).or(extracted.physical_viewport_size) else { return };
    if chosen.is_empty() {
        return;
    }
    let origin = extracted.viewport.as_ref().map_or(Default::default(), |v| v.physical_position);
    let mut clip_from_view = view.clip_from_view;
    if let Some(jitter) = jitter {
        jitter.jitter_projection(&mut clip_from_view, size.as_vec2());
    }
    let (view_proj, camera, perspective) = camera(view, clip_from_view);
    let places: Vec<Vec3> = chosen.iter().map(|a| a.place).collect();
    let (lighting, sun, reflections) =
        light::on_avatars(&lamps, &look.0, extracted.exposure, ambient, &places);
    let own = |avatar: &Entity| chosen.iter().position(|a| a.entity == *avatar);
    let seen = Seen {
        scene: Scene {
            camera,
            lighting,
            style: look.0.style,
            glow: Glow { strength: 0.0, ..Glow::default() },
            background: Background::Transparent,
            first_person: avatars.eyes.get(&view.retained_view_entity.main_entity).and_then(own),
        },
        view_proj,
        size: size.into(),
        origin: origin.into(),
        perspective,
        reflections,
    };

    // The shadow maps of directional lights, which are made anew for each camera.
    let own = lights.map_or(&[][..], |l| &l.lights);
    let mut maps: Vec<_> = own.iter().filter_map(|&e| shadow_maps.get(e).ok()).collect();
    maps.retain(|(.., light)| matches!(light, LightEntity::Directional { .. }));
    let mut shades: Vec<(usize, HostShadow)> = maps
        .iter()
        .filter(|(_, view, _)| Some(*view.retained_view_entity.main_entity) == sun)
        .filter_map(|(map, view, light)| {
            let LightEntity::Directional { cascade_index, .. } = light else { return None };
            Some((*cascade_index, HostShadow { map: depth_of(map)?, view_proj: mat4(clip_from_world(view)) }))
        })
        .collect();
    shades.sort_by_key(|(cascade, _)| *cascade);
    let shades: Vec<HostShadow> = shades.into_iter().map(|(_, shadow)| shadow).collect();

    let guards: Vec<_> = chosen.iter().map(|a| lock(&a.gpu)).collect();
    let models: Vec<&oxivrm_wgpu::Avatar> = guards.iter().map(|g| &**g).collect();
    let recorder = ctx.diagnostic_recorder();
    let recorder = recorder.as_deref();
    let encoder = ctx.command_encoder();
    let span = recorder.time_span(encoder, "oxivrm_pose_and_shadows");
    let picture = seen.picture(&shades);
    renderer.prepare(device, &queue, encoder, &mut state.view, &picture, &models);
    if look.0.style.shadows {
        let casting = chosen.iter().zip(&models).filter(|(a, _)| a.casts).map(|(_, m)| *m);
        let casting: Vec<&oxivrm_wgpu::Avatar> = casting.collect();
        while state.casters.len() < maps.len() {
            state.casters.push(renderer.host_caster(device));
        }
        for ((map, view, _), caster) in maps.iter().zip(&state.casters) {
            cast(
                renderer,
                (device, &queue),
                encoder,
                (caster, Some(&state.view)),
                map,
                view,
                &look.0,
                &casting,
            );
        }
    }
    span.end(encoder);
    state.seen = Some(seen);
}

impl Seen {
    fn picture<'a>(&'a self, shadows: &'a [HostShadow<'a>]) -> HostPicture<'a> {
        HostPicture {
            scene: &self.scene,
            view_proj: mat4(self.view_proj),
            size: self.size,
            origin: self.origin,
            perspective: self.perspective,
            reflections: self.reflections,
            shadows,
        }
    }
}

fn clip_from_world(view: &ExtractedView) -> Mat4 {
    view.clip_from_world.unwrap_or_else(|| view.clip_from_view * view.world_from_view.to_matrix().inverse())
}

fn depth_of(map: &ShadowView) -> Option<&wgpu::TextureView> {
    match &map.depth_attachment.depth_stencil_views {
        DepthStencilViews::DepthOnly { depth_view } => Some(depth_view),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn cast(
    renderer: &Renderer,
    gpu: (&wgpu::Device, &wgpu::Queue),
    encoder: &mut wgpu::CommandEncoder,
    (caster, camera): (&HostCaster, Option<&HostView>),
    map: &ShadowView,
    view: &ExtractedView,
    look: &AvatarLook,
    avatars: &[&oxivrm_wgpu::Avatar],
) {
    let attachment = map.depth_attachment.get_attachment(StoreOp::Store);
    let (matrix, size) = (mat4(clip_from_world(view)), view.viewport.z);
    renderer.cast(gpu, encoder, caster, camera, attachment, matrix, size, &look.style, avatars);
}

/// The shadow maps of point and spot lights.
#[allow(clippy::too_many_arguments)]
fn cast_from_lamps(
    current: ViewQuery<(&ShadowView, &ExtractedView, Option<&RenderLayers>)>,
    avatars: Res<Avatars>,
    look: Res<Look>,
    renderers: Res<Renderers>,
    mut casters: ResMut<LampCasters>,
    (device, queue): (Res<RenderDevice>, Res<RenderQueue>),
    mut ctx: RenderContext,
) {
    let entity = current.entity();
    let (map, view, layers) = current.into_inner();
    let Some(renderer) = renderers.any().filter(|_| look.0.style.shadows) else { return };
    let chosen = avatars.on(layers, true);
    if chosen.is_empty() {
        return;
    }
    let guards: Vec<_> = chosen.iter().map(|a| lock(&a.gpu)).collect();
    let models: Vec<&oxivrm_wgpu::Avatar> = guards.iter().map(|g| &**g).collect();
    let device = device.wgpu_device();
    let caster = casters.0.entry(entity).or_insert_with(|| renderer.host_caster(device));
    cast(renderer, (device, &queue), ctx.command_encoder(), (caster, None), map, view, &look.0, &models);
}

fn draw(
    current: ViewQuery<(&ViewTarget, &ViewDepthStencilTexture, Option<&RenderLayers>)>,
    avatars: Res<Avatars>,
    renderers: Res<Renderers>,
    cameras: Res<Cameras>,
    mut ctx: RenderContext,
) {
    let Some(state) = cameras.0.get(&current.entity()) else { return };
    let (target, depth, layers) = current.into_inner();
    let (Some(seen), Some(renderer)) = (&state.seen, renderers.ready(state.format)) else { return };
    if state.view.is_empty() {
        return;
    }
    // The same avatars in the same order as in `prepare`.
    let guards: Vec<_> = avatars.on(layers, false).into_iter().map(|a| lock(&a.gpu)).collect();
    let models: Vec<&oxivrm_wgpu::Avatar> = guards.iter().map(|g| &**g).collect();
    let (color, depth) = (target.get_color_attachment(), depth.get_attachment(StoreOp::Store));
    let recorder = ctx.diagnostic_recorder();
    let recorder = recorder.as_deref();
    let encoder = ctx.command_encoder();
    let span = recorder.time_span(encoder, "oxivrm_avatars");
    renderer.draw(encoder, &state.view, &seen.picture(&[]), color, depth, &models);
    span.end(encoder);
}
