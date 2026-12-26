//! Draws avatars together with rooms and props.
//! Skips everything if there is no GPU or software renderer.

#[path = "../examples/common/mod.rs"]
mod common;

use base64::{Engine, engine::general_purpose::STANDARD};
use oxivrm::{
    Gltf, Prop, Repeat, Vrm,
    glam::{Quat, Vec2, Vec3},
};
use oxivrm_wgpu::{
    Avatar, Background, Camera, Glow, Holdout, Light, Lighting, Model, Quality, Renderer, RimLight, Scene,
    Style, Surroundings, wgpu,
};
use serde_json::{Value, json};

const SIZE: (u32, u32) = (200, 200);

struct Setup {
    gpu: (wgpu::Device, wgpu::Queue),
    renderer: Renderer,
}

fn setup(quality: Quality) -> Option<Setup> {
    let Some(gpu) = common::gpu() else {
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
    fn draw(&mut self, scene: &Scene, avatars: &[&Avatar], props: &[&Model]) -> Vec<[u8; 4]> {
        let pixels = common::picture_with_props(&self.gpu, &mut self.renderer, SIZE, scene, avatars, props);
        pixels.chunks(4).map(|p| p.try_into().unwrap()).collect()
    }

    /// A white box at the origin.
    fn avatar(&self, size: f32) -> Avatar {
        let gltf =
            boxes(&[(Vec3::ZERO, Vec3::splat(size))], json!({"extensions": {"VRMC_materials_mtoon": {}}}));
        let vrm = Vrm::from_gltf(&gltf).unwrap();
        Avatar::new(&self.gpu.0, &self.gpu.1, &self.renderer, &gltf, &vrm).unwrap()
    }

    fn prop(&self, parts: &[(Vec3, Vec3)], material: Value) -> (Prop, Model) {
        let gltf = boxes(parts, material);
        let prop = Prop::from_gltf(&gltf).unwrap();
        let model = Model::new(&self.gpu.0, &self.gpu.1, &self.renderer, &gltf, &prop).unwrap();
        assert_eq!(model.warnings, [""; 0]);
        (prop, model)
    }
}

/// Boxes without normals, each a node of its own, by middle and size.
fn boxes(parts: &[(Vec3, Vec3)], material: Value) -> Gltf {
    let faces: [[u16; 4]; 6] =
        [[4, 5, 7, 6], [1, 0, 2, 3], [5, 1, 3, 7], [0, 4, 6, 2], [6, 7, 3, 2], [0, 1, 5, 4]];
    let mut data: Vec<u8> = Vec::new();
    for i in 0..8 {
        [i & 1, i >> 1 & 1, i >> 2].iter().for_each(|b| data.extend((*b as f32 - 0.5).to_le_bytes()));
    }
    for [a, b, c, d] in faces {
        [a, b, c, a, c, d].iter().for_each(|i| data.extend(i.to_le_bytes()));
    }
    let nodes: Vec<_> = (parts.iter())
        .map(|(at, size)| json!({"mesh": 0, "translation": at.to_array(), "scale": size.to_array()}))
        .collect();
    let json = json!({
        "asset": {"version": "2.0"},
        "extensions": {"VRMC_vrm": {"specVersion": "1.0", "humanoid": {"humanBones": {}}}},
        "nodes": nodes,
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1, "material": 0}]}],
        "materials": [material],
        "accessors": [{"bufferView": 0, "componentType": 5126, "count": 8, "type": "VEC3"},
            {"bufferView": 1, "componentType": 5123, "count": 36, "type": "SCALAR"}],
        "bufferViews": [{"buffer": 0, "byteLength": 96}, {"buffer": 0, "byteOffset": 96, "byteLength": 72}],
        "buffers": [{"byteLength": data.len(),
            "uri": format!("data:application/octet-stream;base64,{}", STANDARD.encode(&data))}],
    });
    Gltf::from_slice(json.to_string().as_bytes()).unwrap()
}

/// Rough and not metallic, so that nearly all light is diffuse.
fn matte(color: [f32; 4]) -> Value {
    json!({"pbrMetallicRoughness": {"baseColorFactor": color, "metallicFactor": 0.0}})
}

fn unlit(color: [f32; 4]) -> Value {
    json!({"pbrMetallicRoughness": {"baseColorFactor": color}, "extensions": {"KHR_materials_unlit": {}}})
}

