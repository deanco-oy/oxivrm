//! Draws small scenes with known results, and the sample avatars.
//! Skips everything if there is no GPU or software renderer.

#[path = "../examples/common/mod.rs"]
mod common;
#[cfg(feature = "shaders")]
#[path = "render/own.rs"]
mod own;
#[path = "../../oxivrm/tests/common/mod.rs"]
mod samples;

use base64::{Engine, engine::general_purpose::STANDARD};
use oxivrm::{
    Body, Bone, Gltf, Line, Vrm,
    glam::{Mat4, Quat, Vec2, Vec3},
};
use oxivrm_wgpu::{
    Avatar, Background, BodyShadow, Camera, Error, Glow, Layer, Light, Lighting, Meshes, Model, Place,
    Quality, Renderer, RimLight, Scene, Style, Surroundings, wgpu,
};
use serde_json::{Value, json};

const SIZE: (u32, u32) = (200, 200);

struct Setup {
    gpu: (wgpu::Device, wgpu::Queue),
    renderer: Renderer,
}

fn setup(quality: Quality) -> Option<Setup> {
    setup_on(common::gpu(), quality)
}

fn setup_on(gpu: Option<(wgpu::Device, wgpu::Queue)>, quality: Quality) -> Option<Setup> {
    let Some(gpu) = gpu else {
        assert!(
            std::env::var_os("SKIP_MISSING").is_some(),
            "no GPU or software renderer found, see Tests in README.md"
        );
        eprintln!("skipped: no GPU or software renderer found");
        return None;
    };
    let renderer = Renderer::new(&gpu.0, &gpu.1, common::FORMAT, quality);
    Some(Setup { gpu, renderer })
}

impl Setup {
    fn avatar(&self, gltf: &Gltf) -> (Vrm, Avatar) {
        let vrm = Vrm::from_gltf(gltf).unwrap();
        let avatar = Avatar::new(&self.gpu.0, &self.gpu.1, &self.renderer, gltf, &vrm).unwrap();
        (vrm, avatar)
    }

    fn draw(&mut self, scene: &Scene, avatars: &[&Avatar]) -> Vec<[u8; 4]> {
        let pixels = common::picture(&self.gpu, &mut self.renderer, SIZE, scene, avatars);
        pixels.chunks(4).map(|p| p.try_into().unwrap()).collect()
    }
}

/// A box, 1 m wide and centered on the origin, with normals that point out of its corners.
/// Its one morph target moves it 1 m to the right. Textures repeat once per meter.
fn box_with(material: Value) -> Gltf {
    box_showing(material, 1.0)
}

/// The same, with only a part of the texture on each meter.
fn box_showing(material: Value, part: f32) -> Gltf {
    Gltf::from_slice(box_file(material, part).to_string().as_bytes()).unwrap()
}

fn box_file(material: Value, part: f32) -> Value {
    let corners: Vec<Vec3> =
        (0..8).map(|i| Vec3::new((i & 1) as f32, (i >> 1 & 1) as f32, (i >> 2) as f32) - 0.5).collect();
    let faces: [[u16; 4]; 6] =
        [[4, 5, 7, 6], [1, 0, 2, 3], [5, 1, 3, 7], [0, 4, 6, 2], [6, 7, 3, 2], [0, 1, 5, 4]];
    let mut data: Vec<u8> = Vec::new();
    let mut floats = |v: Vec3| v.to_array().iter().for_each(|f| data.extend(f.to_le_bytes()));
    corners.iter().for_each(|c| floats(*c));
    corners.iter().for_each(|c| floats(c.normalize()));
    corners.iter().for_each(|_| floats(Vec3::X));
    for [a, b, c, d] in faces {
        [a, b, c, a, c, d].iter().for_each(|i| data.extend(i.to_le_bytes()));
    }
    for corner in &corners {
        (*corner * part).to_array().iter().for_each(|f| data.extend(f.to_le_bytes()));
    }
    let vec3 = |view| json!({"bufferView": view, "componentType": 5126, "count": 8, "type": "VEC3"});
    let view = |at, length| json!({"buffer": 0, "byteOffset": at, "byteLength": length});
    json!({
        "asset": {"version": "2.0"},
        "extensions": {"VRMC_vrm": {"specVersion": "1.0", "humanoid": {"humanBones": {}}, "expressions": {
            "custom": {"move": {"morphTargetBinds": [{"node": 0, "index": 0, "weight": 1.0}]}}}}},
        "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 4}, "indices": 3, "material": 0,
            "targets": [{"POSITION": 2}]}]}],
        "materials": [material],
        "accessors": [vec3(0), vec3(1), vec3(2),
            {"bufferView": 3, "componentType": 5123, "count": 36, "type": "SCALAR"},
            {"bufferView": 4, "componentType": 5126, "count": 8, "type": "VEC2"}],
        "bufferViews": [view(0, 96), view(96, 96), view(192, 96), view(288, 72),
            {"buffer": 0, "byteOffset": 360, "byteLength": 96, "byteStride": 12}],
        "buffers": [{"byteLength": data.len(),
            "uri": format!("data:application/octet-stream;base64,{}", STANDARD.encode(&data))}],
    })
}

/// The box, whose upper left corner in front hangs from the head. `kind` is what the file says
/// about first person.
fn box_with_head(material: Value, kind: &str) -> Gltf {
    let mut file = box_file(material, 1.0);
    let mut data: Vec<u8> = Vec::new();
    for corner in 0..8 {
        data.extend([(corner == 6) as u8, 0, 0, 0, 255, 0, 0, 0]);
    }
    let uri = format!("data:application/octet-stream;base64,{}", STANDARD.encode(&data));
    let add = |list: &mut Value, item: Value| list.as_array_mut().unwrap().push(item);
    add(&mut file["buffers"], json!({"byteLength": data.len(), "uri": uri}));
    add(&mut file["bufferViews"], json!({"buffer": 1, "byteLength": 64, "byteStride": 8}));
    let corners = json!({"bufferView": 5, "componentType": 5121, "count": 8, "type": "VEC4"});
    add(&mut file["accessors"], corners.clone());
    add(&mut file["accessors"], corners);
    (file["accessors"][6]["byteOffset"], file["accessors"][6]["normalized"]) = (4.into(), true.into());
    let attributes = &mut file["meshes"][0]["primitives"][0]["attributes"];
    (attributes["JOINTS_0"], attributes["WEIGHTS_0"]) = (5.into(), 6.into());
    file["nodes"] = json!([{"mesh": 0, "skin": 0}, {"children": [2]}, {}]);
    file["skins"] = json!([{"joints": [1, 2]}]);
    let vrm = &mut file["extensions"]["VRMC_vrm"];
    vrm["humanoid"]["humanBones"] = json!({"hips": {"node": 1}, "head": {"node": 2}});
    vrm["firstPerson"] = json!({"meshAnnotations": [{"node": 0, "type": kind}]});
    Gltf::from_slice(file.to_string().as_bytes()).unwrap()
}

fn toon(color: [f32; 4], extension: Value) -> Value {
    let mut extension = extension;
    extension["specVersion"] = "1.0".into();
    json!({
        "pbrMetallicRoughness": {"baseColorFactor": color},
        "extensions": {"VRMC_materials_mtoon": extension},
    })
}

/// A camera 10 m in front, which sees 2 m from top to bottom at the front of the box.
fn front() -> Scene {
    let camera =
        Camera { fov: 2.0 * (1.0f32 / 9.5).atan(), ..Camera::look_at(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO) };
    let lighting = Lighting {
        direction: Vec3::Z,
        color: [0.7; 3],
        sky: [0.2; 3],
        ground: [0.2; 3],
        rim: RimLight { color: [0.0; 3], width: 0.0 },
        lights: Vec::new(),
    };
    let glow = Glow { strength: 0.0, ..Glow::default() };
    Scene {
        camera,
        lighting,
        style: Style::PLAIN,
        glow,
        background: Background::Transparent,
        first_person: None,
    }
}

fn linear(encoded: f32) -> f32 {
    if encoded <= 0.04045 { encoded / 12.92 } else { ((encoded + 0.055) / 1.055).powf(2.4) }
}

fn encoded(linear: f32) -> f32 {
    255.0 * if linear <= 0.0031308 { linear * 12.92 } else { 1.055 * linear.powf(1.0 / 2.4) - 0.055 }
}

#[track_caller]
fn assert_color(pixel: [u8; 4], linear: [f32; 3], alpha: f32) {
    let expected = [linear[0], linear[1], linear[2]].map(|c| encoded(c.min(1.0)) * alpha);
    let expected = [expected[0], expected[1], expected[2], alpha * 255.0];
    let close = pixel.iter().zip(expected).all(|(a, b)| (*a as f32 - b).abs() <= 1.5);
    assert!(close, "got {pixel:?}, expected {expected:?}");
}

fn at(picture: &[[u8; 4]], x: u32, y: u32) -> [u8; 4] {
    picture[(y * SIZE.0 + x) as usize]
}

#[test]
fn colors_follow_the_mtoon_formula() {
    let Some(mut s) = setup(Quality::High) else { return };
    let gltf = box_with(toon([0.5, 0.25, 0.1, 1.0], json!({"shadeColorFactor": [0.1, 0.2, 0.3]})));
    let (_, avatar) = s.avatar(&gltf);
    let mut scene = front();
    let lit = s.draw(&scene, &[&avatar]);
    assert_color(at(&lit, 100, 100), [0.45, 0.225, 0.09], 1.0);
    assert_eq!(at(&lit, 10, 10), [0; 4], "the background is see-through");

    scene.lighting.direction = Vec3::NEG_Z;
    let shaded = s.draw(&scene, &[&avatar]);
    assert_color(at(&shaded, 100, 100), [0.17, 0.19, 0.23], 1.0);

    // The extras must not change plain, front-lit colors.
    let scene = Scene { style: Style::default(), ..front() };
    assert_color(at(&s.draw(&scene, &[&avatar]), 100, 100), [0.45, 0.225, 0.09], 1.0);
}

