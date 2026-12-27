//! An avatar in a small world with boxes, a sun and a lamp.
//!
//! ```sh
//! cargo run --release --example avatar -- avatar.vrm dance.vrma
//! ```
//!
//! More options after the files: `count=20` avatars, `picture=out.png` saves a picture after a few
//! seconds and quits, `times` prints how long frames take, `plain` leaves Bevy's tone mapping on,
//! and `close` starts with the face.
//!
//! Drag with the left mouse button to look around, and use the wheel to zoom.
//! 1 to 5: expressions. L: idle life. H: hide. S: shadows on the body. T: tone mapping.

use std::{path::PathBuf, time::Duration};

use bevy::{
    asset::{AssetPlugin, UnapprovedPathMode},
    camera::Hdr,
    core_pipeline::tonemapping::Tonemapping,
    diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin},
    input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll},
    light::GlobalAmbientLight,
    prelude::*,
    render::{
        RenderPlugin,
        diagnostic::RenderDiagnosticsPlugin,
        settings::{MemoryHints, RenderCreation, WgpuSettings},
        view::screenshot::{Screenshot, save_to_disk},
    },
    window::PresentMode,
    winit::{UpdateMode, WinitSettings},
};
use oxivrm_bevy::{Avatar, AvatarLook, AvatarPlugin, BodyShadow, Drawn, Motion, Preset, Vrm};

#[derive(Resource, Clone, Default)]
struct Options {
    avatar: PathBuf,
    motion: Option<PathBuf>,
    count: usize,
    picture: Option<PathBuf>,
    times: bool,
    plain: bool,
    close: bool,
}

#[derive(Component)]
struct Orbit {
    yaw: f32,
    pitch: f32,
    distance: f32,
    height: f32,
}

fn options() -> Option<Options> {
    let mut options = Options { count: 1, ..default() };
    let mut files = Vec::new();
    for argument in std::env::args().skip(1) {
        match argument.split_once('=') {
            Some(("count", n)) => options.count = n.parse().ok()?,
            Some(("picture", path)) => options.picture = Some(std::path::absolute(path).ok()?),
            _ if argument == "times" => options.times = true,
            _ if argument == "plain" => options.plain = true,
            _ if argument == "close" => options.close = true,
            _ => files.push(std::path::absolute(argument).ok()?),
        }
    }
    let mut files = files.into_iter();
    options.avatar = files.next()?;
    options.motion = files.next();
    Some(options)
}

fn main() {
    let Some(options) = options() else {
        eprintln!(
            "usage: avatar avatar.vrm [animation] [count=20] [picture=out.png] [times] [plain] [close]"
        );
        return;
    };
    // Reserves memory in small blocks. A large game may be faster with Bevy's default.
    const BLOCK: u64 = 4 << 20;
    let memory_hints = MemoryHints::Manual { suballocated_device_memory_block_size: BLOCK..BLOCK };
    let present_mode = if options.times { PresentMode::AutoNoVsync } else { PresentMode::AutoVsync };
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "oxivrm in Bevy".into(),
                    resolution: (1000, 1200).into(),
                    present_mode,
                    ..default()
                }),
                ..default()
            })
            .set(AssetPlugin { unapproved_path_mode: UnapprovedPathMode::Allow, ..default() })
            .set(RenderPlugin {
                // Otherwise a saved picture can miss what Bevy still compiles.
                synchronous_pipeline_compilation: options.picture.is_some(),
                render_creation: RenderCreation::Automatic(Box::new(WgpuSettings {
                    memory_hints,
                    ..default()
                })),
                ..default()
            }),
    )
    .add_plugins(AvatarPlugin { crowds: options.count > 1, ..default() })
    .insert_resource(GlobalAmbientLight { brightness: 300.0, ..default() })
    .add_systems(Startup, setup)
    .add_systems(Update, (look_around, keys, wake, save, rest));
    if options.times {
        app.add_plugins((FrameTimeDiagnosticsPlugin::default(), RenderDiagnosticsPlugin));
        app.add_systems(Update, print_times);
    }
    app.insert_resource(updates(options.times, false));
    app.insert_resource(options).run();
}

