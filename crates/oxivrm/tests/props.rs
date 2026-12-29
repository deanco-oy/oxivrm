//! Rooms, props, and what avatars hold and wear.

mod common;

use base64::{Engine, prelude::BASE64_STANDARD as STANDARD};
use oxivrm::{
    Alpha, Bone, Error, Gltf, Mount, Prop, PropLightKind, Repeat, Vrm,
    glam::{EulerRot, Quat, Vec3},
};
use serde_json::{Value, json};

fn prop(json: Value) -> Result<Prop, Error> {
    Prop::from_gltf(&Gltf::from_slice(json.to_string().as_bytes()).unwrap())
}

fn avatars() -> impl Iterator<Item = (&'static str, Gltf, Vrm)> {
    [common::SAMPLE_A, common::SAMPLE_B, common::SAMPLE_0X].into_iter().filter_map(|name| {
        let gltf = Gltf::from_vec(common::avatar(name)?).unwrap();
        let vrm = Vrm::from_gltf(&gltf).unwrap();
        Some((name, gltf, vrm))
    })
}

#[track_caller]
fn assert_near(a: Vec3, b: Vec3, gap: f32) {
    assert!((a - b).length() <= gap, "{a} is not {b}");
}

#[test]
fn a_plain_file_becomes_a_prop_with_lights_and_only_its_own_scene() {
    let prop = prop(json!({
        "scene": 1,
        "scenes": [{"nodes": [0]}, {"nodes": [1]}],
        "nodes": [
            {"name": "old", "extensions": {"KHR_lights_punctual": {"light": 0}}},
            {"name": "door", "children": [2]},
            {"name": "lamp", "translation": [0, 2, 0], "extensions": {"KHR_lights_punctual": {"light": 1}}}],
        "materials": [
            {"extensions": {"KHR_materials_transmission": {"transmissionFactor": 1.0}}},
            {"occlusionTexture": {"index": 0, "strength": 0.5}}],
        "extensions": {"KHR_lights_punctual": {"lights": [
            {"type": "point"}, {"type": "spot", "intensity": 40, "color": [1, 0.5, 0], "spot": {"outerConeAngle": 0.5}}]}},
    }))
    .unwrap();
    assert_eq!([0, 1, 2, 3].map(|i| prop.is_shown(i)), [false, true, true, false]);
    assert_eq!((prop.find("lamp"), prop.find("cat")), (Some(2), None));
    let [light] = prop.lights[..] else { panic!("{:?}", prop.lights) };
    assert_eq!((light.node, light.intensity, light.color), (2, 40.0, [1.0, 0.5, 0.0]));
    assert_eq!(light.kind, PropLightKind::Spot { inner: 0.0, outer: 0.5 });
    assert_eq!(prop.materials[0].alpha, Alpha::Blend, "glass is see-through");
    assert_eq!(prop.materials[1].occlusion_strength, 0.5);
}

#[test]
fn nodes_and_the_whole_prop_can_move() {
    let mut prop = prop(json!({"nodes": [{"children": [1]}, {"translation": [1, 0, 0]}]})).unwrap();
    prop.nodes[0].rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    prop.nodes.placement.translation = Vec3::Y;
    prop.nodes.placement.scale = 2.0;
    prop.update();
    assert_near(prop.nodes[1].world().w_axis.truncate(), Vec3::new(0.0, 1.0, -2.0), 1e-5);
}

#[test]
fn packed_meshes_are_refused_by_name() {
    let draco = json!({"meshes": [{"primitives": [{"extensions": {"KHR_draco_mesh_compression": {}}}]}]});
    let meshopt = json!({"bufferViews": [{"extensions": {"EXT_meshopt_compression": {}}}]});
    for (file, name) in [(draco, "Draco"), (meshopt, "meshopt")] {
        let error = prop(file).unwrap_err();
        assert!(error.to_string().contains(name), "{error}");
    }
}

