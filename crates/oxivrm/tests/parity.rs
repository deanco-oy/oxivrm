//! Replays motions that were recorded from another VRM implementation and
//! compares every node.

mod common;

use std::sync::Arc;

use common::*;
use oxivrm::{Animation, Animator, Bone, Expression, Play, SpecVersion, Vrm, glam::*};
use serde_json::Value;

fn golden(name: &str) -> Value {
    let path = format!("{}/tests/recordings/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// Largest distance between the two poses, in meters, over the ends of 10 cm
/// long axes at every node. Covers position and rotation.
fn difference(vrm: &Vrm, expected: &Value) -> (f32, usize) {
    let expected = expected.as_array().unwrap();
    assert_eq!(expected.len(), vrm.nodes.len());
    let nodes = expected.iter().zip(vrm.nodes.iter()).enumerate().map(|(i, (expected, node))| {
        let numbers: Vec<f32> =
            expected.as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect();
        let expected = Mat4::from_cols_slice(&numbers);
        let points = [Vec3::ZERO, Vec3::X * 0.1, Vec3::Y * 0.1, Vec3::Z * 0.1];
        let gaps = points.map(|p| expected.transform_point3(p).distance(node.world().transform_point3(p)));
        (gaps.into_iter().fold(0.0, f32::max), i)
    });
    // These bones of sample A end 0.0002 mm from where they start, so the recording
    // turns them in a random direction. oxivrm keeps them still.
    let still = ["hair_F.001", "hair_F_end", "hair_G.001", "hair_G_end"];
    let nodes = nodes.filter(|(_, i)| !vrm.nodes[*i].name.as_deref().is_some_and(|n| still.contains(&n)));
    nodes.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap()
}

fn check(vrm: &Vrm, expected: &Value, tolerance: f32, what: &str) {
    let (gap, node) = difference(vrm, expected);
    println!("{what}: {:.3} mm at node {node} {:?}", gap * 1000.0, vrm.nodes[node].name);
    assert!(gap < tolerance, "{what}: node {node} {:?} is {gap} m off", vrm.nodes[node].name);
}

fn replay(file: &str, recording: &str) {
    let Some(bytes) = avatar(file) else { return };
    let golden = golden(recording);
    let mut vrm = Vrm::from_slice(&bytes).unwrap();
    assert_eq!(vrm.warnings, Vec::<String>::new());
    check(&vrm, &golden["rest"], 1e-5, "rest");

    let rest = vrm.humanoid.rest_position(Bone::Hips).unwrap();
    vrm.look_at_point(Vec3::new(0.7, 1.9, 1.2));
    vrm.expressions.set("happy", 0.4);
    vrm.expressions.set("aa", 0.8);
    vrm.expressions.set("blink", 0.5);
    for frame in 1..=90 {
        let s = frame as f32 / 60.0;
        let mut turn = |bone, x, y, z| {
            vrm.humanoid.set_rotation(bone, Quat::from_euler(EulerRot::XYZ, x, y, z));
        };
        turn(Bone::Head, 0.3 * (s * 6.0).sin(), 0.5 * (s * 5.0).sin(), 0.0);
        turn(Bone::LeftUpperArm, 0.6 * s, 0.0, -1.0);
        turn(Bone::LeftLowerArm, 0.9 * s, 0.4, 0.0);
        turn(Bone::Hips, 0.0, 0.4 * s, 0.0);
        turn(Bone::LeftUpperLeg, -0.5, 0.0, 0.1);
        vrm.humanoid.set_hips_position(rest + Vec3::new(0.2 * (s * 4.0).sin(), 0.05, 0.0));
        vrm.update(1.0 / 60.0);
        if frame == 1 {
            check(&vrm, &golden["f1"], 1e-3, "frame 1");
        }
    }
    check(&vrm, &golden["f90"], 1e-3, "frame 90");
    for (node, expected) in golden["morphs"].as_object().unwrap() {
        let weights = vrm.expressions.morph_weights(node.parse().unwrap());
        let expected: Vec<f32> =
            expected.as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect();
        assert_eq!(weights.len(), expected.len());
        for (i, (a, b)) in weights.iter().zip(&expected).enumerate() {
            assert!((a - b).abs() < 1e-3, "node {node} morph {i}: {a} instead of {b}");
        }
    }
}

#[test]
fn sample_a() {
    replay(SAMPLE_A, "sample_a");
}

#[test]
fn sample_b() {
    replay(SAMPLE_B, "sample_b");
}

#[test]
fn sample_0x() {
    replay(SAMPLE_0X, "sample_0x");
}

#[test]
fn animation() {
    for (file, recording) in [(SAMPLE_B, "sample_b_vrma"), (SAMPLE_0X, "sample_0x_vrma")] {
        let (Some(bytes), Some(motion)) = (avatar(file), avatar(MOTION)) else { return };
        let golden = golden(recording);
        let mut vrm = Vrm::from_slice(&bytes).unwrap();
        let motion = Animation::from_slice(&motion).unwrap();
        assert!((motion.duration - golden["duration"].as_f64().unwrap() as f32).abs() < 1e-5);
        vrm.springs.enabled = false;
        let mut animator = Animator::new();
        animator.play(0, Arc::new(motion), Play { fade: 0.0, ..Play::default() });
        animator.update(0.5, &mut vrm);
        vrm.humanoid.set_rotation(Bone::LeftEye, Quat::IDENTITY);
        vrm.look_at = None;
        // The recording has no constraints applied.
        vrm.constraints.list_mut().for_each(|(_, weight)| *weight = 0.0);
        vrm.update(0.0);
        check(&vrm, &golden["vrma"], 1e-3, recording);
    }
}

/// Sample 0x is sample B in the older format, so both have to come out the same.
#[test]
fn formats_mean_the_same() {
    let (Some(old), Some(new)) = (avatar(SAMPLE_0X), avatar(SAMPLE_B)) else { return };
    let [old, new] = [old, new].map(|bytes| Vrm::from_slice(&bytes).unwrap());
    assert_eq!((old.version, new.version), (SpecVersion::V0, SpecVersion::V1));
    assert_eq!(old.materials.len(), new.materials.len());
    for (old, new) in old.materials.iter().zip(&new.materials) {
        let (mut old, new) = (old.clone(), new.clone());
        let (toon, expected) = (old.mtoon.as_mut().unwrap(), new.mtoon.as_ref().unwrap());
        // These are stored in another way, and change by a rounding error.
        for (a, b) in [
            (&mut toon.shading_shift, expected.shading_shift),
            (&mut toon.shading_toony, expected.shading_toony),
        ] {
            assert!((*a - b).abs() < 1e-5, "{}: {a} instead of {b}", new.name);
            *a = b;
        }
        // Only a hint for programs that don't know the toon shader.
        old.unlit = new.unlit;
        assert_eq!(old, new);
    }
    for (old, new) in old.expressions.list().iter().zip(new.expressions.list()) {
        assert_eq!((old.preset, old.is_binary), (new.preset, new.is_binary));
        let morphs =
            |face: &Expression| face.morphs.iter().map(|m| (m.node, m.index, m.weight)).collect::<Vec<_>>();
        assert_eq!(morphs(old), morphs(new), "{}", new.name);
    }
    let [old, new] = [old, new].map(|vrm| {
        let look_at = vrm.look_at.unwrap();
        let eyes = vrm.nodes[vrm.humanoid.node(Bone::Head).unwrap()].world();
        let ranges = [look_at.inner, look_at.outer, look_at.down, look_at.up];
        (eyes.transform_point3(look_at.offset_from_head), look_at.kind, ranges, vrm.first_person)
    });
    assert!(old.0.distance(new.0) < 1e-5, "the eyes are at {} instead of {}", old.0, new.0);
    assert_eq!((old.1, old.2, old.3), (new.1, new.2, new.3));
}
