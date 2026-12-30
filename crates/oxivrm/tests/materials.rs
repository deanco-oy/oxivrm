//! Material settings, read from small made-up avatars.

use oxivrm::{Gltf, MToon, Vrm};
use serde_json::{Value, json};

fn load(json: Value) -> Vrm {
    Vrm::from_gltf(&Gltf::from_slice(json.to_string().as_bytes()).unwrap()).unwrap()
}

/// The MToon settings of a VRM 0.x material with these numbers.
fn old_mtoon(numbers: Value) -> MToon {
    let material = json!({"shader": "VRM/MToon", "floatProperties": numbers});
    let vrm = load(json!({"materials": [{}], "extensions": {"VRM": {"materialProperties": [material]}}}));
    vrm.materials[0].mtoon.clone().unwrap()
}

#[test]
fn old_outlines_keep_their_width() {
    // Centimeters in the world, but percent of half the height of the screen.
    let width = |mode: u32| old_mtoon(json!({"_OutlineWidthMode": mode, "_OutlineWidth": 0.5})).outline_width;
    assert!((width(1) - 0.005).abs() < 1e-7, "{}", width(1));
    assert!((width(2) - 0.0025).abs() < 1e-7, "{}", width(2));
}

#[test]
fn old_glows_are_already_linear() {
    let glow = |color: Value| {
        json!({"materials": [{"name": "eye"}], "extensions": {"VRM": {
        "materialProperties": [{"shader": "VRM/MToon", "vectorProperties": {"_EmissionColor": color, "_Color": color}}],
        "blendShapeMaster": {"blendShapeGroups": [{"name": "glow", "presetName": "joy", "materialValues": [
            {"materialName": "eye", "propertyName": "_EmissionColor", "targetValue": [0.25, 3, 0, 1]}]}]}}}})
    };
    let mut vrm = load(glow(json!([0.5, 2, 0, 1])));
    assert_eq!(vrm.materials[0].emission, [0.5, 2.0, 0.0]);
    assert!((vrm.materials[0].color[0] - 0.214).abs() < 1e-3, "other colors are sRGB");
    vrm.expressions.set("happy", 1.0);
    vrm.update(0.0);
    assert_eq!(vrm.expressions.materials()[0].emission, [0.25, 3.0, 0.0]);
}

#[test]
fn old_textures_turn_at_their_speed() {
    // Full turns per second in VRM 0.x, radians per second in 1.0.
    let speed = old_mtoon(json!({"_UvAnimRotation": 0.25})).uv_rotation_speed;
    assert!((speed - std::f32::consts::FRAC_PI_2).abs() < 1e-6, "{speed}");
}

#[test]
fn expressions_keep_the_strength_of_a_glow() {
    let mut vrm = load(json!({
        "materials": [{"emissiveFactor": [1, 1, 1],
            "extensions": {"KHR_materials_emissive_strength": {"emissiveStrength": 4}}}],
        "extensions": {"VRMC_vrm": {"specVersion": "1.0", "expressions": {"custom": {"red": {
            "materialColorBinds": [{"material": 0, "type": "emissionColor", "targetValue": [1, 0, 0, 1]}]}}}}}}));
    assert_eq!(vrm.expressions.materials()[0].emission, [4.0; 3]);
    vrm.expressions.set("red", 1.0);
    vrm.update(0.0);
    assert_eq!(vrm.expressions.materials()[0].emission, [4.0, 0.0, 0.0]);
}

#[test]
fn packed_avatars_say_what_is_missing() {
    let vrm = load(json!({
        "meshes": [{"primitives": [{"attributes": {}, "extensions": {"KHR_draco_mesh_compression": {}}}]}],
        "extensions": {"VRMC_vrm": {"specVersion": "1.0"}}}));
    assert!(vrm.warnings.iter().any(|w| w.contains("Draco")), "{:?}", vrm.warnings);
}

#[test]
fn renderers_find_images_that_the_file_lists_apart() {
    for name in ["KHR_texture_basisu", "EXT_texture_webp"] {
        let image = json!({"extensions": {name: {"source": 3}}});
        let both = json!({"source": 1, "extensions": {name: {"source": 3}}});
        let file = json!({"textures": [image, both]}).to_string();
        let gltf = oxivrm::Gltf::from_slice(file.as_bytes()).unwrap();
        assert_eq!([0, 1].map(|i| gltf.json.textures[i].source), [Some(3), Some(1)], "{name}");
    }
}
