//! Runs Bevy without a window, and checks what it draws. Skips everything if there is no sample
//! avatar, or no GPU or software renderer. Set `PICTURES` to a folder to keep the pictures.

#[path = "../../oxivrm-wgpu/examples/common/turns.rs"]
mod turns;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use bevy::{
    asset::{AssetPlugin, UnapprovedPathMode},
    camera::{Hdr, RenderTarget, ScalingMode, Viewport, visibility::RenderLayers},
    light::GlobalAmbientLight,
    prelude::*,
    render::{
        RenderPlugin,
        render_resource::TextureFormat,
        renderer::{RenderAdapterInfo, RenderDevice, RenderQueue},
        view::screenshot::{Screenshot, ScreenshotCaptured},
    },
    time::TimeUpdateStrategy,
    window::ExitCondition,
};
use oxivrm_bevy::{
    Avatar, AvatarLook, AvatarPlugin, Bone, Drawn, FirstPerson, Held, LightSource, Lighting, Motion, Mount,
    Surroundings, Vrm,
};

const SIZE: UVec2 = UVec2::new(320, 400);

struct Stage {
    app: App,
    target: Handle<Image>,
    name: &'static str,
}

/// Bevy with a floor, a sun, a camera that looks at the origin, and nothing else.
fn stage(name: &'static str, plugin: AvatarPlugin) -> Option<Stage> {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../avatars");
    if !std::path::Path::new(folder).join("sample-b.vrm").exists() {
        assert!(
            std::env::var_os("SKIP_MISSING").is_some(),
            "run scripts/fetch-avatars.sh, see Tests in README.md"
        );
        eprintln!("skipped: run scripts/fetch-avatars.sh");
        return None;
    }
    turns::wait();
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin { primary_window: None, exit_condition: ExitCondition::DontExit, ..default() })
            .set(AssetPlugin {
                file_path: folder.into(),
                unapproved_path_mode: UnapprovedPathMode::Allow,
                ..default()
            })
            .set(RenderPlugin { synchronous_pipeline_compilation: true, ..default() })
            .disable::<bevy::winit::WinitPlugin>(),
    );
    app.add_plugins(plugin);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(16)));
    app.insert_resource(GlobalAmbientLight { brightness: 200.0, ..default() });
    app.finish();
    app.cleanup();
    if app.world().get_resource::<RenderAdapterInfo>().is_none() {
        assert!(
            std::env::var_os("SKIP_MISSING").is_some(),
            "no GPU or software renderer found, see Tests in README.md"
        );
        eprintln!("skipped: no GPU or software renderer found");
        return None;
    }
    let image = Image::new_target_texture(SIZE.x, SIZE.y, TextureFormat::Rgba8UnormSrgb, None);
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let mut stage = Stage { app, target, name };
    stage.thing(Cuboid::new(20.0, 0.1, 20.0), Color::srgb(0.5, 0.5, 0.5), Vec3::new(0.0, -0.05, 0.0));
    stage.app.world_mut().spawn((
        DirectionalLight { illuminance: 2500.0, shadow_maps_enabled: true, ..default() },
        Transform::from_xyz(1.5, 2.0, 1.5).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    Some(stage)
}

fn default_stage(name: &'static str) -> Option<(Stage, Entity, Entity)> {
    let mut stage = stage(name, AvatarPlugin::default())?;
    let camera = stage.camera(());
    let avatar = stage.avatar("sample-b.vrm", Vec3::ZERO);
    Some((stage, camera, avatar))
}

fn view() -> Transform {
    Transform::from_xyz(0.0, 1.2, 4.0).looking_at(Vec3::new(0.0, 0.8, 0.0), Vec3::Y)
}

impl Stage {
    fn camera(&mut self, more: impl Bundle) -> Entity {
        let target = RenderTarget::Image(self.target.clone().into());
        let lens = Projection::from(PerspectiveProjection { fov: 0.6, ..default() });
        let camera = self.app.world_mut().spawn((Camera3d::default(), target, lens, view(), Hdr)).id();
        self.app.world_mut().entity_mut(camera).insert(more);
        camera
    }

    fn thing(&mut self, mesh: impl Into<Mesh>, color: Color, at: Vec3) -> Entity {
        let world = self.app.world_mut();
        let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
        let material = StandardMaterial { base_color: color, perceptual_roughness: 1.0, ..default() };
        let material = world.resource_mut::<Assets<StandardMaterial>>().add(material);
        world.spawn((Mesh3d(mesh), MeshMaterial3d(material), Transform::from_translation(at))).id()
    }

    fn avatar(&mut self, file: &'static str, at: Vec3) -> Entity {
        let file = self.app.world().resource::<AssetServer>().load(file);
        self.app.world_mut().spawn((Avatar(file), Transform::from_translation(at))).id()
    }

    /// Runs until all avatars are there, and a little longer.
    fn load(&mut self) {
        for _ in 0..3000 {
            self.app.update();
            let world = self.app.world_mut();
            let waiting = world.query_filtered::<(), (With<Avatar>, Without<Drawn>)>().iter(world).count();
            if waiting == 0 {
                self.run(4);
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the avatars do not appear");
    }

    fn run(&mut self, frames: usize) {
        (0..frames).for_each(|_| self.app.update());
    }

    /// The picture as rows of pixels.
    fn picture(&mut self, what: &str) -> Vec<[u8; 4]> {
        self.run(3);
        let taken = Arc::new(Mutex::new(None));
        let place = taken.clone();
        let shot = Screenshot::image(self.target.clone());
        self.app.world_mut().spawn(shot).observe(move |captured: On<ScreenshotCaptured>| {
            *place.lock().unwrap() = Some(captured.image.clone());
        });
        for i in 0..2000 {
            self.app.update();
            if i > 20 {
                // The thread that saves it may be busy with loading avatars for other tests.
                std::thread::sleep(Duration::from_millis(5));
            }
            if let Some(image) = taken.lock().unwrap().take() {
                if let Some(folder) = std::env::var_os("PICTURES") {
                    let path = std::path::Path::new(&folder).join(format!("{}-{what}.png", self.name));
                    image.clone().try_into_dynamic().unwrap().to_rgb8().save(path).unwrap();
                }
                return image.data.unwrap().as_chunks::<4>().0.to_vec();
            }
        }
        panic!("no picture");
    }

    fn set<C: Component<Mutability = bevy::ecs::component::Mutable>>(
        &mut self,
        entity: Entity,
        change: impl FnOnce(&mut C),
    ) {
        change(&mut self.app.world_mut().get_mut::<C>(entity).unwrap());
    }
}

/// How many pixels in a part of the picture differ clearly. The part is given in shares of it.
fn changed(a: &[[u8; 4]], b: &[[u8; 4]], x: std::ops::Range<f32>, y: std::ops::Range<f32>) -> usize {
    let inside = |i: &usize| {
        let (u, v) = ((i % SIZE.x as usize) as f32, (i / SIZE.x as usize) as f32);
        x.contains(&(u / SIZE.x as f32)) && y.contains(&(v / SIZE.y as f32))
    };
    let differs = |i: &usize| (0..3).any(|k| a[*i][k].abs_diff(b[*i][k]) > 6);
    (0..a.len()).filter(inside).filter(differs).count()
}

fn all(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
    changed(a, b, 0.0..1.0, 0.0..1.0)
}

fn mean(pixels: impl Iterator<Item = [u8; 4]>) -> f32 {
    let list: Vec<f32> = pixels.map(|p| (p[0] as f32 + p[1] as f32 + p[2] as f32) / 3.0).collect();
    list.iter().sum::<f32>() / list.len() as f32
}

/// How bright the chest of an avatar at the origin is.
fn body(pixels: &[[u8; 4]]) -> f32 {
    let inside = pixels.iter().enumerate().filter(|(i, _)| {
        let (x, y) = (i % SIZE.x as usize, i / SIZE.x as usize);
        (145..175).contains(&x) && (110..200).contains(&y)
    });
    mean(inside.map(|(_, p)| *p))
}

#[test]
fn avatars_and_objects_hide_each_other() {
    let Some((mut stage, _, avatar)) = default_stage("hiding") else { return };
    stage.load();
    let free = stage.picture("free");
    stage.set::<Visibility>(avatar, |v| *v = Visibility::Hidden);
    let empty = stage.picture("empty");
    assert!(all(&free, &empty) > 3000, "the avatar is there");
    stage.set::<Visibility>(avatar, |v| *v = Visibility::Visible);
    // It covers the whole avatar, seen from the camera.
    let wall = stage.thing(Cuboid::new(2.0, 2.4, 0.05), Color::srgb(0.2, 0.4, 0.9), Vec3::new(0.0, 1.2, 1.0));
    let with_avatar = stage.picture("wall-in-front");
    stage.set::<Visibility>(avatar, |v| *v = Visibility::Hidden);
    let without = stage.picture("wall-alone");
    assert_eq!(changed(&with_avatar, &without, 0.2..0.8, 0.1..0.7), 0, "nothing shines through a wall");

    stage.set::<Visibility>(avatar, |v| *v = Visibility::Visible);
    stage.set::<Transform>(wall, |t| t.translation.z = -1.0);
    let in_front = stage.picture("wall-behind");
    stage.set::<Visibility>(avatar, |v| *v = Visibility::Hidden);
    let alone = stage.picture("wall-behind-alone");
    assert!(all(&in_front, &alone) > 3000, "an avatar hides the wall behind it");

    // A post through the body leaves both sides of it visible.
    stage.app.world_mut().despawn(wall);
    let post = stage.thing(Cuboid::new(0.1, 2.4, 0.1), Color::srgb(0.9, 0.3, 0.1), Vec3::new(0.0, 1.2, 0.5));
    stage.set::<Visibility>(avatar, |v| *v = Visibility::Visible);
    let behind = stage.picture("post");
    stage.set::<Visibility>(avatar, |v| *v = Visibility::Hidden);
    let alone = stage.picture("post-alone");
    assert_eq!(changed(&behind, &alone, 0.49..0.51, 0.1..0.7), 0, "the post hides the middle");
    assert!(
        changed(&behind, &alone, 0.0..0.45, 0.0..1.0) > 500
            && changed(&behind, &alone, 0.55..1.0, 0.0..1.0) > 500
    );
    stage.app.world_mut().despawn(post);
}

#[test]
fn glass_in_front_tints_avatars() {
    let Some((mut stage, _, avatar)) = default_stage("glass") else { return };
    let world = stage.app.world_mut();
    let mesh = world.resource_mut::<Assets<Mesh>>().add(Cuboid::new(1.0, 2.4, 0.02));
    let glass = StandardMaterial {
        base_color: Color::srgba(0.0, 0.0, 1.0, 0.5),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        ..default()
    };
    let material = world.resource_mut::<Assets<StandardMaterial>>().add(glass);
    let glass =
        world.spawn((Mesh3d(mesh), MeshMaterial3d(material), Transform::from_xyz(0.0, 1.2, 1.0))).id();
    stage.load();
    let tinted = stage.picture("front");
    stage.set::<Visibility>(avatar, |v| *v = Visibility::Hidden);
    let alone = stage.picture("alone");
    assert!(all(&tinted, &alone) > 3000, "the avatar shows through glass");
    stage.set::<Visibility>(avatar, |v| *v = Visibility::Visible);
    stage.set::<Visibility>(glass, |v| *v = Visibility::Hidden);
    let clear = stage.picture("clear");
    assert!(all(&tinted, &clear) > 3000, "and glass colors it");
}

#[test]
fn avatars_cast_shadows_on_objects() {
    let Some((mut stage, _, avatar)) = default_stage("casting") else { return };
    stage.load();
    let with = stage.picture("with");
    stage.app.world_mut().entity_mut(avatar).insert(bevy::light::NotShadowCaster);
    let without = stage.picture("without");
    // The sun stands to the right and in front, so the shadow falls to the left and behind.
    let count = changed(&with, &without, 0.0..0.5, 0.4..1.0);
    assert!(count > 800, "{count} pixels of the floor are in the shadow");
    stage.app.world_mut().entity_mut(avatar).remove::<bevy::light::NotShadowCaster>();
    // Out of the picture, close to the sun.
    stage.set::<Transform>(avatar, |t| t.translation = Vec3::new(1.5, 1.0, 1.5) * 1.6);
    let outside = stage.picture("outside");
    stage.set::<Visibility>(avatar, |v| *v = Visibility::Hidden);
    let gone = stage.picture("gone");
    assert!(all(&outside, &gone) > 300, "an avatar outside the picture still casts a shadow into it");
}

#[test]
fn lamps_cast_shadows_of_avatars_too() {
    let Some((mut stage, _, avatar)) = default_stage("lamps") else { return };
    let world = stage.app.world_mut();
    let sun = world.query_filtered::<Entity, With<DirectionalLight>>().single(world).unwrap();
    world.despawn(sun);
    let place = Transform::from_xyz(2.0, 2.5, 2.0).looking_at(Vec3::new(0.0, 0.5, 0.0), Vec3::Y);
    let spot = SpotLight { intensity: 1_000_000.0, shadow_maps_enabled: true, outer_angle: 0.7, ..default() };
    let spot = world.spawn((spot, place)).id();
    stage.load();
    let check = |what: &str, stage: &mut Stage| {
        let with = stage.picture(&format!("{what}-with"));
        stage.app.world_mut().entity_mut(avatar).insert(bevy::light::NotShadowCaster);
        let without = stage.picture(&format!("{what}-without"));
        stage.app.world_mut().entity_mut(avatar).remove::<bevy::light::NotShadowCaster>();
        let count = changed(&with, &without, 0.0..0.5, 0.3..1.0);
        assert!(count > 500, "{what}: {count} pixels of the floor are in the shadow");
        assert!(body(&with) > 30.0, "{what}: the lamp lights the avatar");
    };
    check("spot", &mut stage);
    let world = stage.app.world_mut();
    world.despawn(spot);
    let point = PointLight { intensity: 1_000_000.0, shadow_maps_enabled: true, ..default() };
    world.spawn((point, Transform::from_xyz(2.0, 2.5, 2.0)));
    check("point", &mut stage);
}

#[test]
fn objects_shade_avatars() {
    let Some((mut stage, _, _)) = default_stage("shaded") else { return };
    stage.load();
    let free = stage.picture("free");
    // Between the sun and the avatar, above the picture.
    let roof = stage.thing(Cuboid::new(3.0, 0.1, 3.0), Color::WHITE, Vec3::new(1.5, 3.0, 1.5));
    let shaded = stage.picture("roof");
    let (light, dark) = (body(&free), body(&shaded));
    assert!(dark < light * 0.95, "a roof makes the avatar darker: {dark} instead of {light}");
    stage.set::<Transform>(roof, |t| t.translation = Vec3::new(-1.5, 3.0, -1.5));
    let behind = stage.picture("roof-behind");
    assert!((body(&behind) - light).abs() < 2.0, "a roof behind it does not");
}

#[test]
fn draws_for_several_cameras() {
    let Some((mut stage, left, _)) = default_stage("split") else { return };
    let half = UVec2::new(SIZE.x / 2, SIZE.y);
    let part = |x| Some(Viewport { physical_position: UVec2::new(x, 0), physical_size: half, ..default() });
    stage.set::<Camera>(left, |c| c.viewport = part(0));
    let right = stage.camera(());
    stage.set::<Camera>(right, |c| {
        c.viewport = part(half.x);
        c.order = 1;
        c.clear_color = ClearColorConfig::None;
    });
    stage.load();
    let both = stage.picture("both");
    let row = |i: usize| &both[i * SIZE.x as usize..(i + 1) * SIZE.x as usize];
    let wrong = (0..SIZE.y as usize).map(|y| {
        let (a, b) = row(y).split_at(half.x as usize);
        a.iter().zip(b).filter(|(a, b)| (0..3).any(|k| a[k].abs_diff(b[k]) > 8)).count()
    });
    assert!(wrong.sum::<usize>() < 30, "both halves show the same");
    stage.set::<Transform>(right, |t| {
        *t = Transform::from_xyz(3.0, 1.2, -2.5).looking_at(Vec3::new(0.0, 0.8, 0.0), Vec3::Y);
    });
    let other = stage.picture("other-side");
    assert!(changed(&both, &other, 0.0..0.5, 0.0..1.0) < 30, "the left one stays the same");
    assert!(changed(&both, &other, 0.5..1.0, 0.0..1.0) > 3000);
    stage.app.world_mut().entity_mut(right).insert(RenderLayers::layer(3));
    let hidden = stage.picture("other-layer");
    assert!(changed(&other, &hidden, 0.5..1.0, 0.0..1.0) > 1000, "a camera of another layer sees nothing");
    stage.app.world_mut().entity_mut(right).remove::<RenderLayers>();
    stage.set::<Camera>(right, |c| c.is_active = false);
    stage.run(4);
    stage.set::<Camera>(right, |c| c.is_active = true);
    assert_eq!(all(&other, &stage.picture("on-again")), 0, "a camera can be turned off and on");
}

#[test]
fn works_without_perspective_smooth_edges_or_hdr() {
    let Some((mut stage, camera, avatar)) = default_stage("cameras") else { return };
    stage.load();
    let check = |what: &str, stage: &mut Stage| {
        // A new kind of picture needs a new renderer, which is made on another thread.
        for _ in 0..40 {
            stage.run(1);
            std::thread::sleep(Duration::from_millis(50));
        }
        let with = stage.picture(what);
        stage.set::<Visibility>(avatar, |v| *v = Visibility::Hidden);
        let without = stage.picture(&format!("{what}-empty"));
        stage.set::<Visibility>(avatar, |v| *v = Visibility::Visible);
        let count = all(&with, &without);
        assert!(count > 3000, "{what}: {count} pixels show the avatar");
    };
    check("normal", &mut stage);
    stage.app.world_mut().entity_mut(camera).insert(Msaa::Off);
    check("no-msaa", &mut stage);
    stage.app.world_mut().entity_mut(camera).remove::<Hdr>();
    check("no-hdr", &mut stage);
    let flat = OrthographicProjection {
        scaling_mode: ScalingMode::FixedVertical { viewport_height: 2.2 },
        ..OrthographicProjection::default_3d()
    };
    stage.app.world_mut().entity_mut(camera).insert(Projection::from(flat));
    check("no-perspective", &mut stage);
    let with = stage.picture("no-perspective-rim");
    stage.app.world_mut().resource_mut::<AvatarLook>().rim.color = [0.0; 3];
    let without = stage.picture("no-perspective-no-rim");
    let count = all(&with, &without);
    assert!((100..5000).contains(&count), "{count} pixels have light on the edges");
}

#[test]
fn first_person_leaves_out_only_the_head() {
    let Some((mut stage, camera, avatar)) = default_stage("eyes") else { return };
    stage.load();
    let whole = stage.picture("whole");
    stage.app.world_mut().entity_mut(camera).insert(FirstPerson(avatar));
    let headless = stage.picture("headless");
    let head = changed(&whole, &headless, 0.4..0.6, 0.1..0.32);
    let rest = changed(&whole, &headless, 0.0..1.0, 0.55..1.0);
    assert!(head > 500 && rest < 30, "{head} pixels of the head and {rest} of the rest and the shadow");

    // Through the eyes, turned and scaled.
    let place = Transform::from_xyz(0.5, 0.0, 0.0).with_rotation(Quat::from_rotation_y(2.0));
    stage.set::<Transform>(avatar, |t| *t = place.with_scale(Vec3::splat(1.2)));
    stage.run(1);
    let mount = FirstPerson::eyes(stage.app.world().get::<Vrm>(avatar).unwrap()).unwrap();
    stage.app.world_mut().entity_mut(camera).insert(Held { by: avatar, mount });
    let seen = stage.picture("through");
    let view = stage.app.world().get::<GlobalTransform>(camera).unwrap();
    let ahead = place.rotation * Vec3::Z;
    assert!(view.forward().dot(ahead) > 0.999 && view.up().y > 0.999, "it looks where the head points");
    let height = view.translation().y;
    assert!((1.2..2.2).contains(&height), "at the height of the eyes: {height}");
    stage.set::<Visibility>(avatar, |v| *v = Visibility::Hidden);
    let free = stage.picture("through-hidden");
    assert!(changed(&seen, &free, 0.0..1.0, 0.0..0.5) < 30, "nothing of the head is in the way");
}

#[test]
fn shiny_parts_reflect_the_surroundings() {
    let Some(mut stage) = stage("shiny", AvatarPlugin::default()) else { return };
    stage.camera(());
    stage.avatar("VRMC_vrm_expressions_isBinary_Overridden.vrm", Vec3::ZERO);
    stage.load();
    let dull = stage.picture("without");
    let world = stage.app.world();
    let (device, queue) = (world.resource::<RenderDevice>(), world.resource::<RenderQueue>());
    let studio = Surroundings::studio(device.wgpu_device(), queue);
    stage.app.world_mut().resource_mut::<AvatarLook>().surroundings = Some(studio);
    let shiny = stage.picture("with");
    let count = all(&dull, &shiny);
    assert!(count > 200, "{count} pixels show reflections");
    stage.app.world_mut().resource_mut::<AvatarLook>().surroundings = None;
    assert_eq!(all(&dull, &stage.picture("again")), 0);
}

#[test]
fn hands_hold_things_and_files_are_shared() {
    let Some((mut stage, _, first)) = default_stage("holding") else { return };
    let second = stage.avatar("sample-b.vrm", Vec3::new(0.7, 0.0, -0.5));
    stage.load();
    let world = stage.app.world();
    let bytes = [first, second].map(|a| world.get::<Drawn>(a).unwrap().gpu_bytes());
    assert!(bytes[0] > 0);
    stage.set::<Transform>(second, |t| t.rotation = Quat::from_rotation_y(1.0));
    let mount = Mount::grip(stage.app.world().get::<Vrm>(first).unwrap(), Bone::RightHand).unwrap();
    let ball = stage.thing(Sphere::new(0.06), Color::srgb(1.0, 0.1, 0.1), Vec3::ZERO);
    let child = stage.thing(Sphere::new(0.03), Color::srgb(0.1, 1.0, 0.1), Vec3::Y * 0.1);
    stage.app.world_mut().entity_mut(ball).insert(Held { by: first, mount }).add_child(child);
    stage.set::<Transform>(first, |t| t.translation.x = -0.4);
    stage.picture("ball");
    let world = stage.app.world();
    let hand = world.get::<Vrm>(first).unwrap();
    let hand = hand.humanoid.world(&hand.nodes, Bone::RightHand).unwrap().0;
    let place = |e| world.get::<GlobalTransform>(e).unwrap().translation();
    assert!(place(ball).distance(Vec3::from_array(hand.to_array())) < 0.15);
    assert!((place(ball).distance(place(child)) - 0.1).abs() < 0.02, "children come along");
}

#[test]
fn a_fixed_light_ignores_the_world() {
    let Some((mut stage, _, avatar)) = default_stage("fixed") else { return };
    stage.app.world_mut().resource_mut::<AvatarLook>().light = LightSource::Fixed(Lighting::SUNSET);
    stage.load();
    let body = |stage: &mut Stage, what: &str| {
        let with = stage.picture(what);
        stage.set::<Visibility>(avatar, |v| *v = Visibility::Hidden);
        let without = stage.picture("empty");
        stage.set::<Visibility>(avatar, |v| *v = Visibility::Visible);
        let pairs = with.into_iter().zip(without);
        mean(pairs.filter(|(a, b)| (0..3).any(|k| a[k].abs_diff(b[k]) > 6)).map(|(a, _)| a))
    };
    body(&mut stage, "sun");
    let world = stage.app.world_mut();
    let sun = world.query_filtered::<Entity, With<DirectionalLight>>().single(world).unwrap();
    world.despawn(sun);
    let dark = body(&mut stage, "no-sun");
    assert!(dark > 40.0, "the avatar stays lit: {dark}");
}

#[cfg(feature = "crowds")]
#[test]
fn crowds_look_the_same_and_keep_moving() {
    let Some(mut stage) = stage("crowd", AvatarPlugin { crowds: true, ..default() }) else { return };
    stage.camera(());
    let ids: Vec<Entity> = (0..6)
        .map(|i| stage.avatar("sample-b.vrm", Vec3::new(i as f32 - 2.5, 0.0, -4.0 * i as f32)))
        .collect();
    stage.load();
    let far = ids[5];
    let turn = oxivrm_bevy::oxivrm::glam::Quat::from_rotation_z(1.2);
    let hand = |stage: &Stage| {
        let vrm = stage.app.world().get::<Vrm>(far).unwrap();
        vrm.humanoid.world(&vrm.nodes, Bone::LeftHand).unwrap().0
    };
    let before = hand(&stage);
    stage.set::<Vrm>(far, |v| v.humanoid.set_rotation(Bone::LeftUpperArm, turn));
    stage.run(20);
    assert!(before.distance(hand(&stage)) > 0.2, "distant avatars move, too");
    stage.picture("six");
}

#[test]
fn motions_play_and_stop() {
    let Some((mut stage, camera, avatar)) = default_stage("motion") else { return };
    let file = stage.app.world().resource::<AssetServer>().load("sample.vrma");
    stage.app.world_mut().entity_mut(avatar).insert(Motion(file));
    stage.load();
    let pose = |stage: &Stage| {
        let vrm = stage.app.world().get::<Vrm>(avatar).unwrap();
        [Bone::Hips, Bone::Head, Bone::RightHand, Bone::LeftFoot]
            .map(|bone| vrm.humanoid.world(&vrm.nodes, bone).unwrap())
    };
    let moved = |a: &[(_, oxivrm_bevy::oxivrm::glam::Quat); 4],
                 b: &[(_, oxivrm_bevy::oxivrm::glam::Quat); 4]| {
        a.iter()
            .zip(b)
            .map(|(a, b): (&(oxivrm_bevy::oxivrm::glam::Vec3, _), _)| {
                a.0.distance(b.0) + a.1.angle_between(b.1)
            })
            .fold(0.0, f32::max)
    };
    // Drawing would only take time.
    stage.set::<Camera>(camera, |c| c.is_active = false);
    let rest = pose(&stage);
    let mut most = 0f32;
    for _ in 0..30 {
        stage.run(4);
        most = most.max(moved(&rest, &pose(&stage)));
    }
    assert!(most > 0.1, "the animation moves the avatar: {most}");
    stage.app.world_mut().entity_mut(avatar).remove::<Motion>();
    stage.run(40);
    let still = pose(&stage);
    stage.run(10);
    assert!(moved(&still, &pose(&stage)) < 0.01, "it stands still again");
}

#[test]
fn an_avatar_can_change_its_file() {
    let Some((mut stage, _, avatar)) = default_stage("changing") else { return };
    stage.load();
    let name = |stage: &Stage| stage.app.world().get::<Vrm>(avatar).unwrap().meta.name.clone();
    let (old, before) = (name(&stage), stage.picture("before"));
    let file = stage.app.world().resource::<AssetServer>().load("sample-a.vrm");
    stage.set::<Avatar>(avatar, |a| a.0 = file);
    for _ in 0..2000 {
        stage.run(1);
        if name(&stage) != old {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_ne!(name(&stage), old, "the new avatar has replaced the old one");
    let after = stage.picture("after");
    assert!(all(&before, &after) > 1000);
}