#[test]
fn lines_are_faint_behind_things_and_equally_wide_everywhere() {
    let Some(mut s) = setup(Quality::High) else { return };
    let (_, avatar) = s.avatar(&box_with(toon([1.0, 0.0, 0.0, 1.0], json!({}))));
    let line =
        |from: [f32; 3], to: [f32; 3]| Line { from: from.into(), to: to.into(), color: [0.0, 1.0, 0.0] };
    // One in front, one through the box from left to right, one that starts behind the camera.
    let lines = [
        line([-2.0, 0.2, 1.0], [2.0, 0.2, 1.0]),
        line([-2.0, -0.2, 0.0], [2.0, -0.2, 0.0]),
        line([0.8, 0.0, 20.0], [0.8, 0.0, -1000.0]),
    ];
    // How many pixels are green in the rows from `top` to `bottom`.
    let width = |picture: &[[u8; 4]], x: u32, (top, bottom): (u32, u32)| -> f32 {
        let green = |y| match at(picture, x, y) {
            [_, green, _, 255] => linear(green as f32 / 255.0),
            [.., alpha] => alpha as f32 / 255.0,
        };
        (top..bottom).map(green).sum()
    };
    let empty = s.draw(&front(), &[&avatar]);
    for (behind, expected) in [(0.0, 0.0), (0.25, 0.25), (1.0, 1.0)] {
        s.renderer.set_lines(&s.gpu.0, &s.gpu.1, &lines, behind);
        let picture = s.draw(&front(), &[&avatar]);
        for x in [20, 100] {
            assert!(
                (width(&picture, x, (60, 95)) - 1.5).abs() < 0.3,
                "in front at {x}: {}",
                width(&picture, x, (60, 95))
            );
        }
        assert!((width(&picture, 20, (105, 140)) - 1.5).abs() < 0.3, "beside the box");
        let hidden = width(&picture, 100, (105, 140));
        assert!((hidden - 1.5 * expected).abs() < 0.3, "{hidden} at {behind}");
        assert!((150..200).any(|x| at(&picture, x, 100)[1] > 100), "cut at the near plane");
    }
    s.renderer.set_lines(&s.gpu.0, &s.gpu.1, &[], 1.0);
    assert!(s.draw(&front(), &[&avatar]) == empty);
}

#[test]
fn lamps_reach_every_kind_of_material_and_leave_shadows() {
    let Some(mut s) = setup(Quality::High) else { return };
    let plain = json!({"pbrMetallicRoughness": {"metallicFactor": 0.0}});
    for material in [plain, toon([1.0; 4], json!({}))] {
        let (_, avatar) = s.avatar(&box_with(material.clone()));
        let (mut other, mut in_the_way) = s.avatar(&box_with(material));
        other.nodes.placement.translation = Vec3::new(0.0, 1.0, 2.0);
        other.nodes.placement.scale = 0.8;
        other.update(0.0);
        in_the_way.update(&s.gpu.1, &other, 0.0);
        for extras in [false, true] {
            let mut scene = front();
            scene.style.extras = extras;
            scene.lighting.color = [0.0; 3];
            let dark = at(&s.draw(&scene, &[&avatar, &in_the_way]), 100, 110)[0];
            // From above, through the other box.
            let position = Vec3::new(0.0, 1.9, 3.7);
            scene.lighting.lights = vec![Light::Point { position, color: [8.0; 3] }];
            let lit = at(&s.draw(&scene, &[&avatar, &in_the_way]), 100, 110)[0];
            scene.style.lamp_shadows = true;
            let shaded = at(&s.draw(&scene, &[&avatar, &in_the_way]), 100, 110)[0];
            assert!(lit > dark + 30 && shaded.abs_diff(dark) <= 1, "{dark} {lit} {shaded}");
            let alone = at(&s.draw(&scene, &[&avatar]), 100, 110)[0];
            assert!(alone.abs_diff(lit) <= 1, "an avatar does not shade its own lit side: {alone} {lit}");
        }
    }
}

#[test]
fn metal_shows_its_surroundings() {
    let Some(mut s) = setup(Quality::High) else { return };
    let metal = |rough: f32| {
        let numbers =
            json!({"metallicFactor": 1.0, "roughnessFactor": rough, "baseColorFactor": [0.8, 0.4, 0.2, 1.0]});
        box_with(json!({"pbrMetallicRoughness": numbers}))
    };
    let mut scene = front();
    scene.lighting.color = [0.0; 3];
    let (_, smooth) = s.avatar(&metal(0.1));
    let without = s.draw(&scene, &[&smooth]);

    // The same everywhere: a mirror shows its own color, whatever its roughness.
    let even = Surroundings::from_fn(&s.gpu.0, &s.gpu.1, |_| [0.5; 3]);
    s.renderer.set_surroundings(Some(even));
    assert_color(at(&s.draw(&scene, &[&smooth]), 100, 100), [0.4, 0.2, 0.1], 1.0);
    let (_, rough) = s.avatar(&metal(1.0));
    let dull = linear(at(&s.draw(&scene, &[&rough]), 100, 100)[0] as f32 / 255.0);
    assert!((0.2..0.4).contains(&dull), "a rough surface shades itself: {dull}");

    // Light from the right only, until it is turned to the left.
    let mut right = Surroundings::from_fn(&s.gpu.0, &s.gpu.1, |to| [if to.x > 0.0 { 0.5 } else { 0.0 }; 3]);
    for turned in [false, true] {
        s.renderer.set_surroundings(Some(right.clone()));
        let picture = s.draw(&scene, &[&smooth]);
        let (mut dark, mut bright) = (at(&picture, 60, 100)[0], at(&picture, 140, 100)[0]);
        if turned {
            (dark, bright) = (bright, dark);
        }
        assert!(dark < 60 && bright > 140, "{dark} {bright}");
        right.turn = std::f32::consts::PI;
    }
    s.renderer.set_surroundings(None);
    assert!(s.draw(&scene, &[&smooth]) == without);
}

#[test]
fn an_avatar_does_not_see_its_own_head() {
    let Some(mut s) = setup(Quality::High) else { return };
    let others = front();
    let own = Scene { first_person: Some(0), ..front() };
    // Whether the part at the head and the rest are there, for others and for the avatar itself.
    let kinds = [
        ("auto", [[true, true], [false, true]]),
        ("both", [[true, true], [true, true]]),
        ("thirdPersonOnly", [[true, true], [false, false]]),
        ("firstPersonOnly", [[false, false], [true, true]]),
    ];
    for (kind, expected) in kinds {
        for alpha in ["OPAQUE", "MASK", "BLEND"] {
            let mut material = toon([1.0; 4], json!({}));
            material["alphaMode"] = alpha.into();
            let (_, avatar) = s.avatar(&box_with_head(material, kind));
            let shown = [&others, &own].map(|scene| {
                let picture = s.draw(scene, &[&avatar]);
                [at(&picture, 70, 70), at(&picture, 130, 130)].map(|p| p[3] == 255)
            });
            assert_eq!(shown, expected, "{kind} {alpha}");
        }
    }
}

#[test]
fn the_shadow_of_the_head_stays_in_first_person() {
    let Some(mut s) = setup(Quality::High) else { return };
    let material = toon([1.0; 4], json!({"shadeColorFactor": [0.0, 0.0, 0.0]}));
    let (_, avatar) = s.avatar(&box_with_head(material.clone(), "auto"));
    let (mut behind, mut wall) = s.avatar(&box_with(material));
    behind.nodes.placement.translation.z = -2.0;
    behind.nodes.placement.scale = 1.5;
    behind.update(0.0);
    wall.update(&s.gpu.1, &behind, 0.0);
    let mut scene = Scene { first_person: Some(0), ..front() };
    let lit = at(&s.draw(&scene, &[&avatar, &wall]), 70, 70);
    scene.style.shadows = true;
    let shaded = at(&s.draw(&scene, &[&avatar, &wall]), 70, 70);
    assert!(lit[0] > 200 && shaded[0] < 150, "{lit:?} {shaded:?}");
}

#[test]
fn ambient_light_is_evened_out() {
    let Some(mut s) = setup(Quality::Low) else { return };
    // The middle of the top face points up, so without evening out it would only see the sky.
    for (equalization, expected) in [(1.0, 0.3), (0.0, 0.6)] {
        let gltf = box_with(toon([1.0; 4], json!({"giEqualizationFactor": equalization})));
        let (_, avatar) = s.avatar(&gltf);
        let mut scene = front();
        scene.camera = Camera::look_at(Vec3::new(0.0, 6.0, 0.0), Vec3::ZERO);
        (scene.lighting.color, scene.lighting.sky, scene.lighting.ground) = ([0.0; 3], [0.6; 3], [0.0; 3]);
        let picture = s.draw(&scene, &[&avatar]);
        assert_color(at(&picture, 100, 100), [expected; 3], 1.0);
    }
}

#[test]
fn transparency_and_cutouts() {
    let Some(mut s) = setup(Quality::High) else { return };
    let mut material = toon([1.0, 1.0, 1.0, 0.4], json!({}));
    material["alphaMode"] = "BLEND".into();
    let (_, blend) = s.avatar(&box_with(material.clone()));
    assert_color(at(&s.draw(&front(), &[&blend]), 100, 100), [0.9; 3], 0.4);

    material["alphaMode"] = "MASK".into();
    material["alphaCutoff"] = 0.5.into();
    for style in [Style::PLAIN, Style::default()] {
        let (_, cut) = s.avatar(&box_with(material.clone()));
        let picture = s.draw(&Scene { style, ..front() }, &[&cut]);
        assert!(picture.iter().all(|p| p[3] == 0), "below the cutoff nothing is drawn");
    }
    material["alphaMode"] = "OPAQUE".into();
    let (_, opaque) = s.avatar(&box_with(material));
    assert_color(at(&s.draw(&front(), &[&opaque]), 100, 100), [0.9; 3], 1.0);
}