/// How often Bevy draws.
fn updates(times: bool, minimized: bool) -> WinitSettings {
    if minimized {
        // Such a window waits for no screen, so Bevy would run as fast as it can and keep several
        // processor cores busy.
        let rarely = UpdateMode::reactive_low_power(Duration::from_millis(100));
        return WinitSettings { focused_mode: rarely, unfocused_mode: rarely };
    }
    // In Bevy's `Continuous` mode on Windows, each frame waits for a message that the last one asked for.
    // If it got lost, everything would stand still until the next input. This mode also has a timer.
    let steady = UpdateMode::reactive(Duration::from_millis(1));
    let mut updates = WinitSettings { focused_mode: steady, ..WinitSettings::game() };
    if times {
        // Otherwise, Bevy draws at most 60 times per second in the background.
        updates.unfocused_mode = steady;
    }
    updates
}

/// On Windows, a minimized window has no size.
fn rest(
    options: Res<Options>,
    windows: Query<&Window, Changed<Window>>,
    mut settings: ResMut<WinitSettings>,
) {
    for window in &windows {
        *settings = updates(options.times, window.physical_width() == 0);
    }
}

fn setup(
    options: Res<Options>,
    assets: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut commands: Commands,
) {
    let mut add = |mesh: Mesh, color: Color, at: Vec3| {
        let material = StandardMaterial { base_color: color, perceptual_roughness: 0.9, ..default() };
        let mesh = Mesh3d(meshes.add(mesh));
        commands.spawn((mesh, MeshMaterial3d(materials.add(material)), Transform::from_translation(at)));
    };
    add(Cuboid::new(30.0, 0.1, 30.0).into(), Color::srgb(0.45, 0.5, 0.47), Vec3::new(0.0, -0.05, 0.0));
    add(Cuboid::new(0.5, 0.5, 0.5).into(), Color::srgb(0.8, 0.45, 0.3), Vec3::new(-0.45, 0.25, 0.5));
    add(Cuboid::new(0.4, 1.5, 0.4).into(), Color::srgb(0.3, 0.45, 0.75), Vec3::new(0.6, 0.75, -0.6));
    add(Sphere::new(0.25).into(), Color::srgb(0.85, 0.75, 0.3), Vec3::new(0.75, 0.25, 0.35));
    let sun = DirectionalLight { illuminance: 2500.0, shadow_maps_enabled: true, ..default() };
    commands.spawn((sun, Transform::from_xyz(1.5, 2.5, 2.0).looking_at(Vec3::ZERO, Vec3::Y)));

    let avatar = assets.load(options.avatar.clone());
    let motion = options.motion.clone().map(|path| assets.load(path));
    let row = (options.count as f32).sqrt().ceil() as usize;
    for i in 0..options.count {
        let (x, z) = ((i % row) as f32 - (row - 1) as f32 * 0.5, -((i / row) as f32));
        let mut entity = commands.spawn((Avatar(avatar.clone()), Transform::from_xyz(x * 1.2, 0.0, z * 1.2)));
        if let Some(motion) = &motion {
            entity.insert(Motion(motion.clone()));
        }
    }
    let orbit = match options.close {
        true => Orbit { yaw: 0.15, pitch: 0.05, distance: 1.2, height: 1.35 },
        false => Orbit { yaw: 0.25, pitch: 0.15, distance: 4.5, height: 0.85 },
    };
    // Without a tone curve, avatars show the colors that their artists painted.
    let tones = if options.plain { Tonemapping::default() } else { Tonemapping::Linear };
    let lens = Projection::from(PerspectiveProjection { fov: 0.5, ..default() });
    commands.spawn((Camera3d::default(), Hdr, tones, lens, orbit));
}

fn look_around(
    mut camera: Single<(&mut Transform, &mut Orbit)>,
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    wheel: Res<AccumulatedMouseScroll>,
) {
    let (transform, orbit) = &mut *camera;
    if buttons.pressed(MouseButton::Left) {
        orbit.yaw -= motion.delta.x * 0.005;
        orbit.pitch = (orbit.pitch + motion.delta.y * 0.005).clamp(-0.2, 1.5);
    }
    orbit.distance = (orbit.distance * (1.0 - wheel.delta.y * 0.1)).clamp(0.4, 60.0);
    let middle = Vec3::Y * orbit.height;
    let turn = Quat::from_euler(EulerRot::YXZ, orbit.yaw, -orbit.pitch, 0.0);
    **transform =
        Transform::from_translation(middle + turn * Vec3::Z * orbit.distance).looking_at(middle, Vec3::Y);
}

