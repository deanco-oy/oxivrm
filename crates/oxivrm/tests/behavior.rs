//! Behavior that goes beyond the specification, and robustness against broken files.

mod common;

use std::sync::Arc;

use common::*;
use oxivrm::{glam::*, *};

fn load(name: &str) -> Option<Vrm> {
    avatar(name).map(|bytes| Vrm::from_slice(&bytes).unwrap())
}

/// Shakes the head for two seconds and returns the mean and peak bend of the
/// springs, in degrees.
fn shake(vrm: &mut Vrm, fps: u32) -> (f32, f32) {
    let rest: Vec<Quat> = vrm.nodes.iter().map(|n| n.rotation).collect();
    let (mut sum, mut peak, mut count) = (0.0, 0.0f32, 0.0);
    for frame in 1..=fps * 2 {
        let angle = 0.6 * (frame as f32 / fps as f32 * 8.0).sin();
        vrm.humanoid.set_rotation(Bone::Head, Quat::from_rotation_y(angle));
        vrm.update(1.0 / fps as f32);
        for joint in vrm.springs.joints() {
            let bend = vrm.nodes[joint.node].rotation.angle_between(rest[joint.node]).to_degrees();
            (sum, peak, count) = (sum + bend, peak.max(bend), count + 1.0);
        }
    }
    (sum / count, peak)
}

#[test]
fn springs_move_alike_at_any_frame_rate() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(vrm) = load(name) else { return };
        let results = [30, 60, 144, 240].map(|fps| (fps, shake(&mut vrm.clone(), fps)));
        println!("{name}: {results:.1?}");
        let mean = results[1].1.0;
        for (fps, (m, _)) in results {
            assert!((m / mean - 1.0).abs() < 0.03, "{name} at {fps} fps: {m} instead of {mean}");
        }
    }
}

#[test]
fn springs_move_alike_at_any_size() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(vrm) = load(name) else { return };
        let (mean, peak) = shake(&mut vrm.clone(), 60);
        for scale in [0.3, 2.5] {
            let mut scaled = vrm.clone();
            scaled.nodes.placement.scale = scale;
            scaled.reset_springs();
            let (m, p) = shake(&mut scaled, 60);
            assert!(
                (m - mean).abs() < 0.2 && (p - peak).abs() < 1.0,
                "{name} x{scale}: {m} {p}, {mean} {peak}"
            );
        }
    }
}

#[test]
fn wind_bends_and_reset_straightens() {
    let Some(mut vrm) = load(SAMPLE_B) else { return };
    let node = vrm.springs.joints().iter().map(|j| j.node).max().unwrap();
    vrm.update(1.0 / 60.0);
    let calm = vrm.nodes[node].rotation;
    vrm.springs.wind = Vec3::X * 3.0;
    (0..60).for_each(|_| vrm.update(1.0 / 60.0));
    assert!(vrm.nodes[node].rotation.angle_between(calm) > 0.2);
    vrm.reset_springs();
    vrm.springs.wind = Vec3::ZERO;
    assert!(vrm.nodes[node].rotation.angle_between(calm) < 0.1);
}

#[test]
fn eyes_use_the_right_limits() {
    for name in [SAMPLE_B, SAMPLE_0X] {
        let Some(mut vrm) = load(name) else { return };
        let look = vrm.look_at.as_mut().unwrap();
        (look.up.output_scale, look.down.output_scale) = (5.0, 20.0);
        (look.outer.output_scale, look.inner.output_scale) = (12.0, 8.0);
        let mut angles = |yaw, pitch| {
            vrm.look_at.as_mut().unwrap().gaze = Gaze::Angles { yaw, pitch };
            vrm.update(1.0 / 60.0);
            let gaze = |bone| {
                let (y, x, _) = vrm.humanoid.rotation(bone).to_euler(EulerRot::YXZ);
                (y.to_degrees().round(), x.to_degrees().round())
            };
            (gaze(Bone::LeftEye), gaze(Bone::RightEye))
        };
        assert_eq!(angles(0.0, -90.0).0.1, -5.0, "{name} looking up");
        assert_eq!(angles(0.0, 90.0).0.1, 20.0, "{name} looking down");
        let (left, right) = angles(90.0, 0.0);
        assert_eq!((left.0, right.0), (12.0, 8.0), "{name} looking left");
    }
}