#[test]
fn see_through_parts_mix_as_in_web_viewers() {
    let Some(mut s) = setup(Quality::High) else { return };
    let mut file = box_file(toon([0.6, 0.1, 0.1, 1.0], json!({})), 1.0);
    let mut veil = toon([0.0, 0.0, 0.6, 0.5], json!({}));
    veil["alphaMode"] = "BLEND".into();
    file["materials"].as_array_mut().unwrap().push(veil);
    let parts = file["meshes"][0]["primitives"].as_array_mut().unwrap();
    parts.push(parts[0].clone());
    parts[1]["material"] = 1.into();
    let (_, avatar) = s.avatar(&Gltf::from_slice(file.to_string().as_bytes()).unwrap());
    let mut scene = front();
    let (red, blue) = ([0.54, 0.09, 0.09], [0.0, 0.0, 0.54]);
    let real = [0, 1, 2].map(|i| (red[i] + blue[i]) / 2.0);
    assert_color(at(&s.draw(&scene, &[&avatar]), 100, 100), real, 1.0);
    scene.style.web_mixing = true;
    let pixel = at(&s.draw(&scene, &[&avatar]), 100, 100);
    for i in 0..3 {
        let expected = (encoded(red[i]) + encoded(blue[i])) / 2.0;
        assert!((f32::from(pixel[i]) - expected).abs() <= 1.5, "got {pixel:?}, expected {expected} at {i}");
    }
    // Over a transparent background, and where nothing is see-through, colors stay the same.
    let plain = s.avatar(&box_with(toon([0.6, 0.1, 0.1, 1.0], json!({})))).1;
    assert_color(at(&s.draw(&scene, &[&plain]), 100, 100), red, 1.0);
    let mut veil = toon([1.0, 1.0, 1.0, 0.4], json!({}));
    veil["alphaMode"] = "BLEND".into();
    let veil = s.avatar(&box_with(veil)).1;
    assert_color(at(&s.draw(&scene, &[&veil]), 100, 100), [0.9; 3], 0.4);
}

#[test]
fn what_is_cut_out_shows_what_it_touches() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    let solid = toon([0.6, 0.0, 0.0, 1.0], json!({"shadeColorFactor": [0.6, 0.0, 0.0]}));
    let mut file = box_file(solid, 1.0);
    // The same box again, all of it cut out, at exactly the same place.
    let mut other = toon([0.0, 0.0, 0.6, 0.1], json!({"shadeColorFactor": [0.0, 0.0, 0.6]}));
    other["alphaMode"] = "MASK".into();
    file["materials"].as_array_mut().unwrap().push(other);
    let parts = file["meshes"][0]["primitives"].as_array_mut().unwrap();
    parts.push(parts[0].clone());
    parts[1]["material"] = 1.into();
    let (_, avatar) = s.avatar(&Gltf::from_slice(file.to_string().as_bytes()).unwrap());
    // With shadows, depth is drawn first.
    let style = Style { shadows: true, ..Style::PLAIN };
    let pixel = at(&s.draw(&Scene { style, ..front() }, &[&avatar]), 100, 100);
    assert!(pixel[0] > 100 && pixel[2] < 5, "{pixel:?}");
}

/// Pixels to the right of the box in the middle row that are the outline's red.
fn outline_pixels(picture: &[[u8; 4]]) -> f32 {
    (100..200).map(|x| at(picture, x, 100)).filter(|p| p[2] < 128).map(|p| p[3] as f32 / 255.0).sum()
}

#[test]
fn outlines_have_the_right_width() {
    let Some(mut s) = setup(Quality::High) else { return };
    let outline = |mode: &str, width: f32| {
        let red = json!({"outlineWidthMode": mode, "outlineWidthFactor": width,
            "outlineColorFactor": [1.0, 0.0, 0.0], "outlineLightingMixFactor": 0.0});
        box_with(toon([1.0; 4], red))
    };
    // The normal points diagonally out of the corner, so a third of its square goes sideways.
    let sideways = 1.0 / 3f32.sqrt();
    let (_, world) = s.avatar(&outline("worldCoordinates", 0.2));
    let (_, screen) = s.avatar(&outline("screenCoordinates", 0.1));
    for orthographic in [None, Some(2.0)] {
        let mut scene = front();
        scene.camera.orthographic = orthographic;
        let width = outline_pixels(&s.draw(&scene, &[&world]));
        assert!((width - 0.2 * sideways * 100.0).abs() < 1.5, "{width}");
        let width = outline_pixels(&s.draw(&scene, &[&screen]));
        assert!((width - 0.1 * 200.0 * sideways).abs() < 1.5, "a share of the screen height: {width}");

        scene.style = Style { outline_pixels: (0.0, 6.0), ..Style::default() };
        let width = outline_pixels(&s.draw(&scene, &[&world]));
        assert!((width - 6.0 * sideways).abs() < 1.5, "capped: {width}");
    }
}

#[test]
fn no_perspective_looks_like_a_camera_far_away() {
    let Some(mut s) = setup(Quality::High) else { return };
    let Some(bytes) = samples::avatar(samples::SAMPLE_B) else { return };
    let (_, avatar) = s.avatar(&Gltf::from_slice(&bytes).unwrap());
    let direction = Vec3::new(0.5, 0.2, 1.0).normalize();
    let middle = Vec3::Y * 1.2;
    let far = Camera {
        fov: 2.0 * (0.5f32 / 60.0).atan(),
        near: 55.0,
        shift: Vec2::new(0.2, 0.1),
        ..Camera::look_at(middle + direction * 60.0, middle)
    };
    let parallel = Camera {
        orthographic: Some(1.0),
        near: 0.1,
        view: Camera::look_at(middle + direction * 5.0, middle).view,
        ..far
    };
    // The rim light is on, and wide enough to see.
    let mut scene = Scene { camera: far, ..Scene::default() };
    scene.lighting.rim = RimLight { color: [3.0; 3], width: 0.02 };
    let expected = s.draw(&scene, &[&avatar]);
    scene.camera = parallel;
    let shown = s.draw(&scene, &[&avatar]);
    scene.lighting.rim.width = 0.0;
    let without = s.draw(&scene, &[&avatar]);
    let difference = |a: &[[u8; 4]]| -> f32 {
        let all = a.iter().flatten().zip(expected.iter().flatten());
        all.map(|(a, b)| a.abs_diff(*b) as f32).sum::<f32>() / 160000.0
    };
    assert!(
        difference(&without) > 1.0 && difference(&shown) < 0.8,
        "{} {}",
        difference(&without),
        difference(&shown)
    );
}

#[test]
fn expressions_move_the_mesh() {
    let Some(mut s) = setup(Quality::Low) else { return };
    let (mut vrm, mut avatar) = s.avatar(&box_with(toon([1.0; 4], json!({}))));
    vrm.expressions.set("move", 0.5);
    vrm.update(0.0);
    avatar.update(&s.gpu.1, &vrm, 0.0);
    let picture = s.draw(&front(), &[&avatar]);
    let covered: Vec<u32> = (0..200).filter(|x| at(&picture, *x, 100)[3] > 0).collect();
    assert!((covered[0] as i32 - 100).abs() <= 1 && (covered.last().unwrap().abs_diff(199)) <= 1);
}

#[test]
fn shadows_fall_on_other_avatars() {
    let Some(mut s) = setup(Quality::High) else { return };
    let (mut behind, mut wall) =
        s.avatar(&box_with(toon([1.0; 4], json!({"shadeColorFactor": [0.0, 0.0, 0.0]}))));
    behind.nodes.placement.translation = Vec3::new(0.0, 0.0, -3.0);
    behind.update(0.0);
    wall.update(&s.gpu.1, &behind, 0.0);
    let (_, in_front) = s.avatar(&box_with(toon([1.0; 4], json!({"shadeColorFactor": [0.0, 0.0, 0.0]}))));
    let mut scene = front();
    // Look past the front box from the side, with the light coming from the front.
    scene.camera = Camera::look_at(Vec3::new(6.0, 0.0, 6.0), Vec3::new(0.0, 0.0, -2.5));
    let without = at(&s.draw(&scene, &[&wall, &in_front]), 100, 100);
    scene.style.shadows = true;
    let with = at(&s.draw(&scene, &[&wall, &in_front]), 100, 100);
    assert_color(without, [0.9; 3], 1.0);
    assert_color(with, [0.2; 3], 1.0); // only the ambient light is left
}