/// Lets avatars blink and breathe as soon as they are there.
fn wake(mut avatars: Query<(Entity, &mut Vrm), Added<Vrm>>) {
    for (entity, mut vrm) in &mut avatars {
        let seed = entity.index_u32() as u64;
        vrm.expressions.blinking = Some(oxivrm_bevy::oxivrm::Blinking::new(seed));
        #[cfg(feature = "limbs")]
        {
            vrm.life = Some(oxivrm_bevy::oxivrm::Life::new(seed));
        }
    }
}

fn keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut avatars: Query<(&mut Vrm, &mut Visibility)>,
    mut look: ResMut<AvatarLook>,
    mut tones: Single<&mut Tonemapping>,
) {
    use Preset::{Angry, Happy, Relaxed, Sad, Surprised};
    let faces = [Happy, Angry, Sad, Relaxed, Surprised];
    let numbers = [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4, KeyCode::Digit5];
    for (mut vrm, mut visibility) in &mut avatars {
        if let Some(face) = numbers.iter().position(|k| keys.just_pressed(*k)) {
            for (i, other) in faces.into_iter().enumerate() {
                vrm.expressions.fade(other, if i == face { 1.0 } else { 0.0 }, 0.3);
            }
        }
        #[cfg(feature = "limbs")]
        if keys.just_pressed(KeyCode::KeyL) {
            let life = oxivrm_bevy::oxivrm::Life::new(1);
            vrm.life = if vrm.life.is_some() { None } else { Some(life) };
        }
        if keys.just_pressed(KeyCode::KeyH) {
            visibility.toggle_inherited_hidden();
        }
    }
    if keys.just_pressed(KeyCode::KeyS) {
        let on = look.style.body_shadow.is_some();
        look.style.body_shadow = if on { None } else { Some(BodyShadow::default()) };
    }
    if keys.just_pressed(KeyCode::KeyT) {
        let on = **tones != Tonemapping::Linear;
        **tones = if on { Tonemapping::Linear } else { Tonemapping::default() };
    }
}

/// Saves a picture two seconds after all avatars have appeared.
#[allow(clippy::too_many_arguments)]
fn save(
    options: Res<Options>,
    time: Res<Time>,
    avatars: Query<Has<Drawn>, With<Avatar>>,
    shots: Query<(), With<Screenshot>>,
    mut waited: Local<f32>,
    mut taken: Local<bool>,
    mut exit: MessageWriter<AppExit>,
    mut commands: Commands,
) {
    let Some(path) = &options.picture else { return };
    if avatars.iter().all(|drawn| drawn) {
        *waited += time.delta_secs();
    }
    if *taken {
        if shots.is_empty() {
            exit.write(AppExit::Success);
        }
    } else if *waited > 2.0 {
        *taken = true;
        commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path.clone()));
    }
}

fn print_times(store: Res<DiagnosticsStore>, time: Res<Time>, mut next: Local<f32>) {
    if time.elapsed_secs() < *next {
        return;
    }
    *next = time.elapsed_secs() + 3.0;
    let shown = |path: &str| path == "frame_time" || path.contains("oxivrm");
    for diagnostic in store.iter().filter(|d| shown(d.path().as_str())) {
        // Old values stay when nothing is drawn, such as in a minimized window.
        let new = diagnostic.measurement().is_some_and(|m| m.time.elapsed().as_secs() < 3);
        let value = diagnostic.smoothed().filter(|_| new).map(|v| format!("{v:.3} {}", diagnostic.suffix));
        println!("{:<60} {}", diagnostic.path().as_str(), value.as_deref().unwrap_or("nothing new"));
    }
    if !store.iter().any(|d| d.path().as_str().contains("oxivrm")) {
        println!("no avatar has been drawn yet, or the graphics card does not tell times");
    }
    println!();
}