/// A camera 10 m in front. Avatars are white, and this light makes them 0.9 bright.
fn front() -> Scene {
    let lighting = Lighting {
        direction: Vec3::Z,
        color: [0.7; 3],
        sky: [0.2; 3],
        ground: [0.2; 3],
        rim: RimLight { color: [0.0; 3], width: 0.0 },
        lights: Vec::new(),
    };
    Scene {
        camera: Camera::look_at(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO),
        lighting,
        style: Style::PLAIN,
        glow: Glow { strength: 0.0, ..Glow::default() },
        background: Background::Transparent,
        first_person: None,
    }
}

fn with_shadows(eye: Vec3, target: Vec3, light: Vec3) -> Scene {
    let mut scene = front();
    scene.camera = Camera::look_at(eye, target);
    scene.lighting.direction = light;
    scene.style.shadows = true;
    scene
}

fn middle(picture: &[[u8; 4]]) -> [u8; 4] {
    picture[(100 * SIZE.0 + 100) as usize]
}

const RED: [u8; 4] = [255, 0, 0, 255];

#[test]
fn furniture_hides_avatars_and_the_other_way_around() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    let avatar = s.avatar(1.0);
    let (mut prop, mut model) = s.prop(&[(Vec3::Z * 2.0, Vec3::splat(0.5))], unlit([1.0, 0.0, 0.0, 1.0]));
    assert_eq!(middle(&s.draw(&front(), &[&avatar], &[&model])), RED);
    prop.nodes[0].translation = Vec3::Z * -2.0;
    prop.update();
    model.update(&s.gpu.1, &prop);
    let picture = s.draw(&front(), &[&avatar], &[&model]);
    assert!(middle(&picture)[1] > 200, "now the avatar is in front");
    let (_, model) = s.prop(&[(Vec3::Z * 2.0, Vec3::splat(0.5))], {
        let mut glass = unlit([1.0, 0.0, 0.0, 0.5]);
        glass["alphaMode"] = "BLEND".into();
        glass
    });
    let [red, green, _, alpha] = middle(&s.draw(&front(), &[&avatar], &[&model]));
    assert!(red > green + 20 && green > 100 && alpha == 255, "the avatar shows through: {red}, {green}");
}

#[test]
fn parts_can_be_hidden_and_painted() {
    let Some(mut s) = setup(Quality::Low) else { return };
    let (mut prop, mut model) = s.prop(&[(Vec3::ZERO, Vec3::ONE)], unlit([1.0, 0.0, 0.0, 1.0]));
    model.set_visible(0, false);
    assert_eq!(middle(&s.draw(&front(), &[], &[&model])), [0; 4]);
    model.set_visible(0, true);
    prop.materials[0].color = [0.0, 1.0, 0.0, 1.0];
    model.update(&s.gpu.1, &prop);
    assert_eq!(middle(&s.draw(&front(), &[], &[&model])), [0, 255, 0, 255]);
}

#[test]
fn spotlights_shine_in_a_cone() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    let (_, wall) = s.prop(&[(Vec3::Z * -0.5, Vec3::new(9.0, 9.0, 1.0))], matte([1.0; 4]));
    let mut scene = front();
    (scene.lighting.color, scene.lighting.sky, scene.lighting.ground) = ([0.0; 3], [0.0; 3], [0.0; 3]);
    // The picture is 5.4 m high at the wall, so a meter is 37 pixels.
    let spot = |inner: f32, outer: f32| Light::Spot {
        position: Vec3::Z * 2.0,
        direction: Vec3::NEG_Z,
        color: [2.0; 3],
        inner: inner.atan(),
        outer: outer.atan(),
    };
    scene.lighting.lights = vec![Light::Point { position: Vec3::Z * 2.0, color: [2.0; 3] }];
    let point = s.draw(&scene, &[], &[&wall]);
    scene.lighting.lights = vec![spot(0.4, 0.6)];
    let cone = s.draw(&scene, &[], &[&wall]);
    let row = |picture: &[[u8; 4]], x: usize| picture[100 * 200 + x][0];
    assert!(row(&point, 100) > 150 && row(&point, 160) > 80);
    assert_eq!(row(&cone, 100), row(&point, 100));
    assert_eq!(row(&cone, 125), row(&point, 125), "0.68 of 0.8 m");
    assert!(row(&cone, 138) < row(&point, 138) && row(&cone, 138) > 0, "fades at 1 m");
    assert_eq!(row(&cone, 150), 0);
}