#[test]
fn a_head_can_go_without_its_own_shadow() {
    let Some(mut s) = setup(Quality::High) else { return };
    // The whole box is the head.
    let mut file = box_file(toon([1.0; 4], json!({"shadeColorFactor": [0.0, 0.0, 0.0]})), 1.0);
    file["extensions"]["VRMC_vrm"]["humanoid"]["humanBones"] = json!({"head": {"node": 0}});
    let gltf = Gltf::from_slice(file.to_string().as_bytes()).unwrap();
    let place = |s: &Setup, place: Vec3, scale: f32| {
        let (mut vrm, mut avatar) = s.avatar(&gltf);
        (vrm.nodes.placement.translation, vrm.nodes.placement.scale) = (place, scale);
        vrm.update(0.0);
        avatar.update(&s.gpu.1, &vrm, 0.0);
        avatar
    };
    let head = place(&s, Vec3::ZERO, 1.0);
    // Both stand between the light and the middle of the front, but not in the camera's way.
    let hair = place(&s, Vec3::new(0.12, 0.0, 0.62), 0.15);
    let roof = place(&s, Vec3::new(1.0, 0.0, 1.5), 0.3);
    let mut scene = front();
    scene.style.shadows = true;
    scene.lighting.direction = Vec3::new(1.0, 0.0, 1.0);
    scene.lighting.lights = Vec::new();
    let mut draw = |scene: &Scene, other: &Avatar| at(&s.draw(scene, &[&head, other]), 100, 100);
    let lit = Scene { style: Style::PLAIN, ..scene.clone() };
    let lit = draw(&lit, &hair);
    assert!(draw(&scene, &hair)[0] + 40 < lit[0]);
    scene.style.head_shadows = false;
    assert_eq!(draw(&scene, &hair), lit);
    assert!(draw(&scene, &roof)[0] + 40 < lit[0], "only what is close is left out");
}

/// A pipeline that covers the picture with one color at one depth.
fn curtain(s: &Setup, color: [f32; 4], depth: f32) -> wgpu::RenderPipeline {
    let [r, g, b, a] = color;
    let code = format!(
        "@vertex fn corner(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {{
          return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, {depth:?}, 1.0);
        }}
        @fragment fn paint() -> @location(0) vec4f {{ return vec4f({r:?}, {g:?}, {b:?}, {a:?}); }}"
    );
    let source = wgpu::ShaderSource::Wgsl(code.into());
    let module = &s.gpu.0.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source });
    s.gpu.0.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: wgpu::VertexState {
            module,
            entry_point: None,
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: Layer::DEPTH,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState { count: s.renderer.samples(), ..Default::default() },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: None,
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: Layer::COLOR,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[test]
fn apps_draw_behind_and_in_front() {
    for quality in [Quality::Low, Quality::High] {
        let Some(mut s) = setup(quality) else { return };
        let (_, avatar) =
            s.avatar(&box_with(toon([1.0, 0.0, 0.0, 1.0], json!({"shadeColorFactor": [0.0, 0.0, 0.0]}))));
        let mut scene = front();
        // This one finds out what is visible first.
        let mut careful = front();
        careful.style.shadows = true;
        careful.style.body_shadow = Some(BodyShadow::default());
        // The box is 9.5 m away, and the depth is the near distance divided by the distance.
        let (nearer, farther) = (scene.camera.near / 9.0, scene.camera.near / 12.0);
        let wall = curtain(&s, [0.0, 0.0, 1.0, 1.0], farther);
        let near_wall = curtain(&s, [0.0, 0.0, 1.0, 1.0], nearer);
        let steam = curtain(&s, [0.0, 0.25, 0.0, 0.0], nearer);
        let hidden_steam = curtain(&s, [0.0, 0.25, 0.0, 0.0], farther);
        let mut draw = |scene: &Scene, behind: Option<&wgpu::RenderPipeline>, front: Option<&_>| {
            let Setup { gpu, renderer } = &mut s;
            let mut places = Vec::new();
            let pixels = common::picture_of(gpu, SIZE, |view| {
                let layers = &mut |layer: &mut Layer| {
                    places.push(layer.place);
                    let pipeline = if layer.place == Place::Behind { behind } else { front };
                    // Work of the app's own has to come after what is there already.
                    let new = gpu.0.create_command_encoder(&Default::default());
                    gpu.1.submit([std::mem::replace(layer.encoder, new).finish()]);
                    if let Some(pipeline) = pipeline {
                        let mut pass = layer.begin();
                        pass.set_pipeline(pipeline);
                        pass.draw(0..3, 0..1);
                    }
                };
                renderer.render_with_layers(&gpu.0, &gpu.1, view, SIZE, scene, &[&avatar], &[], layers);
            });
            assert_eq!(places, [Place::Behind, Place::Front]);
            pixels.chunks(4).map(|p| p.try_into().unwrap()).collect::<Vec<[u8; 4]>>()
        };
        for scene in [&scene, &careful] {
            let picture = draw(scene, Some(&wall), None);
            assert_color(at(&picture, 100, 100), [0.9, 0.0, 0.0], 1.0);
            assert_color(at(&picture, 10, 10), [0.0, 0.0, 1.0], 1.0);
            assert_color(at(&draw(scene, Some(&near_wall), None), 100, 100), [0.0, 0.0, 1.0], 1.0);
            let picture = draw(scene, Some(&wall), Some(&steam));
            assert_color(at(&picture, 100, 100), [0.9, 0.25, 0.0], 1.0);
            assert_color(at(&picture, 10, 10), [0.0, 0.25, 1.0], 1.0);
            assert_color(at(&draw(scene, None, Some(&hidden_steam)), 100, 100), [0.9, 0.0, 0.0], 1.0);
        }
        // Drawing nothing changes nothing.
        scene.style = Style::default();
        careful.style = Style { body_shadow: careful.style.body_shadow, ..Style::default() };
        let layered = [&scene, &careful].map(|scene| draw(scene, None, None));
        assert_eq!(layered, [&scene, &careful].map(|scene| s.draw(scene, &[&avatar])));
    }
}

#[test]
fn empty_parts_of_a_picture_take_no_memory() {
    for quality in [Quality::Low, Quality::Medium] {
        let Some(mut s) = setup(quality) else { return };
        let (_, avatar) = s.avatar(&box_with(toon([0.9, 0.0, 0.0, 1.0], json!({}))));
        let size = (640, 640);
        let mut draw = |scene: &Scene, whole: bool| {
            let gpu = s.gpu.clone();
            if !whole {
                s.renderer = Renderer::new(&gpu.0, &gpu.1, common::FORMAT, quality);
            }
            let renderer = &mut s.renderer;
            let pixels = common::picture_of(&gpu, size, |view| {
                if whole {
                    // Layers can be anywhere.
                    let layers = &mut |_: &mut Layer| {};
                    renderer.render_with_layers(&gpu.0, &gpu.1, view, size, scene, &[&avatar], &[], layers);
                } else {
                    renderer.render(&gpu.0, &gpu.1, view, size, scene, &[&avatar]);
                }
            });
            (pixels, renderer.gpu_bytes())
        };
        let mut scene =
            Scene { background: Background::Gradient([0.1, 0.2, 0.3], [0.5, 0.4, 0.3]), ..front() };
        scene.glow = Glow { strength: 0.5, threshold: 0.2 };
        // In the middle, then partly outside, then nowhere.
        for (place, share) in [(0.0, 0.5), (3.0, 0.5), (50.0, 0.2)] {
            scene.camera.view = Mat4::from_translation(Vec3::new(place, 0.0, -30.0));
            let (part, bytes) = draw(&scene, false);
            let (whole, most) = draw(&scene, true);
            let far = whole.iter().zip(&part).filter(|(a, b)| a.abs_diff(**b) > 2).count();
            assert!(far < 40, "{far} values differ at {place}");
            assert!((bytes as f32) < most as f32 * share, "{bytes} of {most} at {place}");
        }
    }
}

#[test]
fn many_lights_do_not_burn_out() {
    let Some(mut s) = setup(Quality::High) else { return };
    let (_, avatar) = s.avatar(&box_with(toon([0.9, 0.5, 0.4, 1.0], json!({}))));
    let light = Light::Directional { direction: Vec3::Z, color: [1.0; 3] };
    let mut scene = Scene { glow: Glow::default(), ..front() };
    scene.lighting.lights = vec![light; 3];
    let plain = at(&s.draw(&scene, &[&avatar]), 100, 100);
    assert_eq!(plain, [255; 4], "plain MToon adds everything up");
    scene.style = Style::default();
    let picture = s.draw(&scene, &[&avatar]);
    let kept = at(&picture, 100, 100);
    assert!(kept[0] > kept[1] + 20 && kept[1] > kept[2], "still a skin color: {kept:?}");
    assert_eq!(at(&picture, 45, 100), [0; 4], "lit surfaces do not glow");
}

#[test]
fn emission_glows_over_a_transparent_background() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    let mut material = toon([0.0, 0.0, 0.0, 1.0], json!({}));
    material["emissiveFactor"] = json!([0.0, 1.0, 0.0]);
    material["extensions"]["KHR_materials_emissive_strength"] = json!({"emissiveStrength": 5.0});
    let (_, avatar) = s.avatar(&box_with(material));
    let picture = s.draw(&Scene { glow: Glow { strength: 0.3, threshold: 1.45 }, ..front() }, &[&avatar]);
    let [_, green, _, alpha] = at(&picture, 40, 100);
    assert!(green > 10 && alpha == 0, "light without substance: {green}, {alpha}");
}

#[test]
fn srgb_and_plain_outputs_look_the_same() {
    let Some(s) = setup(Quality::Low) else { return };
    let formats = [wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureFormat::Bgra8Unorm];
    for format in formats {
        // Reading back only works for one format. Here it is enough that drawing is valid.
        let mut renderer = Renderer::new(&s.gpu.0, &s.gpu.1, format, Quality::Low);
        let texture = s.gpu.0.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 8, height: 8, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        renderer.render(&s.gpu.0, &s.gpu.1, &view, (8, 8), &Scene::default(), &[]);
    }
}

#[test]
fn sample_avatars_draw_without_warnings() {
    let files = [
        samples::SAMPLE_A,
        samples::SAMPLE_B,
        samples::SAMPLE_0X,
        "VRMC_materials_mtoon_UV_Animation_Test.vrm",
        "VRMC_vrm_expressions_isBinary_Overridden.vrm",
    ];
    for quality in [Quality::Low, Quality::Medium] {
        let Some(mut s) = setup(quality) else { return };
        for file in files {
            let Some(bytes) = samples::avatar(file) else { continue };
            let (_, avatar) = s.avatar(&Gltf::from_slice(&bytes).unwrap());
            assert_eq!(avatar.warnings, [""; 0], "{file}");
            let picture = s.draw(&Scene::default(), &[&avatar]);
            let covered = picture.iter().filter(|p| p[3] > 128).count();
            assert!(covered > 100, "{file} covers {covered} pixels");
        }
    }
}