#[test]
fn a_grip_is_in_the_palm_of_every_avatar() {
    for (name, _, mut vrm) in avatars() {
        let hands = [
            (Bone::LeftHand, Bone::LeftMiddleProximal, Bone::LeftLowerArm, Vec3::X),
            (Bone::RightHand, Bone::RightMiddleProximal, Bone::RightLowerArm, Vec3::NEG_X),
        ];
        for (hand, finger, elbow, out) in hands {
            let mount = Mount::grip(&vrm, hand).unwrap();
            vrm.humanoid.reset_pose();
            vrm.update(0.0);
            let place = mount.placement(&vrm);
            let at = |bone| vrm.nodes[vrm.humanoid.node(bone).unwrap()].world().w_axis.truncate();
            let (wrist, knuckle) = (at(hand), at(finger));
            let palm = (knuckle - wrist).length();
            assert!((place.translation - knuckle).length() < 0.6 * palm, "{name}");
            assert!(place.translation.y < knuckle.y, "{name}: the palm faces down in the T-pose");
            assert_near(place.rotation * Vec3::Y, Vec3::Z, 1e-4);
            assert_near(place.rotation * Vec3::Z, out, 1e-4);

            // With the forearm forward and the thumb up, the prop stands upright.
            let forward = Quat::from_rotation_arc(out, Vec3::Z);
            let thumb_up =
                Quat::from_rotation_z(if out.x > 0.0 { -1.0 } else { 1.0 } * std::f32::consts::FRAC_PI_2);
            vrm.humanoid.set_rotation(elbow, thumb_up * forward);
            vrm.update(0.0);
            let turn = mount.placement(&vrm).rotation;
            let expected = thumb_up * forward * mount.rotation;
            assert!(turn.angle_between(expected) < 1e-3, "{name}");
        }
        assert!(Mount::grip(&vrm, Bone::Head).is_none());
    }
}

#[test]
fn a_hat_sits_on_top_of_every_head() {
    for (name, gltf, mut vrm) in avatars() {
        let (low, high) = vrm.bone_box(&gltf, Bone::Head).unwrap();
        let size = high - low;
        assert!(size.min_element() > 0.1 && size.max_element() < 0.6, "{name}: {size}");
        let mount = Mount::on_head(&gltf, &vrm).unwrap();
        let mut hat = prop(json!({"nodes": [{}]})).unwrap();
        // It stays on the head when the avatar moves, turns, grows and nods.
        let turn = Quat::from_euler(EulerRot::YXZ, 1.0, 0.0, 0.0);
        let nod = Quat::from_rotation_x(0.5);
        vrm.nodes.placement =
            oxivrm::Placement { translation: Vec3::new(1.0, 2.0, 3.0), rotation: turn, scale: 1.5 };
        vrm.humanoid.set_rotation(Bone::Head, nod);
        vrm.update(0.0);
        hat.follow(&vrm, &mount);
        let (head, rotation) = vrm.humanoid.world(&vrm.nodes, Bone::Head).unwrap();
        assert!(rotation.angle_between(turn * nod) < 1e-3, "{name}: {rotation}");
        let hat = hat.nodes[0].world();
        assert_near(hat.w_axis.truncate(), head + turn * nod * mount.translation * 1.5, 1e-4);
        assert!((hat.x_axis.truncate().length() - 1.5).abs() < 1e-4, "{name}: it grows with the avatar");
    }
}

#[test]
fn picking_something_up_does_not_move_it() {
    for (name, _, mut vrm) in avatars() {
        let mut cup = prop(json!({"nodes": [{}]})).unwrap();
        cup.nodes.placement.translation = Vec3::new(0.3, 0.8, 0.4);
        cup.nodes.placement.rotation = Quat::from_rotation_y(0.7);
        vrm.nodes.placement.scale = 0.8;
        vrm.humanoid.set_rotation(Bone::RightUpperArm, Quat::from_rotation_z(1.0));
        vrm.update(0.0);
        let before = cup.nodes.placement;
        let mount = Mount::keep(&vrm, Bone::RightHand, &cup).unwrap();
        cup.follow(&vrm, &mount);
        assert_near(cup.nodes.placement.translation, before.translation, 1e-4);
        assert!(cup.nodes.placement.rotation.angle_between(before.rotation) < 1e-3, "{name}");
        vrm.humanoid.set_rotation(Bone::RightUpperArm, Quat::from_rotation_z(0.0));
        vrm.update(0.0);
        cup.follow(&vrm, &mount);
        assert!((cup.nodes.placement.translation - before.translation).length() > 0.1, "{name}");
    }
}