#[test]
fn lamps_cast_shadows_on_walls_and_avatars() {
    for quality in [Quality::Medium, Quality::High] {
        let Some(mut s) = setup(quality) else { return };
        let (_, wall) = s.prop(&[(Vec3::Z * -2.5, Vec3::new(9.0, 9.0, 1.0))], matte([1.0; 4]));
        let avatar = s.avatar(0.6);
        let (_, block) = s.prop(&[(Vec3::new(-0.5, 0.0, 0.8), Vec3::splat(0.4))], matte([1.0; 4]));
        let mut scene = front();
        scene.lighting.color = [0.0; 3];
        // To the left in front, so that shadows fall to the right.
        let position = Vec3::new(-1.0, 0.0, 1.6);
        let point = Light::Point { position, color: [3.0; 3] };
        let (direction, inner, outer) = (-position, 0.6, 0.8);
        let spot = Light::Spot { position, direction, color: [3.0; 3], inner, outer };
        for light in [point, spot] {
            scene.lighting.lights = vec![light];
            scene.style.lamp_shadows = false;
            let open = s.draw(&scene, &[&avatar], &[&wall, &block]);
            scene.style.lamp_shadows = true;
            let shaded = s.draw(&scene, &[&avatar], &[&wall, &block]);
            // Behind the avatar, 1.25 m to the right on the wall, which is 12 m from the camera.
            let at = |picture: &[[u8; 4]], x: usize| picture[100 * 200 + x][0];
            let on_wall = 100 + (1.25 / (12.0 * 0.268) * 100.0) as usize;
            assert!(at(&open, on_wall) > at(&shaded, on_wall) + 30, "{light:?}: the avatar shades the wall");
            assert!(at(&open, 100) > at(&shaded, 100) + 30, "{light:?}: the block shades the avatar");
            assert_eq!(at(&open, 20), at(&shaded, 20), "{light:?}: nothing is in between");
        }
        // Without a room, one map around the avatars is enough.
        let before = s.renderer.gpu_bytes();
        let mut fresh = setup(quality).unwrap();
        let avatar = fresh.avatar(0.6);
        scene.lighting.lights = vec![point];
        fresh.draw(&scene, &[&avatar], &[]);
        assert!(fresh.renderer.gpu_bytes() < before);
    }
}

#[test]
fn metal_props_show_their_surroundings() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    let chrome =
        json!({"pbrMetallicRoughness": {"baseColorFactor": [0.8, 0.4, 0.2, 1.0], "roughnessFactor": 0.1}});
    let (_, model) = s.prop(&[(Vec3::ZERO, Vec3::ONE)], chrome);
    let mut scene = front();
    scene.lighting.color = [0.0; 3];
    let without = s.draw(&scene, &[], &[&model]);
    // The front of the box reflects what is behind the camera.
    let behind =
        Surroundings::from_fn(&s.gpu.0, &s.gpu.1, |to| if to.z > 0.0 { [0.5; 3] } else { [0.0, 0.0, 9.0] });
    s.renderer.set_surroundings(Some(behind));
    let close = |pixel: [u8; 4]| pixel.iter().zip([170, 124, 89, 255]).all(|(a, b)| a.abs_diff(b) <= 3);
    let shown = middle(&s.draw(&scene, &[], &[&model]));
    assert!(close(shown), "half of the metal's color: {shown:?}");
    s.renderer.set_surroundings(None);
    assert!(s.draw(&scene, &[], &[&model]) == without);
}

#[test]
fn turned_stretched_and_mirrored_boxes_are_lit_from_the_right_side() {
    let Some(mut s) = setup(Quality::Low) else { return };
    let (mut prop, mut model) = s.prop(&[(Vec3::ZERO, Vec3::ONE)], matte([1.0; 4]));
    let straight = middle(&s.draw(&front(), &[], &[&model]))[0];
    prop.nodes[0].rotation = Quat::from_rotation_y(0.7);
    prop.nodes[0].scale = Vec3::new(3.0, 1.0, 1.0);
    prop.update();
    model.update(&s.gpu.1, &prop);
    let turned = middle(&s.draw(&front(), &[], &[&model]))[0];
    assert!(turned < straight - 10 && turned > straight / 2, "{turned} and {straight}");

    let (_, mirrored) = s.prop(&[(Vec3::ZERO, Vec3::new(-1.0, 1.0, 1.0))], matte([1.0; 4]));
    let mirrored = middle(&s.draw(&front(), &[], &[&mirrored]));
    assert_eq!(mirrored, [straight, straight, straight, 255]);
}