#[test]
fn every_avatar_faces_forward_wherever_it_stands() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(mut vrm) = load(name) else { return };
        assert!(vrm.humanoid.rest_position(Bone::LeftHand).unwrap().x > 0.3, "{name}");
        let forward = Quat::from_rotation_y(2.0);
        vrm.nodes.placement =
            Placement { translation: Vec3::new(3.0, 0.5, -2.0), rotation: forward, scale: 0.7 };
        vrm.update(0.0);
        let head = vrm.nodes[vrm.humanoid.node(Bone::Head).unwrap()].world().w_axis.truncate();
        let look = vrm.look_at.as_ref().unwrap();
        let point = head + forward * Vec3::new(1.0, 0.0, 1.0) * 100.0;
        let (yaw, pitch) = look.angles_to(point, &vrm.nodes, &vrm.humanoid);
        assert!((yaw - 45.0).abs() < 0.5 && pitch.abs() < 0.5, "{name}: {yaw} {pitch}");
    }
}

#[test]
fn binary_expressions_follow_the_specification() {
    let Some(mut vrm) = load("VRMC_vrm_expressions_isBinary_Overridden.vrm") else { return };
    let shown = |vrm: &Vrm, name| {
        let index = vrm.expressions.list().iter().position(|e| e.name == name).unwrap();
        vrm.expressions.effective_weights()[index]
    };
    vrm.expressions.set(Preset::Blink, 0.6);
    assert_eq!(shown(&vrm, "blink"), 1.0);
    vrm.expressions.set(Preset::Happy, 0.1);
    assert_eq!(shown(&vrm, "blink"), 0.0);
    let Some(mut vrm) = load("VRMC_vrm_expressions_isBinary_Overrides.vrm") else { return };
    vrm.expressions.set(Preset::Blink, 0.8);
    vrm.expressions.set(Preset::Happy, 0.5);
    assert_eq!(shown(&vrm, "blink"), 0.8);
    vrm.expressions.set(Preset::Happy, 0.6);
    assert_eq!(shown(&vrm, "blink"), 0.0);
}

#[test]
fn a_face_can_take_away_a_part_of_blinks() {
    let Some(mut vrm) = load(SAMPLE_A) else { return };
    let faces = &mut vrm.expressions;
    let angry = faces.get_mut(Preset::Angry).unwrap();
    (angry.is_binary, angry.override_blink) = (false, Override::Partly(0.3));
    faces.set(Preset::Blink, 1.0);
    for (angry, expected) in [(0.0, 1.0), (0.5, 0.85), (1.0, 0.7)] {
        faces.set(Preset::Angry, angry);
        let blink = faces.list().iter().position(|e| e.name == "blink").unwrap();
        let weight = faces.effective_weights()[blink];
        assert!((weight - expected).abs() < 1e-6, "{weight} at {angry}");
    }
}

#[test]
fn layers_crossfade_and_let_go() {
    let (Some(mut vrm), Some(motion)) = (load(SAMPLE_0X), avatar(MOTION)) else { return };
    let motion = Arc::new(Animation::from_slice(&motion).unwrap());
    let mut animator = Animator::new();
    let arms = Quat::from_rotation_z(-1.0);
    animator.set_base_rotation(Bone::RightUpperArm, arms);
    let turned = |vrm: &Vrm, bone| vrm.humanoid.rotation(bone).angle_between(Quat::IDENTITY);

    let only = Play { fade: 0.0, mask: Mask::RIGHT_ARM, ..Play::default() };
    animator.play(1, motion.clone(), only);
    animator.update(0.5, &mut vrm);
    assert_eq!(turned(&vrm, Bone::LeftUpperLeg) + turned(&vrm, Bone::LeftUpperArm), 0.0);
    let full = vrm.humanoid.rotation(Bone::RightUpperArm);
    assert!(full.angle_between(Quat::IDENTITY) > 0.1);

    // Fading into the same moment of the same animation must not change the pose.
    animator.set_speed(1, 0.0);
    animator.play(1, motion.clone(), Play { fade: 1.0, speed: 0.0, ..Play::default() });
    animator.seek(1, 0.5);
    for _ in 0..12 {
        animator.update(0.1, &mut vrm);
        assert!(vrm.humanoid.rotation(Bone::RightUpperArm).angle_between(full) < 2e-3);
    }
    // This motion does not move the left arm, so that stays where it was put.
    vrm.humanoid.set_rotation(Bone::LeftUpperArm, arms);

    animator.stop(1, 0.5);
    for _ in 0..6 {
        animator.update(0.1, &mut vrm);
    }
    animator.update(0.1, &mut vrm);
    assert_eq!(animator.time(1), None);
    for bone in [Bone::RightUpperArm, Bone::LeftUpperArm] {
        assert!(vrm.humanoid.rotation(bone).angle_between(arms) < 1e-3);
    }

    animator.play(0, motion.clone(), Play { repeat: Repeat::Once, ..Play::default() });
    animator.update(motion.duration, &mut vrm);
    for _ in 0..4 {
        animator.update(0.1, &mut vrm);
    }
    assert_eq!(animator.time(0), None);
}