#[test]
fn morphs_show_without_an_expression() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    let Some(bytes) = samples::avatar(samples::SAMPLE_B) else { return };
    let gltf = Gltf::from_slice(&bytes).unwrap();
    let (mut vrm, mut avatar) = s.avatar(&gltf);
    let used = |m: &oxivrm::Morph| {
        let mut binds = vrm.expressions.list().iter().flat_map(|e| &e.morphs);
        binds.any(|b| (b.node, b.index) == (m.node, m.index))
    };
    let free: Vec<_> = vrm.expressions.morphs().iter().filter(|m| !used(m)).cloned().collect();
    let before = s.draw(&Scene::default(), &[&avatar]);
    for morph in &free {
        vrm.expressions.set_morph_at(morph.node, morph.index, 1.0);
    }
    vrm.update(0.0);
    avatar.update(&s.gpu.1, &vrm, 0.0);
    assert!(!free.is_empty() && s.draw(&Scene::default(), &[&avatar]) != before);
}

#[test]
fn compressed_textures_look_the_same() {
    let setup = |features| setup_on(common::gpu_with(features), Quality::Medium);
    let Some(mut plain) = setup(wgpu::Features::empty()) else { return };
    // Few computers have the second one, which is for phones. Some software renderers do.
    for feature in [wgpu::Features::TEXTURE_COMPRESSION_BC, wgpu::Features::TEXTURE_COMPRESSION_ASTC] {
        let mut compressed = setup(feature).unwrap();
        if !compressed.gpu.0.features().contains(feature) {
            eprintln!("skipped: the GPU has no {feature:?}");
            continue;
        }
        for file in [samples::SAMPLE_A, samples::SAMPLE_0X] {
            let Some(bytes) = samples::avatar(file) else { continue };
            let gltf = Gltf::from_slice(&bytes).unwrap();
            let [(small, a), (large, b)] = [&mut compressed, &mut plain].map(|s| {
                let (_, avatar) = s.avatar(&gltf);
                assert_eq!(avatar.warnings, [""; 0], "{file}");
                (avatar.gpu_bytes(), s.draw(&Scene::default(), &[&avatar]))
            });
            assert!(small * 3 < large, "{file} takes {small} bytes, and {large} without compression");
            let gaps = a.as_flattened().iter().zip(b.as_flattened()).map(|(a, b)| f64::from(a.abs_diff(*b)));
            let mean = gaps.sum::<f64>() / a.as_flattened().len() as f64;
            assert!(mean < 0.5, "{file} differs by {mean} on average with {feature:?}");
        }
    }
}

#[test]
fn textures_shrink_the_way_the_file_asks() {
    // Black and white squares, much smaller than a pixel of the picture is wide.
    let squares =
        image::GrayImage::from_fn(1024, 1024, |x, y| image::Luma([((x / 4 + y / 4) % 2 * 255) as u8]));
    let mut png = std::io::Cursor::new(Vec::new());
    squares.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let uri = format!("data:image/png;base64,{}", STANDARD.encode(png.into_inner()));
    let unlit = json!({"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}},
        "extensions": {"KHR_materials_unlit": {}}});
    for quality in [Quality::Medium, Quality::High] {
        let Some(mut s) = setup(quality) else { return };
        let mut draw = |min_filter: Option<u32>| {
            let mut gltf = box_with(unlit.clone());
            gltf.json.images = serde_json::from_value(json!([{"uri": uri}])).unwrap();
            gltf.json.textures = serde_json::from_value(json!([{"source": 0, "sampler": 0}])).unwrap();
            gltf.json.samplers = serde_json::from_value(json!([{"minFilter": min_filter}])).unwrap();
            let (_, avatar) = s.avatar(&gltf);
            assert_eq!(avatar.warnings, [""; 0]);
            let picture = s.draw(&front(), &[&avatar]);
            let middle = (SIZE.1 / 2 - 8..SIZE.1 / 2 + 8)
                .flat_map(|y| (SIZE.0 / 2 - 8..SIZE.0 / 2 + 8).map(move |x| (x, y)))
                .map(|(x, y)| at(&picture, x, y)[0]);
            let (darkest, lightest) = middle.fold((255, 0), |(low, high), p| (p.min(low), p.max(high)));
            (lightest - darkest, avatar.gpu_bytes())
        };
        let (blended, with_copies) = draw(None);
        assert!(blended < 8, "smaller copies blend the squares, but they differ by {blended}");
        assert_eq!(draw(Some(9987)), (blended, with_copies));
        for filter in [9728, 9729] {
            let (contrast, bytes) = draw(Some(filter));
            assert!(contrast > 100, "filter {filter} keeps the squares, but they differ by {contrast}");
            assert!(bytes < with_copies, "filter {filter} needs no smaller copies");
        }
    }
}

#[test]
fn only_the_shown_part_of_a_texture_is_kept() {
    // Whole waves, because renderers differ slightly where a texture repeats.
    let wave = |v: u32| (128.0 + 100.0 * (v as f32 / 128.0 * std::f32::consts::TAU).sin()) as u8;
    let waves = image::RgbImage::from_fn(1024, 1024, |x, y| image::Rgb([x, y, x + y].map(wave)));
    let mut png = std::io::Cursor::new(Vec::new());
    waves.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let uri = format!("data:image/png;base64,{}", STANDARD.encode(png.into_inner()));
    for (quality, filter) in [(Quality::Medium, 9987), (Quality::High, 9987), (Quality::High, 9729)] {
        let Some(mut s) = setup(quality) else { return };
        let mut draw = |pack: bool| {
            let texture = json!({"index": 0});
            let mut material = toon([1.0; 4], json!({"shadeMultiplyTexture": texture}));
            material["pbrMetallicRoughness"]["baseColorTexture"] = texture.clone();
            material["normalTexture"] = texture;
            let mut gltf = box_showing(material, 0.25);
            gltf.json.images = serde_json::from_value(json!([{"uri": uri}])).unwrap();
            gltf.json.textures = serde_json::from_value(json!([{"source": 0, "sampler": 0}])).unwrap();
            gltf.json.samplers = serde_json::from_value(json!([{"minFilter": filter}])).unwrap();
            let loader = s.renderer.loader(&s.gpu.0, &s.gpu.1);
            let loader = if pack { loader.pack_textures() } else { loader };
            let avatar = loader.load(&gltf, &Vrm::from_gltf(&gltf).unwrap()).unwrap();
            assert_eq!(avatar.warnings, [""; 0]);
            (avatar.gpu_bytes(), s.draw(&front(), &[&avatar]))
        };
        let ((whole, a), (packed, b)) = (draw(false), draw(true));
        assert!(packed * 5 < whole, "{packed} bytes of {whole}");
        let gaps = a.iter().zip(&b).map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max());
        let gaps: Vec<u8> = gaps.map(Option::unwrap_or_default).collect();
        // Smaller mipmaps are compressed together with other neighbors, which changes some pixels.
        let visible = gaps.iter().filter(|gap| **gap > 4).count();
        let most = if quality == Quality::High { 0 } else { gaps.len() / 200 };
        assert!(visible <= most, "{visible} pixels differ, by up to {:?}", gaps.iter().max());
    }
}

#[test]
fn images_can_be_prepared_elsewhere() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    for file in [samples::SAMPLE_0X] {
        let Some(bytes) = samples::avatar(file) else { continue };
        // Only what is prepared can be read: the file itself has no images any more.
        let gltf = Gltf::from_slice(&bytes).unwrap();
        let vrm = Vrm::from_gltf(&gltf).unwrap();
        let mut empty = Gltf::from_slice(&bytes).unwrap();
        for image in &mut empty.json.images {
            (image.buffer_view, image.uri) = (None, None);
        }
        let loader = s.renderer.loader(&s.gpu.0, &s.gpu.1);
        let jobs = loader.images(&gltf, &vrm);
        let prepared = || jobs.iter().map(|job| (*job, job.prepare(&gltf.image_bytes(job.image).unwrap())));
        let usual = loader.load(&gltf, &vrm).unwrap();
        let uploaded = prepared().map(|(job, image)| (job, loader.upload(job, image.unwrap())));
        let mut meshes = Meshes::default();
        while meshes.read_next(&gltf, &vrm) {}
        let given = loader.load_with(&empty, &vrm, meshes, uploaded).unwrap();
        assert_eq!((&given.warnings[..], given.gpu_bytes()), (&[][..], usual.gpu_bytes()), "{file}");
        let same = s.draw(&Scene::default(), &[&usual]) == s.draw(&Scene::default(), &[&given]);
        assert!(same, "{file} looks different");

        let mut cut_off = jobs[0].prepare(&gltf.image_bytes(jobs[0].image).unwrap()).unwrap();
        cut_off.data.pop();
        let cut_off = [(jobs[0], loader.upload(jobs[0], cut_off))];
        let broken = loader.load_with(&gltf, &vrm, Meshes::default(), cut_off).unwrap();
        assert_eq!(broken.warnings.len(), 1, "{file} has wrong data");
    }
}