#[test]
fn avatars_shade_the_floor_and_furniture_shades_avatars() {
    for quality in [Quality::Medium, Quality::High] {
        let Some(mut s) = setup(quality) else { return };
        let floor = [(Vec3::Y * -1.05, Vec3::new(8.0, 0.1, 8.0))];
        let (_, floor) = s.prop(&floor, matte([1.0; 4]));
        // The light comes from the upper left, so the shadow lies to the right.
        let light = Vec3::new(-1.0, 1.0, 0.0);
        let scene = with_shadows(Vec3::new(1.0, 3.0, 6.0), Vec3::new(1.0, -1.0, 0.0), light);
        let avatar = s.avatar(0.3);
        let shaded = middle(&s.draw(&scene, &[&avatar], &[&floor]))[0];
        let open = middle(&s.draw(&scene, &[], &[&floor]))[0];
        assert!(
            open > shaded.saturating_add(60),
            "the floor: {open} without the avatar, and {shaded} with it"
        );

        // Something high above, far outside of the avatar's own space, shades its top.
        let (_, roof) = s.prop(&[(light * 4.0, Vec3::splat(1.5))], matte([1.0; 4]));
        let scene = with_shadows(Vec3::new(0.0, 5.0, 5.0), Vec3::Y * 0.15, light);
        let open = middle(&s.draw(&scene, &[&avatar], &[]))[0];
        let shaded = middle(&s.draw(&scene, &[&avatar], &[&roof]))[0];
        assert!(
            open > shaded.saturating_add(60),
            "the avatar: {open} without the roof, and {shaded} with it"
        );
    }
}

#[test]
fn the_shadows_of_the_room_follow_what_moves() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    let parts = [(Vec3::Y * -1.05, Vec3::new(8.0, 0.1, 8.0)), (Vec3::Y, Vec3::splat(1.0))];
    let (mut prop, mut model) = s.prop(&parts, matte([1.0; 4]));
    let mut scene = with_shadows(Vec3::new(0.0, 0.0, 6.0), Vec3::new(0.0, -1.0, 0.0), Vec3::Y);
    let shaded = middle(&s.draw(&scene, &[], &[&model]))[0];
    assert_eq!(middle(&s.draw(&scene, &[], &[&model]))[0], shaded, "the kept shadow map still fits");
    prop.nodes[1].translation.x = 3.0;
    prop.update();
    model.update(&s.gpu.1, &prop);
    let open = middle(&s.draw(&scene, &[], &[&model]))[0];
    assert!(open > shaded.saturating_add(60), "{open} and {shaded}");
    scene.lighting.direction = Vec3::new(3.0, 2.0, 0.0);
    let turned = middle(&s.draw(&scene, &[], &[&model]))[0];
    assert!(turned < open - 40, "the light moved: {turned} and {open}");
    model.set_casts_shadow(1, false);
    let without = middle(&s.draw(&scene, &[], &[&model]))[0];
    assert!(without > turned + 30, "{without} and {turned}");
}

#[test]
fn light_reaches_into_a_closed_room() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    let thin = 0.1;
    let room = [
        (Vec3::Y * -1.5, Vec3::new(6.0, thin, 6.0)),
        (Vec3::Y * 1.5, Vec3::new(6.0, thin, 6.0)),
        (Vec3::Z * -3.0, Vec3::new(6.0, 3.0, thin)),
        (Vec3::X * -3.0, Vec3::new(thin, 3.0, 6.0)),
        (Vec3::X * 3.0, Vec3::new(thin, 3.0, 6.0)),
        (Vec3::new(0.0, 0.0, -0.5), Vec3::new(1.0, 0.2, 1.0)),
    ];
    let (_, model) = s.prop(&room, matte([1.0; 4]));
    let light = Vec3::new(0.0, 1.0, 0.0);
    let mut look = |x: f32| {
        let target = Vec3::new(x, -1.45, -0.5);
        middle(&s.draw(&with_shadows(Vec3::new(x, -0.6, 2.5), target, light), &[], &[&model]))[0]
    };
    let (open, under_table) = (look(1.5), look(0.0));
    assert!(open > under_table.saturating_add(60), "{open} in the open, and {under_table} under the table");
}