/// Damages files in many ways. Loading may fail, but must not panic, and what
/// loads must also run.
#[test]
fn broken_files_do_not_panic() {
    let small = "VRMC_vrm_expressions_isBinary_Overrides.vrm";
    let mut random = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move |below: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % below as u64) as usize
    };
    for (name, rounds) in [(small, 1500), (MOTION, 1500), (SAMPLE_0X, 60), (SAMPLE_B, 60)] {
        let Some(original) = avatar(name) else { return };
        let json = u32::from_le_bytes(original[12..16].try_into().unwrap()) as usize;
        let mut loaded = 0;
        for round in 0..rounds {
            let mut bytes = original.clone();
            for _ in 0..1 + round % 8 {
                // Digits are swapped for others, so that much of it stays valid JSON.
                let at = 20 + next(json);
                match bytes[at] {
                    b'0'..=b'9' => bytes[at] = b'0' + next(10) as u8,
                    _ if round % 3 == 0 => bytes[at] = next(256) as u8,
                    _ => {}
                }
            }
            if round % 50 == 0 {
                bytes.truncate(next(original.len()));
            }
            if let Ok(mut vrm) = Vrm::from_slice(&bytes) {
                loaded += 1;
                vrm.look_at_point(Vec3::ONE);
                vrm.expressions.set(Preset::Happy, 1.0);
                (0..3).for_each(|_| vrm.update(1.0 / 60.0));
            }
            if let Ok(motion) = Animation::from_slice(&bytes) {
                loaded += 1;
                let _ = motion;
            }
        }
        println!("{name}: {loaded} of {rounds} damaged files still loaded");
        assert!(loaded > 0);
    }
}

#[test]
fn an_app_can_change_every_color_and_expressions_work_on_top() {
    let Some(mut vrm) = load(SAMPLE_A) else { return };
    let i = vrm.materials.iter().position(|m| m.mtoon.is_some()).unwrap();
    for (kind, base) in [
        (ColorKind::Color, 0.1),
        (ColorKind::Emission, 0.2),
        (ColorKind::Shade, 0.3),
        (ColorKind::Matcap, 0.4),
        (ColorKind::Rim, 0.5),
        (ColorKind::Outline, 0.6),
    ] {
        let shown = |vrm: &Vrm| {
            let state = vrm.expressions.materials()[i];
            match kind {
                ColorKind::Color => state.color[0],
                ColorKind::Emission => state.emission[0],
                ColorKind::Shade => state.shade[0],
                ColorKind::Matcap => state.matcap[0],
                ColorKind::Rim => state.rim[0],
                ColorKind::Outline => state.outline[0],
            }
        };
        let paint = |vrm: &mut Vrm, value: f32| {
            let material = &mut vrm.materials[i];
            let toon = material.mtoon.as_mut().unwrap();
            match kind {
                ColorKind::Color => material.color[0] = value,
                ColorKind::Emission => material.emission[0] = value,
                ColorKind::Shade => toon.shade_color[0] = value,
                ColorKind::Matcap => toon.matcap_color[0] = value,
                ColorKind::Rim => toon.rim_color[0] = value,
                ColorKind::Outline => toon.outline_color[0] = value,
            }
        };
        let near = |vrm: &Vrm, expected: f32| {
            assert!((shown(vrm) - expected).abs() < 1e-6, "{kind:?}: {} is not {expected}", shown(vrm));
        };
        let bind = ColorBind { material: i, kind, target: [1.0; 4] };
        let happy = vrm.expressions.get_mut(Preset::Happy).unwrap();
        (happy.is_binary, happy.colors) = (false, vec![bind]);

        paint(&mut vrm, base);
        vrm.update(0.0);
        near(&vrm, base);
        vrm.expressions.set(Preset::Happy, 0.5);
        vrm.update(0.0);
        near(&vrm, (base + 1.0) / 2.0);
        // Also in the middle of an expression.
        paint(&mut vrm, base * 1.5);
        vrm.update(0.0);
        near(&vrm, (base * 1.5 + 1.0) / 2.0);
        vrm.expressions.set(Preset::Happy, 0.0);
        vrm.update(0.0);
        near(&vrm, base * 1.5);
    }
    // Fewer materials than the expressions know do no harm.
    vrm.expressions.set(Preset::Happy, 1.0);
    vrm.materials.clear();
    vrm.update(0.0);
    assert!(vrm.expressions.materials().is_empty());
}