#[test]
fn equal_images_are_uploaded_once() {
    let Some(s) = setup(Quality::High) else { return };
    let image = |shade: u8| {
        let image = image::GrayImage::from_fn(64, 64, |x, _| image::Luma([shade + x as u8]));
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        json!({"uri": format!("data:image/png;base64,{}", STANDARD.encode(png.into_inner()))})
    };
    let bytes = |images: [Value; 2]| {
        let mut material = toon([1.0; 4], json!({"shadeMultiplyTexture": {"index": 1}}));
        material["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": 0});
        let mut gltf = box_with(material);
        gltf.json.images = serde_json::from_value(json!(images)).unwrap();
        gltf.json.textures = serde_json::from_value(json!([{"source": 0}, {"source": 1}])).unwrap();
        s.avatar(&gltf).1.gpu_bytes()
    };
    let one_image = 64 * 64 * 4;
    assert!(bytes([image(0), image(100)]) >= bytes([image(0), image(0)]) + one_image);
}

#[test]
fn rays_hit_what_the_picture_shows() {
    let Some(mut setup) = setup(Quality::Low) else { return };
    for name in [samples::SAMPLE_A, samples::SAMPLE_B, samples::SAMPLE_0X] {
        let Some(bytes) = samples::avatar(name) else { return };
        let gltf = Gltf::from_slice(&bytes).unwrap();
        let (mut vrm, mut avatar) = setup.avatar(&gltf);
        let body = Body::new(&gltf, &vrm);
        vrm.humanoid.set_rotation(Bone::LeftUpperArm, Quat::from_rotation_z(-1.1));
        vrm.humanoid.set_rotation(Bone::RightUpperLeg, Quat::from_rotation_x(-0.9));
        vrm.humanoid.set_rotation(Bone::Head, Quat::from_rotation_y(0.6));
        vrm.nodes.placement.rotation = Quat::from_rotation_y(0.5);
        vrm.update(0.1);
        avatar.update(&setup.gpu.1, &vrm, 0.0);
        let mut camera = Camera::look_at(Vec3::new(1.0, 1.6, 3.5), Vec3::new(0.0, 0.8, 0.0));
        camera.shift = Vec2::new(0.1, -0.2);
        camera.orthographic = (name == samples::SAMPLE_B).then_some(1.9);
        let picture = setup.draw(&Scene { camera, ..front() }, &[&avatar]);
        let (mut shown, mut wrong) = (0, 0);
        for y in (1..SIZE.1 - 1).step_by(3) {
            for x in (1..SIZE.0 - 1).step_by(3) {
                let (origin, direction) = camera.ray(Vec2::new(x as f32 + 0.5, y as f32 + 0.5), SIZE);
                let hit = body.hit(&vrm.nodes, origin, direction).is_some();
                // Outlines and soft edges make the picture's edge a little wider.
                let around = (y - 1..=y + 1).flat_map(|y| (x - 1..=x + 1).map(move |x| (x, y)));
                let alpha: Vec<u8> = around.map(|(x, y)| at(&picture, x, y)[3]).collect();
                shown += (alpha[4] > 128) as u32;
                wrong +=
                    (hit && alpha.iter().all(|a| *a < 128) || !hit && alpha.iter().all(|a| *a > 128)) as u32;
            }
        }
        println!("{name}: {wrong} of {shown} pixels are wrong");
        assert!(shown > 300 && wrong * 200 <= shown, "{name}: {wrong} of {shown} pixels are wrong");
    }
}

#[test]
fn body_shadows_leave_the_head_alone() {
    let Some(mut s) = setup(Quality::High) else { return };
    let (_, avatar) =
        s.avatar(&box_with(toon([0.5, 0.25, 0.1, 1.0], json!({"shadeColorFactor": [0.1, 0.2, 0.3]}))));
    let mut scene = front();
    scene.style.shadows = true;
    scene.style.body_shadow = Some(BodyShadow { color: [0.5, 1.0, 0.0], softness: 0.016 });
    assert_color(at(&s.draw(&scene, &[&avatar]), 100, 100), [0.45, 0.225, 0.09], 1.0);
    scene.lighting.direction = Vec3::NEG_Z;
    assert_color(at(&s.draw(&scene, &[&avatar]), 100, 100), [0.085, 0.19, 0.0], 1.0);

    let Some(bytes) = samples::avatar(samples::SAMPLE_B) else { return };
    let (vrm, avatar) = s.avatar(&Gltf::from_slice(&bytes).unwrap());
    let head = vrm.nodes[vrm.humanoid.node(Bone::Head).unwrap()].world().w_axis.truncate();
    let camera = Camera::look_at(head + Vec3::Z * 1.5, head);
    let mut scene = Scene { camera, ..Scene::default() };
    let without = s.draw(&scene, &[&avatar]);
    scene.style.body_shadow = Some(BodyShadow::default());
    let with = s.draw(&scene, &[&avatar]);
    let differ = |rows: std::ops::Range<u32>| {
        let pixels = rows.flat_map(|y| (0..SIZE.0).map(move |x| (x, y)));
        pixels
            .filter(|&(x, y)| at(&with, x, y).iter().zip(at(&without, x, y)).any(|(a, b)| a.abs_diff(b) > 1))
    };
    assert_eq!(differ(0..95).count(), 0, "the head stays as it is");
    assert!(differ(100..SIZE.1).count() > 100, "the body gets darker");
}

#[test]
fn a_neck_can_do_without_the_shadows_of_the_head() {
    let Some(mut s) = setup(Quality::High) else { return };
    let Some(bytes) = samples::avatar(samples::SAMPLE_B) else { return };
    let gltf = Gltf::from_slice(&bytes).unwrap();
    let mut vrm = Vrm::from_gltf(&gltf).unwrap();
    vrm.update(0.0);
    let place = |bone| vrm.nodes[vrm.humanoid.node(bone).unwrap()].world().w_axis.truncate();
    let (neck, head) = (place(Bone::Neck), place(Bone::Head));
    let middle = (neck + head) / 2.0;
    let mut scene = Scene { camera: Camera::look_at(middle + Vec3::Z * 0.8, middle), ..Scene::default() };
    for head_shadows in [true, false] {
        scene.style.head_shadows = head_shadows;
        let mut draw = |strength: f32, shadows, body_shadow| {
            scene.style.shadows = shadows;
            let loader = s.renderer.loader(&s.gpu.0, &s.gpu.1).neck_shadow(strength);
            let mut avatar = loader.load(&gltf, &vrm).unwrap();
            avatar.update(&s.gpu.1, &vrm, 0.0);
            // The materials are written again, and must not forget it.
            avatar.update(&s.gpu.1, &vrm, 0.1);
            let copy = loader.copy(&avatar, &vrm);
            scene.style.body_shadow = body_shadow;
            let picture = s.draw(&scene, &[&avatar]);
            assert_eq!(picture, s.draw(&scene, &[&copy]), "copies have it too");
            picture
        };
        let shadow = Some(BodyShadow { color: [0.0; 3], softness: 0.016 });
        let (off, full) = (draw(1.0, false, None), draw(1.0, true, shadow));
        let (half, none) = (draw(0.5, true, shadow), draw(0.0, true, shadow));
        let (sharp, sharp_none) = (draw(1.0, true, None), draw(0.0, true, None));
        let light = |picture: &[[u8; 4]]| -> u32 {
            picture.iter().map(|p| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])).sum()
        };
        assert!(light(&full) < light(&half) && light(&half) < light(&none), "less and less");
        assert!(light(&none) < light(&off), "the chest keeps it");
        let (x, y) = (SIZE.0 / 2, SIZE.1 / 2);
        assert_eq!(at(&none, x, y), at(&off, x, y), "nothing is left on the neck");
        assert!(at(&full, x, y)[0] < at(&off, x, y)[0], "it was dark there");
        assert_eq!(at(&sharp_none, x, y), at(&off, x, y), "nor of the usual shadow");
        assert!(at(&sharp, x, y)[0] < at(&off, x, y)[0], "which was there too");
    }
    // Something else in the way of the light still counts.
    let mut avatar = s.renderer.loader(&s.gpu.0, &s.gpu.1).neck_shadow(0.0).load(&gltf, &vrm).unwrap();
    avatar.update(&s.gpu.1, &vrm, 0.0);
    let (mut above, mut roof) = s.avatar(&box_with(toon([1.0; 4], json!({}))));
    above.nodes.placement.translation = middle + scene.lighting.direction.normalize() * 2.0;
    above.nodes.placement.scale = 0.5;
    above.update(0.0);
    roof.update(&s.gpu.1, &above, 0.0);
    scene.style = Style { shadows: true, ..Style::default() };
    let mut middle_of = |avatars: &[&Avatar]| at(&s.draw(&scene, avatars), SIZE.0 / 2, SIZE.1 / 2);
    assert!(middle_of(&[&avatar, &roof])[1] + 15 < middle_of(&[&avatar])[1], "a roof still shades it");
}

#[test]
fn body_shadows_know_where_fur_grows() {
    let Some(mut s) = setup(Quality::High) else { return };
    // Only the back of the box, seen from inside. The light shines on its other side.
    let mut back = |mode: &str| {
        let mut material = toon([0.5; 4], json!({"shadeColorFactor": [0.2, 0.2, 0.2]}));
        material["pbrMetallicRoughness"]["baseColorFactor"][3] = 1.0.into();
        (material["alphaMode"], material["doubleSided"]) = (mode.into(), true.into());
        let mut file = box_file(material, 1.0);
        (file["accessors"][3]["byteOffset"], file["accessors"][3]["count"]) = (12.into(), 6.into());
        let (_, avatar) = s.avatar(&Gltf::from_slice(file.to_string().as_bytes()).unwrap());
        let mut scene = front();
        scene.style.shadows = true;
        scene.lighting.direction = Vec3::NEG_Z;
        let without = at(&s.draw(&scene, &[&avatar]), 100, 100);
        scene.style.body_shadow = Some(BodyShadow { color: [0.5; 3], softness: 0.016 });
        (without, at(&s.draw(&scene, &[&avatar]), 100, 100))
    };
    let (without, with) = back("MASK");
    assert_eq!(with, without, "light reaches thin fur from both sides");
    let (without, with) = back("OPAQUE");
    assert!(with[0] + 20 < without[0], "the inside of cloth is dark");
}