/// A door that opens in two seconds, a lamp on it, and a curtain with two morph targets.
fn moving_house() -> Prop {
    let turn = std::f32::consts::FRAC_1_SQRT_2;
    // Times, turns, and weights of both morph targets.
    let numbers: Vec<f32> = vec![0.0, 2.0, 0.0, 0.0, 0.0, 1.0, 0.0, turn, 0.0, turn, 0.0, 1.0, 1.0, 0.0];
    let bytes: Vec<u8> = numbers.iter().flat_map(|n| n.to_le_bytes()).collect();
    let view = |at: usize, count: usize| json!({"buffer": 0, "byteOffset": at * 4, "byteLength": count * 4});
    prop(json!({
        "nodes": [
            {"name": "house", "children": [1, 3]}, {"name": "door", "children": [2]},
            {"name": "lamp", "translation": [1, 0, 0]}, {"name": "curtain", "mesh": 0}],
        "meshes": [{"weights": [0.5, 0.5], "primitives": [{"attributes": {}, "targets": [{}, {}]}]}],
        "animations": [
            {"name": "open", "samplers": [{"input": 0, "output": 1}],
             "channels": [{"sampler": 0, "target": {"node": 1, "path": "rotation"}}]},
            {"name": "wind", "samplers": [{"input": 0, "output": 2}],
             "channels": [{"sampler": 0, "target": {"node": 3, "path": "weights"}},
                          {"sampler": 0, "target": {"path": "pointer"}}]}],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 2, "type": "SCALAR"},
            {"bufferView": 1, "componentType": 5126, "count": 2, "type": "VEC4"},
            {"bufferView": 2, "componentType": 5126, "count": 4, "type": "SCALAR"}],
        "bufferViews": [view(0, 2), view(2, 8), view(10, 4)],
        "buffers": [{"byteLength": 56, "uri": format!("data:application/octet-stream;base64,{}", STANDARD.encode(bytes))}],
    }))
    .unwrap()
}

#[test]
fn a_door_opens_and_closes_again() {
    let mut house = moving_house();
    let door = house.find_animation("open").unwrap();
    let lamp = |house: &Prop| house.nodes[2].world().w_axis.truncate();
    assert!(!house.animate(1.0), "nothing plays at first");
    house.animations[door].play(1.0, Repeat::Hold);
    assert!(house.animate(1.0));
    let half = std::f32::consts::FRAC_1_SQRT_2;
    assert_near(lamp(&house), Vec3::new(half, 0.0, -half), 1e-5);
    assert!(house.animate(5.0) && !house.animations[door].is_playing());
    assert_near(lamp(&house), Vec3::NEG_Z, 1e-5);
    assert!(!house.animate(1.0), "an open door costs nothing");
    house.animations[door].play(-1.0, Repeat::Hold);
    house.animate(0.5);
    assert_eq!(house.animations[door].time(), 1.5);
    house.animate(9.0);
    assert_near(lamp(&house), Vec3::X, 1e-5);

    // Around and around, and once.
    house.animations[door].play(1.0, Repeat::Loop);
    house.animate(5.0);
    assert_eq!(house.animations[door].time(), 1.0);
    house.animations[door].play(1.0, Repeat::Once);
    assert!(house.animate(1.0));
    assert_near(lamp(&house), Vec3::X, 1e-5);
    house.animations[door].play(1.0, Repeat::Once);
    house.animate(1.0);
    assert_near(lamp(&house), Vec3::new(half, 0.0, -half), 1e-5);
    house.animations[door].stop();
    assert!(!house.animate(1.0));
    house.animations[door].seek(f32::NAN);
    assert!(house.animate(f32::NAN));
    assert_near(lamp(&house), Vec3::X, 1e-5);
}

#[test]
fn animations_change_morph_targets_and_say_what_they_leave_out() {
    let mut house = moving_house();
    assert_eq!([0, 1, 2, 3].map(|node| house.is_animated(node)), [false, true, true, false]);
    assert_eq!((house.morph_weights(0), house.morph_weights(3)), (None, Some(&[0.5, 0.5][..])));
    house.animations[1].seek(1.5);
    house.animate(0.0);
    assert_eq!(house.morph_weights(3), Some(&[0.75, 0.25][..]));
    let [warning] = &house.warnings[..] else { panic!("{:?}", house.warnings) };
    assert!(warning.contains("wind"), "{warning}");
}