#[test]
fn a_holdout_hides_the_avatar_and_shows_the_background() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    let avatar = s.avatar(1.0);
    let place = [(Vec3::Z * 2.0, Vec3::splat(0.5))];
    let (prop, mut model) = s.prop(&place, unlit([1.0, 0.0, 0.0, 1.0]));
    model.set_holdout(0, Some(Holdout::default()));
    model.update(&s.gpu.1, &prop);
    let picture = s.draw(&front(), &[&avatar], &[&model]);
    assert_eq!(middle(&picture), [0; 4]);
    assert!(picture[(100 * SIZE.0 + 86) as usize][3] == 255, "beside it the avatar shows");
    let blue = Scene { background: Background::Color([0.0, 0.0, 1.0]), ..front() };
    assert_eq!(middle(&s.draw(&blue, &[&avatar], &[&model])), [0, 0, 255, 255]);

    let avatar = s.avatar(0.3);
    // As a floor it is invisible, except where the avatar's shadow falls.
    let floor = [(Vec3::Y * -1.05, Vec3::new(8.0, 0.1, 8.0))];
    let (prop, mut floor) = s.prop(&floor, matte([1.0; 4]));
    floor.set_holdout(0, Some(Holdout { shadow: 0.6, contact: 0.0 }));
    floor.update(&s.gpu.1, &prop);
    let mut scene =
        with_shadows(Vec3::new(1.0, 3.0, 6.0), Vec3::new(1.0, -1.0, 0.0), Vec3::new(-1.0, 1.0, 0.0));
    let [red, _, _, alpha] = middle(&s.draw(&scene, &[&avatar], &[&floor]));
    assert_eq!((red, alpha), (0, 153));
    // Over a background it looks the same as when a window system blends it: 188 * 0.4.
    scene.background = Background::Color([0.5; 3]);
    let [gray, ..] = middle(&s.draw(&scene, &[&avatar], &[&floor]));
    assert!((73..=78).contains(&gray), "{gray}");
    scene.background = Background::Transparent;
    scene.camera = Camera::look_at(Vec3::new(3.0, 3.0, 6.0), Vec3::new(3.0, -1.0, 0.0));
    assert_eq!(middle(&s.draw(&scene, &[&avatar], &[&floor])), [0; 4]);
}

#[test]
fn a_picture_fills_the_background() {
    let Some(mut s) = setup(Quality::Low) else { return };
    // Three columns: red, green and blue. In a square output only the middle one is left.
    let texture = s.gpu.0.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: 96, height: 32, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let pixel = |i: usize| [[200, 0, 0, 255], [0, 120, 0, 255], [0, 0, 200, 255]][i % 96 / 32];
    let pixels: Vec<u8> = (0..96 * 32).flat_map(pixel).collect();
    let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(96 * 4), rows_per_image: None };
    s.gpu.1.write_texture(texture.as_image_copy(), &pixels, layout, texture.size());
    s.renderer.set_picture(Some(texture.create_view(&Default::default())));
    let scene = Scene { background: Background::Picture, ..front() };
    let picture = s.draw(&scene, &[], &[]);
    for x in [3, 100, 196] {
        assert_eq!(picture[100 * 200 + x], [0, 120, 0, 255], "at {x}");
    }
    assert_eq!(middle(&s.draw(&front(), &[], &[])), [0; 4], "only if the scene asks for it");
}

#[test]
fn a_lens_shift_slides_the_picture() {
    let Some(mut s) = setup(Quality::Low) else { return };
    let (_, model) = s.prop(&[(Vec3::ZERO, Vec3::ONE)], unlit([1.0, 0.0, 0.0, 1.0]));
    let mut scene = front();
    let columns = |picture: Vec<[u8; 4]>| -> Vec<usize> {
        (0..200).filter(|x| picture[100 * 200 + x] == RED).collect()
    };
    let before = columns(s.draw(&scene, &[], &[&model]));
    scene.camera.shift = Vec2::new(0.5, 0.0);
    let after = columns(s.draw(&scene, &[], &[&model]));
    assert_eq!(before.iter().map(|x| x + 50).collect::<Vec<_>>(), after);
}

#[test]
fn lamps_light_the_room() {
    let Some(mut s) = setup(Quality::Low) else { return };
    let (_, model) = s.prop(&[(Vec3::ZERO, Vec3::ONE)], matte([1.0; 4]));
    let mut scene = front();
    scene.lighting.color = [0.0; 3];
    let dark = middle(&s.draw(&scene, &[], &[&model]));
    let position = Vec3::Z * 1.5;
    scene.lighting.lights = vec![Light::Point { position, color: [0.5, 0.0, 0.0] }];
    let lit = middle(&s.draw(&scene, &[], &[&model]));
    assert!(lit[0] > dark[0] + 60 && lit[1] == dark[1], "{lit:?} and {dark:?}");
}