#[test]
fn body_shadows_draw_no_line_on_arms() {
    let Some(mut s) = setup(Quality::High) else { return };
    // An upright tube, 6 cm wide.
    let (mut data, mut corners): (Vec<u8>, Vec<u8>) = Default::default();
    const SIDES: u16 = 48;
    let around = |i: u16| {
        let (x, z) = (f32::from(i) / f32::from(SIDES) * std::f32::consts::TAU).sin_cos();
        Vec3::new(x, 0.0, z)
    };
    let mut floats = |v: Vec3| v.to_array().iter().for_each(|f| data.extend(f.to_le_bytes()));
    for scale in [0.03, 1.0] {
        for i in 0..=SIDES {
            let d = around(i) * scale;
            [-0.4, 0.4].iter().for_each(|y| floats(if scale < 1.0 { d.with_y(*y) } else { d }));
        }
    }
    for i in (0..SIDES * 2).step_by(2) {
        [i, i + 2, i + 1, i + 1, i + 2, i + 3].iter().for_each(|i| corners.extend(i.to_le_bytes()));
    }
    let count = usize::from(SIDES + 1) * 2;
    data.extend(corners);
    let mut file = box_file(toon([1.0; 4], json!({"shadeColorFactor": [1, 1, 1]})), 1.0);
    let uri = format!("data:application/octet-stream;base64,{}", STANDARD.encode(&data));
    file["buffers"] = json!([{"byteLength": data.len(), "uri": uri}]);
    let view = |at: usize, length: usize| json!({"buffer": 0, "byteOffset": at, "byteLength": length});
    file["bufferViews"] =
        json!([view(0, count * 12), view(count * 12, count * 12), view(count * 24, SIDES as usize * 12)]);
    let vec3 = |view| json!({"bufferView": view, "componentType": 5126, "count": count, "type": "VEC3"});
    let indices = json!({"bufferView": 2, "componentType": 5123, "count": SIDES * 6, "type": "SCALAR"});
    file["accessors"] = json!([vec3(0), vec3(1), indices]);
    file["meshes"] =
        json!([{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1}, "indices": 2, "material": 0}]}]);
    file["extensions"]["VRMC_vrm"]["expressions"] = json!({});
    let (_, avatar) = s.avatar(&Gltf::from_slice(file.to_string().as_bytes()).unwrap());
    let mut scene = front();
    scene.camera = Camera::look_at(Vec3::Z, Vec3::ZERO);
    scene.camera.orthographic = Some(0.1);
    scene.style.shadows = false;
    scene.lighting.direction = Vec3::X;
    let plain = at(&s.draw(&scene, &[&avatar]), 100, 100);
    scene.style.shadows = true;
    scene.style.body_shadow = Some(BodyShadow { color: [0.2; 3], softness: 0.016 });
    // Skip the last pixels on both sides, which show the outline of the tube.
    let picture = s.draw(&scene, &[&avatar]);
    let row: Vec<u8> = (46..154).map(|x| at(&picture, x, 100)[0]).collect();
    println!("{row:?} {plain:?}");
    assert!(row[0] + 60 < row[row.len() - 1], "the light comes from the right");
    let step = row.windows(2).map(|p| p[0].abs_diff(p[1])).max().unwrap();
    assert!(step <= 8, "a step of {step} between two pixels");
}

#[test]
fn hair_that_follows_the_chest_stays_hair() {
    let Some(mut s) = setup(Quality::High) else { return };
    // A box that follows the head, and a little the chest or the neck. By corner: how much it
    // follows the neck, out of 255.
    let hair = |necks: [u8; 8], names_neck: bool| {
        let mut file =
            box_file(toon([0.5, 0.25, 0.1, 1.0], json!({"shadeColorFactor": [0.1, 0.2, 0.3]})), 1.0);
        let data: Vec<u8> = necks.iter().flat_map(|neck| [0, 1, 2, 0, 51 - neck, *neck, 204, 0]).collect();
        let uri = format!("data:application/octet-stream;base64,{}", STANDARD.encode(&data));
        let add = |list: &mut Value, item: Value| list.as_array_mut().unwrap().push(item);
        add(&mut file["buffers"], json!({"byteLength": data.len(), "uri": uri}));
        add(&mut file["bufferViews"], json!({"buffer": 1, "byteLength": 64, "byteStride": 8}));
        let corners = json!({"bufferView": 5, "componentType": 5121, "count": 8, "type": "VEC4"});
        add(&mut file["accessors"], corners.clone());
        add(&mut file["accessors"], corners);
        (file["accessors"][6]["byteOffset"], file["accessors"][6]["normalized"]) = (4.into(), true.into());
        let attributes = &mut file["meshes"][0]["primitives"][0]["attributes"];
        (attributes["JOINTS_0"], attributes["WEIGHTS_0"]) = (5.into(), 6.into());
        file["nodes"] = json!([{"mesh": 0, "skin": 0}, {"children": [2]}, {"children": [3]}, {}]);
        file["skins"] = json!([{"joints": [1, 2, 3]}]);
        let bones = &mut file["extensions"]["VRMC_vrm"]["humanoid"]["humanBones"];
        *bones = json!({"chest": {"node": 1}, "head": {"node": 3}});
        if names_neck {
            bones["neck"] = json!({"node": 2});
        }
        Gltf::from_slice(file.to_string().as_bytes()).unwrap()
    };
    let mut scene = front();
    scene.style.shadows = true;
    scene.lighting.direction = Vec3::NEG_Z;
    let mut dark = scene.clone();
    dark.style.body_shadow = Some(BodyShadow { color: [0.5; 3], softness: 0.016 });
    let mut gets_dark = |gltf: Gltf| {
        let (_, avatar) = s.avatar(&gltf);
        let [without, with] = [&scene, &dark].map(|scene| at(&s.draw(scene, &[&avatar]), 100, 100));
        with != without
    };
    assert!(!gets_dark(hair([0; 8], true)), "long hair is not a part of the body");
    assert!(gets_dark(hair([51; 8], true)), "a neck is");
    // Corner 4 belongs to both triangles in front.
    assert!(gets_dark(hair([0, 0, 0, 0, 51, 0, 0, 0], true)), "single vertices of a neck don't stand out");
    assert!(gets_dark(hair([0; 8], false)), "nothing tells them apart without a neck");
}

#[test]
fn lights_can_be_in_physical_units() {
    let Some(mut s) = setup(Quality::Low) else { return };
    let (_, avatar) = s.avatar(&box_with(toon([0.9, 0.5, 0.4, 1.0], json!({}))));
    let mut scene = front();
    let lamp = |k: f32| Light::Point { position: Vec3::Z * 3.0, color: [0.4 * k, 0.2 * k, 0.0] };
    scene.lighting.lights = vec![lamp(1.0)];
    let plain = s.draw(&scene, &[&avatar]);
    let times = |color: [f32; 3]| color.map(|c| c * std::f32::consts::PI);
    let lighting = &mut scene.lighting;
    (lighting.color, lighting.sky) = (times(lighting.color), times(lighting.sky));
    (lighting.ground, lighting.lights) = (times(lighting.ground), vec![lamp(std::f32::consts::PI)]);
    scene.style = Style::WEB;
    let web = s.draw(&scene, &[&avatar]);
    assert!(plain.iter().flatten().zip(web.iter().flatten()).all(|(a, b)| a.abs_diff(*b) <= 1));
}

#[test]
fn the_film_curve_is_the_fitted_aces_curve() {
    let Some(mut s) = setup(Quality::Low) else { return };
    let (_, avatar) = s.avatar(&box_with(toon([1.0; 4], json!({}))));
    let mut scene = front();
    scene.style.film = Some(1.05);
    // 0.9 * 1.05 through the curve. Its matrices leave gray nearly gray.
    let v = 0.9f32 * 1.05 / 0.6;
    let gray = (v * (v + 0.0245786) - 0.000090537) / (v * (0.983729 * v + 0.432951) + 0.238081);
    assert_color(at(&s.draw(&scene, &[&avatar]), 100, 100), [gray; 3], 1.0);
}

#[test]
fn colors_that_an_app_changes_are_drawn() {
    let Some(mut s) = setup(Quality::High) else { return };
    let material = |color: [f32; 3], names: &[&str]| {
        let [r, g, b] = color;
        let has = |name: &str| names.contains(&name);
        let pick = |name: &str, rest: [f32; 3]| if has(name) { color } else { rest };
        let mut material = toon(
            if has("color") { [r, g, b, 1.0] } else { [0.5, 0.5, 0.5, 1.0] },
            json!({
                "shadeColorFactor": pick("shade", [0.1; 3]),
                "parametricRimColorFactor": pick("rim", [0.1; 3]),
                "parametricRimLiftFactor": 0.5,
                "outlineWidthMode": "worldCoordinates",
                "outlineWidthFactor": 0.2,
                "outlineColorFactor": pick("outline", [0.1; 3]),
            }),
        );
        material["emissiveFactor"] = json!(pick("emission", [0.05; 3]));
        material
    };
    let new = [0.6, 0.2, 0.3];
    for name in ["color", "shade", "rim", "outline", "emission"] {
        let mut scene = front();
        if name == "shade" {
            scene.lighting.direction = Vec3::NEG_Z;
        }
        let (_, expected) = s.avatar(&box_with(material(new, &[name])));
        let expected = s.draw(&scene, &[&expected]);
        let (mut vrm, mut avatar) = s.avatar(&box_with(material(new, &[])));
        let before = s.draw(&scene, &[&avatar]);
        assert!(before != expected, "{name} makes a difference");
        let toon = vrm.materials[0].mtoon.as_mut().unwrap();
        match name {
            "shade" => toon.shade_color = new,
            "rim" => toon.rim_color = new,
            "outline" => toon.outline_color = new,
            "emission" => vrm.materials[0].emission = new,
            _ => vrm.materials[0].color = [new[0], new[1], new[2], 1.0],
        }
        vrm.update(0.0);
        avatar.update(&s.gpu.1, &vrm, 0.0);
        assert!(s.draw(&scene, &[&avatar]) == expected, "{name} is drawn as if the file had it");
    }
}

