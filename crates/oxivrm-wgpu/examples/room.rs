//! Takes a picture of an avatar in a 3D room:
//!
//! `room avatar.vrm room.glb out.png [options]`
//!
//! - `--mood day`: studio, day, sunset, night, candle or neon
//! - `--quality medium`: low, medium or high
//! - `--at x,y,z,turn`: where the avatar stands, and its turn in degrees
//! - `--eye x,y,z` and `--target x,y,z`: the camera, which otherwise looks at the avatar
//! - `--fov 30`: its field of view from top to bottom, in degrees
//! - `--hold cup.glb` and `--wear hat.glb`: something for the right hand and the head
//! - `--time 1.5`: plays all animations in the files, up to this second
//! - `--lamps 1`: use the lights in the room's file, at this brightness
//! - `--point x,y,z,3` and `--spot x,y,z,x,y,z,3`: more lamps with their brightness, and where a
//!   spotlight shines to. Can be given several times
//! - `--lamp-shadows 1`: lets lamps cast shadows
//! - `--pose rightLowerArm:x,y,z`: turns a bone, in degrees. Can be given several times
//! - `--plain 1`: no shadows, rim light or glow, as other viewers draw it
//! - `--size 1280x720`
//!
//! Write `-` instead of the avatar to see only the room.

mod common;

use std::error::Error;

use oxivrm::{
    Bone, Gltf, Mount, Prop, Vrm,
    glam::{EulerRot, Quat, Vec3},
};
use oxivrm_wgpu::{Avatar, Camera, Light, Model, Quality, Renderer, Scene, Style};

fn numbers(text: &str) -> Result<Vec<f32>, std::num::ParseFloatError> {
    text.split([',', 'x']).map(str::parse).collect()
}

fn three(text: &str) -> Result<Vec3, Box<dyn Error>> {
    let list = numbers(text)?;
    Ok(Vec3::from_array(list.try_into().map_err(|_| format!("{text:?} should be three numbers"))?))
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [avatar_file, room_file, out, options @ ..] = &args[..] else {
        return Err("usage: room avatar.vrm room.glb out.png [options]".into());
    };
    let values = |name: &str| -> Vec<&str> {
        options.chunks(2).filter(|o| o[0] == name).filter_map(|o| Some(o.get(1)?.as_str())).collect()
    };
    let value = |name: &str| values(name).last().copied();
    let gpu = common::gpu().ok_or("no GPU found")?;
    let quality = match value("--quality") {
        Some("low") => Quality::Low,
        Some("high") => Quality::High,
        _ => Quality::Medium,
    };
    let mut renderer = Renderer::new(&gpu.0, &gpu.1, common::FORMAT, quality);

    let time = value("--time").unwrap_or("0").parse::<f32>()?;
    let mut models = Vec::new();
    let mut add = |file: &str, place: &mut dyn FnMut(&mut Prop)| -> Result<Prop, Box<dyn Error>> {
        let gltf = Gltf::from_path(file)?;
        let mut prop = Prop::from_gltf(&gltf)?;
        place(&mut prop);
        let mut model = Model::new(&gpu.0, &gpu.1, &renderer, &gltf, &prop)?;
        prop.animations.iter_mut().for_each(|a| a.seek(time));
        if prop.animate(0.0) {
            model.update(&gpu.1, &prop);
        }
        prop.warnings.iter().chain(&model.warnings).for_each(|w| eprintln!("{file}: {w}"));
        println!("{file}: {:.1} MB on the GPU", model.gpu_bytes() as f32 / 1e6);
        models.push(model);
        Ok(prop)
    };
    let room = add(room_file, &mut |_| {})?;

    let mut avatar = None;
    let mut eyes = Vec3::Y;
    if avatar_file != "-" {
        let gltf = Gltf::from_path(avatar_file)?;
        let mut vrm = Vrm::from_gltf(&gltf)?;
        if let [x, y, z, turn] = numbers(value("--at").unwrap_or("0,0,0,0"))?[..] {
            vrm.nodes.placement.translation = Vec3::new(x, y, z);
            vrm.nodes.placement.rotation = Quat::from_rotation_y(turn.to_radians());
        }
        vrm.humanoid.set_rotation(Bone::LeftUpperArm, Quat::from_rotation_z(-1.25));
        vrm.humanoid.set_rotation(Bone::RightUpperArm, Quat::from_rotation_z(1.25));
        for pose in values("--pose") {
            let (bone, angles) = pose.split_once(':').ok_or("a pose looks like head:0,20,0")?;
            let [x, y, z] = three(angles)?.to_array().map(f32::to_radians);
            let bone = Bone::from_name(bone).ok_or("unknown bone")?;
            vrm.humanoid.set_rotation(bone, Quat::from_euler(EulerRot::XYZ, x, y, z));
        }
        vrm.settle_springs();
        vrm.update(0.0);
        if let Some(file) = value("--hold") {
            let grip = Mount::grip(&vrm, Bone::RightHand).ok_or("the avatar has no hand")?;
            add(file, &mut |cup| cup.follow(&vrm, &grip))?;
        }
        if let Some(file) = value("--wear") {
            let mount = Mount::on_head(&gltf, &vrm).ok_or("the avatar has no head")?;
            add(file, &mut |hat| hat.follow(&vrm, &mount))?;
        }
        eyes = vrm.humanoid.world(&vrm.nodes, Bone::Head).map_or(eyes, |(place, _)| place);
        avatar = Some(Avatar::new(&gpu.0, &gpu.1, &renderer, &gltf, &vrm)?);
    }

    let (mut lighting, background) = common::mood(value("--mood").unwrap_or("day"));
    if let Some(brightness) = value("--lamps") {
        lighting.lights.extend(Light::from_prop(&room, brightness.parse()?));
    }
    for lamp in values("--point") {
        let [x, y, z, brightness] = numbers(lamp)?[..] else {
            return Err("a point looks like 0,2,1,3".into());
        };
        lighting.lights.push(Light::Point { position: Vec3::new(x, y, z), color: [brightness; 3] });
    }
    for lamp in values("--spot") {
        let [x, y, z, to_x, to_y, to_z, brightness] = numbers(lamp)?[..] else {
            return Err("a spot looks like 0,2,1,0,1,0,3".into());
        };
        let position = Vec3::new(x, y, z);
        let direction = Vec3::new(to_x, to_y, to_z) - position;
        let color = [brightness; 3];
        lighting.lights.push(Light::Spot { position, direction, color, inner: 0.35, outer: 0.5 });
    }
    let target = value("--target").map_or(Ok(eyes), three)?;
    let eye = value("--eye").map_or(Ok(target + Vec3::new(0.8, 0.2, 2.5)), three)?;
    let mut camera = Camera::look_at(eye, target);
    camera.fov = value("--fov").unwrap_or("30").parse::<f32>()?.to_radians();
    let mut scene = Scene { camera, lighting, background, ..Scene::default() };
    scene.style.lamp_shadows = value("--lamp-shadows").is_some();
    if value("--plain").is_some() {
        (scene.style, scene.glow.strength) = (Style::PLAIN, 0.0);
    }
    let size = match numbers(value("--size").unwrap_or("1280x720"))?[..] {
        [width, height] => (width as u32, height as u32),
        _ => return Err("a size looks like 1280x720".into()),
    };
    let avatars: Vec<&Avatar> = avatar.iter().collect();
    let props: Vec<&Model> = models.iter().collect();
    let pixels = common::picture_with_props(&gpu, &mut renderer, size, &scene, &avatars, &props);
    image::save_buffer(out, &pixels, size.0, size.1, image::ColorType::Rgba8)?;
    Ok(())
}