#[test]
fn the_floor_is_darker_around_feet() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../avatars");
    let Ok(gltf) = Gltf::from_path(folder.join("sample-a.vrm")) else {
        assert!(
            std::env::var_os("SKIP_MISSING").is_some(),
            "run scripts/fetch-avatars.sh, see Tests in README.md"
        );
        assert!(
            std::env::var_os("SKIP_MISSING").is_some(),
            "run scripts/fetch-avatars.sh, see Tests in README.md"
        );
        eprintln!("skipped: run scripts/fetch-avatars.sh");
        return;
    };
    let Some(mut s) = setup(Quality::Medium) else { return };
    let vrm = Vrm::from_gltf(&gltf).unwrap();
    let avatar = Avatar::new(&s.gpu.0, &s.gpu.1, &s.renderer, &gltf, &vrm).unwrap();
    let (_, floor) = s.prop(&[(Vec3::Y * -0.05, Vec3::new(8.0, 0.1, 8.0))], matte([1.0; 4]));
    // Between the feet, compared with the same place without contact shadows.
    let foot = vrm.humanoid.rest_position(oxivrm::Bone::LeftFoot).unwrap();
    let mut look = |distance: f32, contact_shadows: f32| {
        let target = Vec3::new(0.0, 0.0, foot.z + distance);
        let mut scene = with_shadows(target + Vec3::new(0.0, 1.0, 1.0), target, Vec3::new(0.0, 1.0, 1.0));
        scene.style.contact_shadows = contact_shadows;
        middle(&s.draw(&scene, &[&avatar], &[&floor]))[0]
    };
    let (near, far, without) = (look(0.05, 1.0), look(1.0, 1.0), look(0.05, 0.0));
    assert!(near + 40 < without, "{near} with, {without} without");
    assert_eq!(far, look(1.0, 0.0), "farther away nothing changes");

    // On something soft, feet sink in and darken it all the same.
    let raised = foot.y + 0.03;
    let (_, bed) = s.prop(&[(Vec3::Y * (raised - 0.05), Vec3::new(8.0, 0.1, 8.0))], matte([1.0; 4]));
    let mut look = |contact_shadows: f32| {
        let target = Vec3::new(0.0, raised, foot.z);
        let mut scene = with_shadows(target + Vec3::new(0.0, 1.0, 1.0), target, Vec3::new(0.0, 1.0, 1.0));
        scene.style.contact_shadows = contact_shadows;
        middle(&s.draw(&scene, &[&avatar], &[&bed]))[0]
    };
    let (with, without) = (look(1.0), look(0.0));
    assert!(with + 40 < without, "{with} with, {without} without");

    // On a painted floor, each kind of shadow has a setting of its own.
    let (prop, mut floor) = s.prop(&[(Vec3::Y * -0.05, Vec3::new(8.0, 0.1, 8.0))], matte([1.0; 4]));
    let target = Vec3::new(0.0, 0.0, foot.z);
    let mut scene = with_shadows(target + Vec3::new(0.0, 1.0, 1.0), target, Vec3::new(0.0, 1.0, 0.05));
    scene.style.contact_shadows = 0.0;
    let mut dark = |shadow: f32, contact: f32| {
        floor.set_holdout(0, Some(Holdout { shadow, contact }));
        floor.update(&s.gpu.1, &prop);
        middle(&s.draw(&scene, &[&avatar], &[&floor]))[3]
    };
    let (none, cast, contact, both) = (dark(0.0, 0.0), dark(0.5, 0.0), dark(0.0, 0.5), dark(0.5, 0.5));
    assert!(none == 0 && cast > 90 && contact > 40 && both > cast.max(contact), "{cast}, {contact}, {both}");
}