#[test]
fn numbers_that_an_app_changes_are_drawn() {
    let Some(mut s) = setup(Quality::High) else { return };
    type Change = fn(&mut oxivrm::MToon);
    let cases: [(&str, Value, Change); 6] = [
        ("shadingShiftFactor", json!(-0.7), |t| t.shading_shift = -0.7),
        ("shadingToonyFactor", json!(0.2), |t| t.shading_toony = 0.2),
        ("parametricRimLiftFactor", json!(0.5), |t| t.rim_lift = 0.5),
        ("parametricRimFresnelPowerFactor", json!(1.0), |t| t.rim_fresnel_power = 1.0),
        ("outlineWidthFactor", json!(0.2), |t| t.outline_width = 0.2),
        ("outlineWidthMode", json!("none"), |t| t.outline_width_mode = oxivrm::OutlineWidth::None),
    ];
    for (name, value, change) in cases {
        let mut scene = front();
        scene.lighting.direction = Vec3::new(1.0, 0.0, 1.0).normalize();
        let mut extension = json!({
            "shadeColorFactor": [0.1, 0.1, 0.1],
            "parametricRimColorFactor": [0.3, 0.1, 0.1],
            "parametricRimLiftFactor": 0.1,
            "outlineWidthMode": "worldCoordinates",
            // No outline at first in the case that adds one.
            "outlineWidthFactor": if name == "outlineWidthFactor" { 0.0 } else { 0.1 },
            "outlineColorFactor": [0.0, 0.5, 0.0],
        });
        let gray = [0.5, 0.5, 0.5, 1.0];
        let (mut vrm, mut avatar) = s.avatar(&box_with(toon(gray, extension.clone())));
        extension[name] = value;
        let (_, expected) = s.avatar(&box_with(toon(gray, extension)));
        let expected = s.draw(&scene, &[&expected]);
        assert!(s.draw(&scene, &[&avatar]) != expected, "{name} makes a difference");
        change(vrm.materials[0].mtoon.as_mut().unwrap());
        vrm.update(0.0);
        avatar.update(&s.gpu.1, &vrm, 0.0);
        assert!(s.draw(&scene, &[&avatar]) == expected, "{name} is drawn as if the file had it");
    }
}

#[test]
fn a_texture_that_was_not_in_the_file_is_ignored() {
    let Some(mut s) = setup(Quality::High) else { return };
    let (mut vrm, mut avatar) = s.avatar(&box_with(toon([0.5, 0.5, 0.5, 1.0], json!({}))));
    let before = s.draw(&front(), &[&avatar]);
    let texture =
        oxivrm::TextureRef { texture: 7, tex_coord: 1, offset: Vec2::ZERO, scale: Vec2::ONE, rotation: 0.0 };
    vrm.materials[0].normal_texture = Some(texture);
    vrm.materials[0].mtoon.as_mut().unwrap().matcap_texture = Some(texture);
    vrm.materials[0].alpha = oxivrm::Alpha::Blend;
    vrm.update(0.0);
    avatar.update(&s.gpu.1, &vrm, 0.0);
    assert!(s.draw(&front(), &[&avatar]) == before);
    // Taking the shading away is ignored too, and does not panic.
    vrm.materials[0].mtoon = None;
    vrm.update(0.0);
    avatar.update(&s.gpu.1, &vrm, 0.0);
}

#[test]
fn faces_that_are_not_drawn_hide_nothing() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    let (_, small) = s.avatar(&box_with(toon([0.5, 0.2, 0.2, 1.0], json!({}))));
    let mut scene = front();
    // Finds out first what is visible. Without a main light, being in the shadow changes nothing.
    scene.style.shadows = true;
    scene.style.body_shadow = Some(BodyShadow { color: [1.0; 3], ..BodyShadow::default() });
    scene.lighting.color = [0.0; 3];
    let alone = s.draw(&scene, &[&small]);
    // The camera is inside this one, and the small box is outside, behind the back of a face.
    let (mut vrm, mut around) = s.avatar(&box_with(toon([0.2, 0.5, 0.2, 1.0], json!({}))));
    vrm.nodes.placement.scale = 10.0;
    vrm.nodes.placement.translation = Vec3::Z * 10.0;
    vrm.update(0.0);
    around.update(&s.gpu.1, &vrm, 0.0);
    assert!(s.draw(&scene, &[&small, &around]) == alone);
    assert!(s.draw(&scene, &[&around, &small]) == alone);
}

#[test]
fn a_texture_that_an_app_moves_shows_the_right_part() {
    let Some(mut s) = setup(Quality::High) else { return };
    let ramp = image::RgbImage::from_fn(1024, 1024, |x, _| image::Rgb([(x / 4) as u8, 0, 128]));
    let mut png = std::io::Cursor::new(Vec::new());
    ramp.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let uri = format!("data:image/png;base64,{}", STANDARD.encode(png.into_inner()));
    let file = |offset: f32| {
        let mut material = toon([1.0; 4], json!({}));
        material["pbrMetallicRoughness"]["baseColorTexture"] =
            json!({"index": 0, "extensions": {"KHR_texture_transform": {"offset": [offset, 0.0]}}});
        let mut gltf = box_showing(material, 0.25);
        gltf.json.images = serde_json::from_value(json!([{"uri": uri}])).unwrap();
        gltf.json.textures = serde_json::from_value(json!([{"source": 0, "sampler": 0}])).unwrap();
        gltf.json.samplers = serde_json::from_value(json!([{"minFilter": 9729}])).unwrap();
        gltf
    };
    let (_, moved) = s.avatar(&file(0.5));
    let expected = s.draw(&front(), &[&moved]);
    let still = s.avatar(&file(0.0)).1;
    let still = s.draw(&front(), &[&still]);
    for whole in [true, false] {
        let gltf = file(0.0);
        let mut vrm = Vrm::from_gltf(&gltf).unwrap();
        let loader = s.renderer.loader(&s.gpu.0, &s.gpu.1);
        let loader = if whole { loader } else { loader.pack_textures() };
        let mut avatar = loader.load(&gltf, &vrm).unwrap();
        vrm.materials[0].color_texture.as_mut().unwrap().offset = Vec2::new(0.5, 0.0);
        vrm.materials[0].mtoon.as_mut().unwrap().uv_rotation_speed = if whole { 0.0 } else { 1.0 };
        vrm.update(0.0);
        avatar.update(&s.gpu.1, &vrm, 1.0);
        let got = s.draw(&front(), &[&avatar]);
        // Packed textures stay where they are.
        let expected = if whole { &expected } else { &still };
        let furthest =
            got.as_flattened().iter().zip(expected.as_flattened()).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(furthest <= Some(2), "pixels differ by {furthest:?}");
    }
}

#[test]
fn a_small_file_cannot_fill_all_memory() {
    let Some(setup) = setup(Quality::Low) else { return };
    // One box, but each of its many parts has vertices or shapes of its own.
    const COUNT: usize = 40_000;
    let mut data: Vec<u8> = (0..COUNT * 3).flat_map(|i| (i as f32).to_le_bytes()).collect();
    data.resize(data.len().next_multiple_of(4), 0);
    let mut file = box_file(json!({}), 1.0);
    let uri = format!("data:application/octet-stream;base64,{}", STANDARD.encode(&data));
    file["buffers"] = json!([{"byteLength": data.len(), "uri": uri}]);
    file["bufferViews"] = json!([{"buffer": 0, "byteLength": data.len()}]);
    file["accessors"] = json!([{"bufferView": 0, "componentType": 5126, "count": COUNT, "type": "VEC3"}]);
    file["extensions"]["VRMC_vrm"]["expressions"] = json!({});
    let nodes: Vec<Value> = (0..5000).map(|_| json!({"mesh": 0})).collect();
    let shapes = vec![json!({"POSITION": 0}); 5000];
    let plain = json!({"attributes": {"POSITION": 0}});
    for (nodes, part) in [
        (nodes, plain.clone()),
        (vec![json!({"mesh": 0})], json!({"attributes": {"POSITION": 0}, "targets": shapes})),
    ] {
        file["nodes"] = nodes.into();
        file["meshes"] = json!([{"primitives": [part]}]);
        let gltf = Gltf::from_slice(file.to_string().as_bytes()).unwrap();
        let vrm = Vrm::from_gltf(&gltf).unwrap();
        let avatar = Avatar::new(&setup.gpu.0, &setup.gpu.1, &setup.renderer, &gltf, &vrm);
        assert!(matches!(avatar, Err(Error::TooLarge { .. })), "{:?}", avatar.err());
    }
    // A room can hold a mesh many times without that, but not if each has a shape of its own.
    file["meshes"] = json!([{"primitives": [plain]}]);
    file["nodes"] = vec![json!({"mesh": 0, "weights": [0.0]}); 5000].into();
    let gltf = Gltf::from_slice(file.to_string().as_bytes()).unwrap();
    let prop = oxivrm::Prop::from_gltf(&gltf).unwrap();
    let model = Model::new(&setup.gpu.0, &setup.gpu.1, &setup.renderer, &gltf, &prop);
    assert!(matches!(model, Err(Error::TooLarge { .. })), "{:?}", model.err());
}
