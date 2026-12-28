//! Takes pictures of an avatar: `picture avatar.vrm out.png [mood [quality]]`, or
//! `picture avatar.vrm folder shots.json` for many at once. The moods are
//! studio, day, sunset, night, candle and neon, and the qualities are low,
//! medium and high.

mod common;

use std::error::Error;

use oxivrm::{
    Bone, Gltf, PhysicsView, Vrm,
    glam::{EulerRot, Mat4, Quat, Vec3},
};
use oxivrm_wgpu::{
    Background, Camera, Glow, Light, Lighting, Quality, Renderer, RimLight, Scene, Style, Surroundings,
};
use serde_json::{Value, json};

fn number(value: &Value, default: f32) -> f32 {
    value.as_f64().map_or(default, |v| v as f32)
}

fn three(value: &Value, default: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| number(&value[i], default[i]))
}

fn scene(shot: &Value) -> Scene {
    let (mut lighting, mut background) = common::mood(shot["mood"].as_str().unwrap_or_default());
    if shot["key"].is_array() || shot["key_dir"].is_array() {
        let ambient = three(&shot["sky"], [0.3; 3]);
        lighting = Lighting {
            direction: three(&shot["key_dir"], [0.5, 0.9, 1.2]).into(),
            color: three(&shot["key"], [1.0; 3]),
            sky: ambient,
            ground: three(&shot["ground"], ambient),
            rim: RimLight { color: three(&shot["rim"], [0.0; 3]), width: number(&shot["rim_width"], 0.0) },
            lights: Vec::new(),
        };
    }
    for light in shot["lights"].as_array().into_iter().flatten() {
        let (place, color) = (three(&light["pos"], [0.0; 3]).into(), three(&light["color"], [1.0; 3]));
        lighting.lights.push(match light["point"] == true {
            true => Light::Point { position: place, color },
            false => Light::Directional { direction: place, color },
        });
    }
    if shot["transparent"] == true {
        background = Background::Transparent;
    }
    let target = Vec3::from(three(&shot["target"], [0.0, 1.3, 0.0]));
    let (yaw, pitch) = (number(&shot["yaw"], 15.0).to_radians(), number(&shot["pitch"], 0.0).to_radians());
    let turn = Quat::from_euler(EulerRot::YXZ, yaw, -pitch, 0.0);
    let mut camera = Camera::look_at(target + turn * Vec3::Z * number(&shot["dist"], 1.6), target);
    camera.fov = number(&shot["fov"], 30.0).to_radians();
    camera.orthographic = shot["height"].as_f64().map(|height| height as f32);
    let mut style = match () {
        _ if shot["web"] == true => Style::WEB,
        _ if shot["plain"] == true => Style::PLAIN,
        _ => Style::default(),
    };
    style.shadows = shot["shadow"].as_bool().unwrap_or(style.shadows);
    style.head_shadows = shot["head_shadows"].as_bool().unwrap_or(true);
    if shot["body_shadow"] == true {
        style.body_shadow = Some(Default::default());
    }
    style.web_mixing = shot["web_mixing"] == true;
    style.film = shot["film"].as_f64().map(|v| v as f32);
    style.soft_face = number(&shot["soft_face"], style.soft_face);
    let glow =
        Glow { strength: number(&shot["glow"], if style.extras { 0.12 } else { 0.0 }), ..Glow::default() };
    Scene { camera, lighting, style, glow, background, first_person: None }
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    let [_, file, out, rest @ ..] = &args[..] else {
        return Err("usage: picture avatar.vrm out.png [mood [low|medium|high]]".into());
    };
    let shots = match rest.first().filter(|r| r.ends_with(".json")) {
        Some(shots) => serde_json::from_slice(&std::fs::read(shots)?)?,
        None => json!([{ "w": 900, "h": 1200, "mood": rest.first().map_or("studio", |m| m) }]),
    };
    let gpu = common::gpu().ok_or("no GPU found")?;
    let gltf = Gltf::from_vec(std::fs::read(file)?)?;
    let quality = match rest.get(1).map(String::as_str) {
        Some("low") => Quality::Low,
        Some("medium") => Quality::Medium,
        _ => Quality::High,
    };
    let mut renderer = Renderer::new(&gpu.0, &gpu.1, common::FORMAT, quality);
    for shot in shots.as_array().into_iter().flatten() {
        let mut vrm = Vrm::from_gltf(&gltf)?;
        vrm.humanoid.set_rotation(Bone::LeftUpperArm, Quat::from_rotation_z(-1.2));
        vrm.humanoid.set_rotation(Bone::RightUpperArm, Quat::from_rotation_z(1.2));
        for (bone, angles) in shot["pose"].as_object().into_iter().flatten() {
            let [x, y, z] = three(angles, [0.0; 3]);
            let bone = Bone::from_name(bone).ok_or("unknown bone")?;
            vrm.humanoid.set_rotation(bone, Quat::from_euler(EulerRot::XYZ, x, y, z));
        }
        for (name, weight) in shot["expr"].as_object().into_iter().flatten() {
            vrm.expressions.set(name, number(weight, 1.0));
        }
        vrm.update(0.0);
        for _ in 0..number(&shot["settle"], 0.0) as u32 {
            vrm.update(1.0 / 60.0);
        }
        let loader = renderer.loader(&gpu.0, &gpu.1).neck_shadow(number(&shot["neck_shadow"], 1.0));
        let mut avatar = loader.load(&gltf, &vrm)?;
        avatar.update(&gpu.1, &vrm, number(&shot["time"], 0.0));
        avatar.warnings.iter().chain(&vrm.warnings).for_each(|w| eprintln!("warning: {w}"));
        let size = (number(&shot["w"], 640.0) as u32, number(&shot["h"], 640.0) as u32);
        let mut scene = scene(shot);
        // Avatars differ in height, so "at" names a bone to look at instead of a "target".
        if let Some(bone) = shot["at"].as_str().and_then(Bone::from_name)
            && let Some((place, _)) = vrm.humanoid.world(&vrm.nodes, bone)
        {
            scene.camera.view *=
                Mat4::from_translation(Vec3::from(three(&shot["target"], [0.0, 1.3, 0.0])) - place);
        }
        // "own" leaves the head out, as the avatar sees itself, and "eyes" also looks from there.
        scene.first_person = (shot["own"] == true || shot["eyes"] == true).then_some(0);
        if shot["eyes"] == true {
            scene.camera = Camera::from_eyes(&vrm).ok_or("the avatar has no head")?;
        }
        let studio = shot["surroundings"].as_f64().map(|brightness| {
            let mut studio = Surroundings::studio(&gpu.0, &gpu.1);
            studio.brightness = brightness as f32;
            studio
        });
        renderer.set_surroundings(studio);
        let mut lines = Vec::new();
        if shot["physics"].is_number() {
            PhysicsView::default().lines(&vrm.springs, &vrm.nodes, &mut lines);
        }
        // How visible the lines are inside the body.
        renderer.set_lines(&gpu.0, &gpu.1, &lines, number(&shot["physics"], 0.0));
        let pixels = common::picture(&gpu, &mut renderer, size, &scene, &[&avatar]);
        let path = shot["out"].as_str().map_or(out.clone(), |name| format!("{out}/{name}.png"));
        // Window systems expect premultiplied alpha and PNG files do not.
        let straight = pixels.chunks(4).flat_map(|p| {
            let alpha = p[3].max(1) as u32;
            [p[0], p[1], p[2]].map(|c| (c as u32 * 255 / alpha).min(255) as u8).into_iter().chain([p[3]])
        });
        image::save_buffer(&path, &straight.collect::<Vec<_>>(), size.0, size.1, image::ColorType::Rgba8)?;
        let (own, shared) = (avatar.gpu_bytes() as f32 / 1e6, renderer.gpu_bytes() as f32 / 1e6);
        println!("{path}: avatar {own:.1} MB, picture and shadows {shared:.1} MB");
    }
    Ok(())
}