#[test]
fn props_show_their_textures() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(4, 4, image::Rgb([255, 0, 0]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let mut material = unlit([1.0; 4]);
    material["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": 0});
    let mut gltf = boxes(&[(Vec3::ZERO, Vec3::ONE)], material);
    let uri = format!("data:image/png;base64,{}", STANDARD.encode(png.into_inner()));
    gltf.json.images = serde_json::from_value(json!([{"uri": uri}])).unwrap();
    gltf.json.textures = serde_json::from_value(json!([{"source": 0}])).unwrap();
    let prop = Prop::from_gltf(&gltf).unwrap();
    let model = Model::new(&s.gpu.0, &s.gpu.1, &s.renderer, &gltf, &prop).unwrap();
    assert_eq!(middle(&s.draw(&front(), &[], &[&model])), RED);

    // Prepared elsewhere, as in browsers. The file itself has no images any more.
    let jobs = Model::images(&s.gpu.0, &s.gpu.1, &s.renderer, &gltf, &prop);
    assert_eq!(jobs.len(), 1);
    let loader = s.renderer.loader(&s.gpu.0, &s.gpu.1);
    let ready = jobs[0].prepare(&gltf.image_bytes(0).unwrap()).unwrap();
    let images = [(jobs[0], loader.upload(jobs[0], ready))];
    gltf.json.images[0].uri = None;
    let model = Model::with_images(&s.gpu.0, &s.gpu.1, &s.renderer, &gltf, &prop, images).unwrap();
    assert_eq!((&model.warnings[..], middle(&s.draw(&front(), &[], &[&model]))), (&[][..], RED));
}

#[test]
fn shadows_on_the_floor_can_be_soft() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    let floor = (Vec3::Y * -1.05, Vec3::new(4.0, 0.1, 4.0));
    let (_, model) = s.prop(&[floor, (Vec3::ZERO, Vec3::new(1.0, 0.1, 1.0))], matte([1.0; 4]));
    let mut scene = with_shadows(Vec3::new(0.0, -0.2, 6.0), Vec3::new(0.5, -1.0, 0.0), Vec3::Y);
    let mut edge = |softness: f32| {
        scene.style.room_shadow_softness = softness;
        let picture = s.draw(&scene, &[], &[&model]);
        let row: Vec<_> = (0..200).map(|x| picture[100 * 200 + x][0]).collect();
        let (dark, light) = (row[75], row[150]);
        row[60..150].iter().filter(|v| **v > dark + 3 && **v + 3 < light).count()
    };
    let (crisp, soft) = (edge(0.0), edge(0.15));
    assert!(crisp <= 3 && (7..=16).contains(&soft), "{crisp} and {soft} pixels wide");
}

#[test]
fn small_props_darken_what_they_stand_on() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    let size = Vec3::new(0.1, 0.1, 0.1);
    let mut look = |height: f32, beside: f32, size: Vec3, holdout: bool| {
        let table = (Vec3::Y * -0.05, Vec3::new(4.0, 0.1, 4.0));
        let (prop, mut table) = s.prop(&[table], matte([1.0; 4]));
        let cup = s.prop(&[(Vec3::Y * (height + size.y * 0.5), size)], matte([1.0; 4])).1;
        if holdout {
            table.set_holdout(0, Some(Holdout { shadow: 0.0, contact: 0.5 }));
            table.update(&s.gpu.1, &prop);
        }
        let target = Vec3::new(size.x * 0.5 + beside, 0.0, 0.0);
        let mut scene = with_shadows(target + Vec3::new(0.5, 1.0, 0.0), target, Vec3::Y);
        scene.style.shadows = false;
        scene.style.contact_shadows = if holdout { 0.0 } else { 0.5 };
        middle(&s.draw(&scene, &[], &[&table, &cup]))[if holdout { 3 } else { 0 }]
    };
    let plain = look(0.0, 0.5, size, false);
    let (close, lifted) = (look(0.0, 0.02, size, false), look(0.3, 0.02, size, false));
    assert!(close + 30 < plain, "{close} beside the cup, {plain} far from it");
    assert_eq!(lifted, plain, "nothing below a cup in the air");
    assert_eq!(look(0.0, 0.02, Vec3::new(1.0, 0.1, 1.0), false), plain, "nor below furniture");
    let painted = look(0.0, 0.02, size, true);
    assert!((80..=127).contains(&painted) && look(0.0, 0.5, size, true) == 0, "{painted}");
}

#[test]
fn contact_shadows_leave_the_prop_itself_alone() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    let (_, cup) = s.prop(&[(Vec3::ZERO, Vec3::splat(0.4))], matte([1.0; 4]));
    let mut look = |contact_shadows: f32| {
        let mut scene = with_shadows(Vec3::new(1.0, 1.5, 2.0), Vec3::ZERO, Vec3::Y);
        scene.style.shadows = false;
        scene.style.contact_shadows = contact_shadows;
        s.draw(&scene, &[], &[&cup])
    };
    assert!(look(1.0) == look(0.0));
}

/// A sheet of one square meter, facing the camera, whose only animation moves it up by
/// two meters in a second: its node, its joint or its morph target.
fn rising_sheet(what: &str) -> Gltf {
    let mut data: Vec<f32> = Vec::new();
    let (mut views, mut accessors) = (Vec::new(), Vec::new());
    let mut add = |values: &[f32], kind: &str, width: usize| {
        views.push(json!({"buffer": 0, "byteOffset": data.len() * 4, "byteLength": values.len() * 4}));
        accessors.push(json!({"bufferView": views.len() - 1, "componentType": 5126,
            "count": values.len() / width, "type": kind}));
        data.extend(values);
        accessors.len() - 1
    };
    let corners = [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]];
    let positions = add(&corners.map(|[x, y]| [x, y, 0.0]).concat(), "VEC3", 3);
    let up = add(&[[0.0, 1.0, 0.0]; 6].concat(), "VEC3", 3);
    let joints = add(&[0.0; 24], "VEC4", 4);
    let weights = add(&[[1.0, 0.0, 0.0, 0.0]; 6].concat(), "VEC4", 4);
    let times = add(&[0.0, 1.0], "SCALAR", 1);
    let (path, node, output) = match what {
        "morph" => ("weights", 0, add(&[0.0, 2.0], "SCALAR", 1)),
        "joint" => ("translation", 1, add(&[0.0, 0.0, 0.0, 0.0, 2.0, 0.0], "VEC3", 3)),
        _ => ("translation", 0, add(&[0.0, 0.0, 0.0, 0.0, 2.0, 0.0], "VEC3", 3)),
    };
    let mut attributes = json!({"POSITION": positions});
    let mut sheet = json!({"mesh": 0});
    if what == "joint" {
        (attributes["JOINTS_0"], attributes["WEIGHTS_0"]) = (json!(joints), json!(weights));
        sheet["skin"] = json!(0);
    }
    let targets = if what == "morph" { json!([{"POSITION": up}]) } else { json!([]) };
    let bytes: Vec<u8> = data.iter().flat_map(|n| n.to_le_bytes()).collect();
    let json = json!({
        "nodes": [sheet, {}],
        "skins": [{"joints": [1]}],
        "meshes": [{"primitives": [{"attributes": attributes, "targets": targets, "material": 0}]}],
        "materials": [unlit([1.0, 0.0, 0.0, 1.0])],
        "animations": [{"samplers": [{"input": times, "output": output}],
            "channels": [{"sampler": 0, "target": {"node": node, "path": path}}]}],
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": bytes.len(),
            "uri": format!("data:application/octet-stream;base64,{}", STANDARD.encode(&bytes))}],
    });
    Gltf::from_slice(json.to_string().as_bytes()).unwrap()
}

#[test]
fn animations_move_nodes_skins_and_morph_targets() {
    let Some(mut s) = setup(Quality::Medium) else { return };
    let new = |s: &Setup, gltf: &Gltf, prop: &Prop| {
        let model = Model::new(&s.gpu.0, &s.gpu.1, &s.renderer, gltf, prop).unwrap();
        assert_eq!(model.warnings, [""; 0]);
        model
    };
    let mut pictures = Vec::new();
    for what in ["node", "joint", "morph"] {
        let gltf = rising_sheet(what);
        let mut prop = Prop::from_gltf(&gltf).unwrap();
        assert_eq!(prop.warnings, [""; 0]);
        let mut model = new(&s, &gltf, &prop);
        assert_eq!(middle(&s.draw(&front(), &[], &[&model])), RED, "{what}");
        prop.animations[0].play(1.0, Repeat::Hold);
        assert!(prop.animate(0.9));
        model.update(&s.gpu.1, &prop);
        let moved = s.draw(&front(), &[], &[&model]);
        assert_eq!(middle(&moved), [0; 4], "{what}: it has left the middle");
        assert!(moved.contains(&RED), "{what}: but not the picture");
        let fresh = new(&s, &gltf, &prop);
        assert!(moved == s.draw(&front(), &[], &[&fresh]), "{what}: like one loaded at this time");
        // Moving the whole prop still works.
        prop.nodes.placement.translation.y = -1.8;
        prop.update();
        model.update(&s.gpu.1, &prop);
        assert_eq!(middle(&s.draw(&front(), &[], &[&model])), RED, "{what}");
        pictures.push(moved);
    }
    assert!(pictures[0] == pictures[1] && pictures[1] == pictures[2]);
}
