//! Controls over spring bones, and what they do in motion.

mod common;

use common::*;
use oxivrm::{glam::*, *};
use serde_json::{Value, json};

const FRAME: f32 = 1.0 / 60.0;

fn load(name: &str) -> Option<Vrm> {
    let mut vrm = Vrm::from_slice(&avatar(name)?).unwrap();
    vrm.settle_springs();
    Some(vrm)
}

fn run(vrm: &mut Vrm, seconds: f32, fps: u32) {
    (0..(seconds * fps as f32).round() as u32).for_each(|_| vrm.update(1.0 / fps as f32));
}

/// Local rotations of all joints, which do not depend on where the avatar is.
fn bends(vrm: &Vrm) -> Vec<Quat> {
    vrm.springs.joints().iter().map(|j| vrm.nodes[j.node].rotation).collect()
}

/// Largest difference in degrees.
fn difference(a: &[Quat], b: &[Quat]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a.angle_between(*b).to_degrees()).fold(0.0, f32::max)
}

fn mean_difference(a: &[Quat], b: &[Quat]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a.angle_between(*b).to_degrees()).sum::<f32>() / a.len() as f32
}

fn end(vrm: &Vrm, joint: usize) -> Vec3 {
    let node = vrm.springs.joints()[joint].node;
    let child = vrm.nodes[node].children()[0];
    vrm.nodes[child].world().w_axis.truncate()
}

#[test]
fn a_jump_keeps_the_shape() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(mut vrm) = load(name) else { return };
        let calm = bends(&vrm);
        vrm.nodes.placement.translation = Vec3::new(40.0, 0.0, -3.0);
        vrm.nodes.placement.rotation = Quat::from_rotation_y(2.0);
        let mut worst = 0.0f32;
        for _ in 0..60 {
            vrm.update(FRAME);
            worst = worst.max(difference(&bends(&vrm), &calm));
        }
        // Gravity is the same in every direction around Y, so nothing should move.
        assert!(worst < 1.0, "{name}: {worst}");
    }
}

#[test]
fn a_new_size_does_not_shake_the_hair() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(mut vrm) = load(name) else { return };
        let calm = bends(&vrm);
        for frame in 1..=60 {
            vrm.nodes.placement.scale = 1.0 + frame as f32 / 40.0;
            vrm.update(FRAME);
            let change = difference(&bends(&vrm), &calm);
            assert!(change < 1.0, "{name} in frame {frame}: {change}");
        }
    }
}

#[test]
fn a_speed_limit_calms_a_fast_drag() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(vrm) = load(name) else { return };
        let calm = bends(&vrm);
        let swing = |max_speed: f32, influence: f32| {
            let mut vrm = vrm.clone();
            (vrm.springs.max_speed, vrm.springs.influence) = (max_speed, influence);
            let mut worst = 0.0f32;
            for frame in 1..=60 {
                vrm.nodes.placement.translation.x = (frame as f32 / 15.0).min(1.0) * 2.0;
                vrm.update(FRAME);
                worst = worst.max(mean_difference(&bends(&vrm), &calm));
            }
            worst
        };
        let (free, limited, none) = (swing(f32::INFINITY, 1.0), swing(1.0, 1.0), swing(f32::INFINITY, 0.0));
        println!("{name}: mean swing {free:.0} deg, limited {limited:.0}, without influence {none:.2}");
        assert!(limited < free * 0.75 && none < 0.5, "{name}: {free} {limited} {none}");
    }
}

#[test]
fn pushes_and_gusts_are_the_same_at_any_frame_rate() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(vrm) = load(name) else { return };
        let head = vrm.nodes[vrm.humanoid.node(Bone::Head).unwrap()].world().w_axis.truncate();
        let calm = bends(&vrm);
        let after = |fps: u32, gusts: bool| {
            let mut vrm = vrm.clone();
            match gusts {
                true => (vrm.springs.wind, vrm.springs.gusts) = (Vec3::X * 0.1, 0.8),
                false => vrm.springs.push(head, 1.0, Vec3::new(2.0, 0.0, 1.0)),
            }
            run(&mut vrm, if gusts { 1.5 } else { 0.1 }, fps);
            bends(&vrm)
        };
        for gusts in [false, true] {
            let expected = after(60, gusts);
            let moved = mean_difference(&expected, &calm);
            assert!(moved > 0.3, "{name}: {moved}");
            for fps in [30, 120, 240] {
                let gap = mean_difference(&after(fps, gusts), &expected);
                println!("{name}, gusts {gusts}, {fps} fps: moved {moved:.1} deg, off by {gap:.2}");
                assert!(gap < 0.15 * moved + 0.1, "{name}, gusts {gusts}, {fps} fps: {gap} of {moved}");
            }
        }
    }
}

#[test]
fn springs_sleep_and_wake() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(mut vrm) = load(name) else { return };
        run(&mut vrm, 5.0, 60);
        assert!(vrm.springs.is_asleep(), "{name}");
        let calm = bends(&vrm);
        let mut poked = vrm.clone();
        let point = end(&poked, 0);
        poked.springs.push(point, 0.5, Vec3::X * 2.0);
        poked.update(FRAME);
        assert!(!poked.springs.is_asleep() && difference(&bends(&poked), &calm) > 0.1, "{name}: push");
        let mut softer = vrm.clone();
        softer.springs.settings_mut().for_each(|s| s.gravity_power += 0.5);
        run(&mut softer, 0.5, 60);
        assert!(difference(&bends(&softer), &calm) > 0.1, "{name}: settings");
        vrm.humanoid.set_rotation(Bone::Head, Quat::from_rotation_x(0.3));
        vrm.update(FRAME);
        assert!(!vrm.springs.is_asleep(), "{name}: head");
    }
}

#[test]
fn a_pause_holds_and_resumes_without_a_jump() {
    let Some(mut vrm) = load(SAMPLE_B) else { return };
    vrm.springs.wind = Vec3::X * 0.5;
    run(&mut vrm, 0.3, 60);
    vrm.springs.enabled = false;
    let held = bends(&vrm);
    vrm.nodes.placement.translation.x = 0.8;
    run(&mut vrm, 1.0, 60);
    assert!(difference(&bends(&vrm), &held) < 0.1);
    vrm.springs.enabled = true;
    vrm.update(FRAME);
    let change = difference(&bends(&vrm), &held);
    assert!(change < 15.0, "{change}");
}

#[test]
fn a_grabbed_joint_reaches_and_swings_back() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(mut vrm) = load(name) else { return };
        vrm.springs.settings_mut().for_each(|s| (s.hit_radius, s.limit) = (0.0, None));
        vrm.springs.colliders.clear();
        run(&mut vrm, 5.0, 60);
        let calm = bends(&vrm);
        // The joint with the most joints above it.
        let above = |node: usize| {
            let up = std::iter::successors(vrm.nodes[node].parent(), |n| vrm.nodes[*n].parent());
            up.filter(|n| vrm.springs.joints().iter().any(|j| j.node == *n)).count()
        };
        let joints = vrm.springs.joints().iter().enumerate();
        let has_child = joints.filter(|(_, j)| !vrm.nodes[j.node].children().is_empty());
        let (joint, depth) = has_child.map(|(i, j)| (i, above(j.node))).max_by_key(|x| x.1).unwrap();
        let start = end(&vrm, joint);
        assert_eq!(vrm.springs.nearest_joint(&vrm.nodes, start).unwrap().0, joint, "{name}");
        let other = vrm.springs.nearest_joint_among(&vrm.nodes, start, |other| other != joint);
        assert!(other.is_some_and(|(other, _)| other != joint), "{name}");
        assert_eq!(vrm.springs.nearest_joint_among(&vrm.nodes, start, |_| false), None, "{name}");
        let mut top = vrm.springs.joints()[joint].node;
        for _ in 0..depth {
            top = vrm.nodes[top].parent().unwrap();
        }
        // Toward the top of the chain and to the side is always in reach.
        let anchor = vrm.nodes[top].world().w_axis.truncate();
        let point = anchor + (start - anchor) * 0.7 + (start - anchor).any_orthogonal_vector() * 0.3;
        for i in 1..=30 {
            vrm.springs.grab(joint, start.lerp(point, i as f32 / 30.0));
            vrm.update(FRAME);
        }
        run(&mut vrm, 0.2, 60);
        let gap = end(&vrm, joint).distance(point);
        println!("{name}: {depth} joints above, {:.1} mm from the point", gap * 1000.0);
        assert!(gap < 0.003, "{name}: {gap}");
        vrm.springs.release(joint);
        run(&mut vrm, 5.0, 60);
        let left = difference(&bends(&vrm), &calm);
        assert!(left < 1.0, "{name}: {left}");
    }
}

#[test]
fn joints_blend_with_an_animated_pose() {
    let Some(mut vrm) = load(SAMPLE_0X) else { return };
    let calm = bends(&vrm);
    let poses: Vec<Quat> = calm.iter().map(|q| *q * Quat::from_rotation_x(0.2)).collect();
    let show = |vrm: &mut Vrm, weight: f32| {
        for (settings, pose) in vrm.springs.settings_mut().zip(&poses) {
            (settings.pose, settings.weight) = (Some(*pose), weight);
        }
        vrm.humanoid.set_rotation(Bone::Head, Quat::from_rotation_y(0.5));
        run(vrm, 0.1, 60);
        difference(&bends(vrm), &poses)
    };
    assert!(show(&mut vrm, 0.0) < 0.1);
    let half = show(&mut vrm.clone(), 0.5);
    let full = show(&mut vrm, 1.0);
    assert!(half > 0.5 && full > half, "{half} {full}");
}

#[test]
fn obstacles_keep_joints_out() {
    for name in [SAMPLE_B, SAMPLE_0X] {
        let Some(mut vrm) = load(name) else { return };
        vrm.springs.settings_mut().for_each(|s| s.limit = None);
        let mut joints = vrm.springs.joints().iter().enumerate();
        let joint = joints.rfind(|(_, j)| !vrm.nodes[j.node].children().is_empty()).unwrap().0;
        let start = end(&vrm, joint);
        let radius = vrm.springs.joints()[joint].settings.hit_radius;
        let from = start + Vec3::Z * 0.3;
        for i in 1..=60 {
            let offset = from.lerp(start + Vec3::Z * 0.02, i as f32 / 60.0);
            vrm.springs.obstacles = vec![Shape::Sphere { offset, radius: 0.03, inside: false }];
            vrm.update(FRAME);
        }
        let gap = end(&vrm, joint).distance(start + Vec3::Z * 0.02) - 0.03 - radius;
        println!("{name}: gap {:.2} mm", gap * 1000.0);
        assert!(gap > -0.002, "{name}: {gap}");
        assert!(end(&vrm, joint).distance(start) > 0.005, "{name}");
    }
}

#[test]
fn whole_bones_leave_the_rest_pose_alone() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(mut vrm) = load(name) else { return };
        vrm.springs.settings_mut().for_each(|s| s.gravity_power = 0.0);
        let mut whole = vrm.clone();
        whole.springs.whole_bones = true;
        run(&mut vrm, 3.0, 60);
        run(&mut whole, 3.0, 60);
        let change = difference(&bends(&vrm), &bends(&whole));
        println!("{name}: {change:.2} deg");
        assert!(change < 1.0, "{name}: {change}");
    }
}

/// Changes the JSON of a GLB file.
fn edit(name: &str, change: impl Fn(&mut Value)) -> Option<Vrm> {
    let bytes = avatar(name)?;
    let length = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let mut value: Value = serde_json::from_slice(&bytes[20..20 + length]).unwrap();
    change(&mut value);
    let mut text = serde_json::to_vec(&value).unwrap();
    text.resize(text.len().next_multiple_of(4), b' ');
    let rest = &bytes[20 + length..];
    let mut out = b"glTF\x02\0\0\0".to_vec();
    out.extend(((20 + text.len() + rest.len()) as u32).to_le_bytes());
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(text);
    out.extend(rest);
    Some(Vrm::from_slice(&out).unwrap())
}

fn follow(source: usize) -> Value {
    json!({ "VRMC_node_constraint": {
        "specVersion": "1.0", "constraint": { "rotation": { "source": source, "weight": 1.0 } }
    }})
}

#[test]
fn a_constraint_on_a_swinging_node_is_not_late() {
    let Some(vrm) = load(SAMPLE_B) else { return };
    let source = vrm.springs.joints()[0].node;
    let follower = vrm.humanoid.node(Bone::LeftToes).unwrap();
    let mut vrm = edit(SAMPLE_B, |json| json["nodes"][follower]["extensions"] = follow(source)).unwrap();
    vrm.humanoid.apply_pose = false;
    assert_eq!(vrm.warnings, Vec::<String>::new());
    let turned = |vrm: &Vrm, node: usize, rest: Quat| rest.inverse() * vrm.nodes[node].rotation;
    let rest = [source, follower].map(|n| vrm.nodes[n].rotation);
    vrm.springs.wind = Vec3::new(1.0, 0.0, 1.0);
    for frame in 0..20 {
        vrm.update(1.0 / 30.0);
        let (a, b) = (turned(&vrm, source, rest[0]), turned(&vrm, follower, rest[1]));
        assert!(a.angle_between(b) < 2e-3, "frame {frame}");
    }
    assert!(turned(&vrm, source, rest[0]).angle_between(Quat::IDENTITY) > 0.05);
}

#[test]
fn a_loop_of_constraints_warns_once_and_still_moves() {
    let Some(vrm) = load(SAMPLE_B) else { return };
    let toes = [Bone::LeftToes, Bone::RightToes].map(|b| vrm.humanoid.node(b).unwrap());
    let looped = edit(SAMPLE_B, |json| {
        json["nodes"][toes[0]]["extensions"] = follow(toes[1]);
        json["nodes"][toes[1]]["extensions"] = follow(toes[0]);
    });
    let mut vrm = looped.unwrap();
    assert_eq!(vrm.warnings.len(), 1, "{:?}", vrm.warnings);
    vrm.springs.wind = Vec3::X;
    let before = bends(&vrm);
    run(&mut vrm, 0.5, 60);
    assert!(difference(&bends(&vrm), &before) > 1.0);
}

#[test]
fn bad_input_does_no_lasting_harm() {
    let Some(mut vrm) = load(SAMPLE_B) else { return };
    let calm = bends(&vrm);
    vrm.update(f32::NAN);
    vrm.update(f32::INFINITY);
    vrm.update(-1.0);
    // Obstacles centered exactly on the ends of bones.
    for joint in 0..vrm.springs.joints().len() {
        if let Some(child) = vrm.nodes[vrm.springs.joints()[joint].node].children().first() {
            let offset = vrm.nodes[*child].world().w_axis.truncate();
            vrm.springs.obstacles.push(Shape::Sphere { offset, radius: 0.01, inside: false });
        }
    }
    vrm.springs.push(Vec3::NAN, 1.0, Vec3::X);
    vrm.springs.grab(9999, Vec3::ZERO);
    vrm.springs.grab(0, Vec3::splat(1e30));
    run(&mut vrm, 0.2, 60);
    vrm.springs.release(0);
    assert!(bends(&vrm).iter().all(|q| q.is_finite()));
    vrm.springs.obstacles.clear();
    vrm.settle_springs();
    assert!(difference(&bends(&vrm), &calm) < 0.5);
}

/// How far joints point above where they would hang in the same pose, in degrees
/// and averaged over the joints.
fn lift(vrm: &Vrm) -> f32 {
    let mut still = vrm.clone();
    still.settle_springs();
    let height = |vrm: &Vrm, joint: usize| {
        let head = vrm.nodes[vrm.springs.joints()[joint].node].world().w_axis.truncate();
        (end(vrm, joint) - head).normalize_or_zero().y.clamp(-1.0, 1.0).asin().to_degrees()
    };
    let joints: Vec<_> = (0..vrm.springs.joints().len())
        .filter(|i| !vrm.nodes[vrm.springs.joints()[*i].node].children().is_empty())
        .collect();
    joints.iter().map(|i| (height(vrm, *i) - height(&still, *i)).max(0.0)).sum::<f32>() / joints.len() as f32
}

fn bow(seconds: f32) -> std::sync::Arc<Animation> {
    let keys = |angles: [f32; 3]| vec![angles, angles];
    let bones = vec![("spine", keys([50.0, 0.0, 0.0])), ("head", keys([20.0, 40.0, 0.0]))];
    Motion { bones, hips: vec![[0.0, 0.6, 0.0]; 2], seconds, ..Default::default() }.load()
}

#[test]
fn a_quick_fade_does_not_throw_the_hair_up() {
    for (name, less) in [(SAMPLE_B, 0.3), (SAMPLE_0X, 0.3), (SAMPLE_A, 0.6)] {
        let Some(vrm) = load(name) else { return };
        let worst = |max_fade_speed: f32, fps: u32| {
            let (mut vrm, mut animator) = (vrm.clone(), Animator::new());
            vrm.springs.max_fade_speed = max_fade_speed;
            let stand = Motion {
                bones: vec![("spine", vec![[0.0; 3]; 2])],
                hips: vec![[0.0, 1.0, 0.0]; 2],
                seconds: 1.0,
                ..Default::default()
            };
            animator.play(0, stand.load(), Play { fade: 0.0, ..Play::default() });
            let mut worst = 0.0f32;
            for frame in 0..fps * 3 / 2 {
                if frame == fps / 2 {
                    animator.play(0, bow(1.0), Play::default());
                }
                animator.update(1.0 / fps as f32, &mut vrm);
                vrm.update(1.0 / fps as f32);
                worst = worst.max(lift(&vrm));
            }
            worst
        };
        let (standard, calm) = (worst(f32::INFINITY, 60), worst(0.5, 60));
        assert!(calm < standard * less, "{name}: {calm} instead of {standard}");
        for fps in [30, 144] {
            let other = worst(0.5, fps);
            assert!((other - calm).abs() < 2.0, "{name}: {other} at {fps} fps, {calm} at 60");
        }
    }
}

#[test]
fn a_limit_on_the_body_calms_a_shaken_head() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(vrm) = load(name) else { return };
        let calm = bends(&vrm);
        let swing = |max_body_speed: f32| {
            let mut vrm = vrm.clone();
            vrm.springs.max_body_speed = max_body_speed;
            let mut sum = 0.0;
            for frame in 0..60 {
                let turn = 0.8 * (frame as f32 * FRAME * 20.0).sin();
                vrm.humanoid.set_rotation(Bone::Head, Quat::from_rotation_y(turn));
                vrm.update(FRAME);
                sum += mean_difference(&bends(&vrm), &calm);
            }
            sum
        };
        let (free, slow, stuck) = (swing(f32::INFINITY), swing(0.3), swing(0.0));
        assert!(slow < free * 0.8 && stuck < slow, "{name}: {free} {slow} {stuck}");
    }
}

/// The limit belongs to the fade, so hair must swing freely as soon as it is over.
#[test]
fn hair_swings_freely_after_a_fade() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(vrm) = load(name) else { return };
        let shake = Motion {
            bones: vec![("head", [[0.0, -40.0, 0.0], [0.0, 40.0, 0.0]].repeat(8))],
            seconds: 2.0,
            ..Default::default()
        }
        .load();
        let run = |max_fade_speed: f32| {
            let (mut vrm, mut animator) = (vrm.clone(), Animator::new());
            vrm.springs.max_fade_speed = max_fade_speed;
            animator.play(0, bow(1.0), Play { fade: 0.0, ..Play::default() });
            animator.update(FRAME, &mut vrm);
            vrm.settle_springs();
            animator.play(0, shake.clone(), Play::default());
            let mut after = Vec::new();
            for frame in 0..90 {
                animator.update(FRAME, &mut vrm);
                vrm.update(FRAME);
                if frame >= 75 {
                    after.push(bends(&vrm));
                }
            }
            after
        };
        let (limited, free) = (run(0.0), run(f32::INFINITY));
        let gap = limited.iter().zip(&free).map(|(a, b)| mean_difference(a, b)).fold(0.0, f32::max);
        assert!(gap < 5.0, "{name}: {gap}");
    }
}

/// Lines of one part, drawn in a color of its own.
fn lines(vrm: &Vrm, only: impl Fn(&mut PhysicsView)) -> Vec<Line> {
    let mut view = PhysicsView {
        bones: None,
        ends: None,
        colliders: None,
        inside_colliders: None,
        obstacles: None,
        touching: None,
        limits: None,
    };
    only(&mut view);
    let mut lines = Vec::new();
    view.lines(&vrm.springs, &vrm.nodes, &mut lines);
    lines
}

const COLOR: [f32; 3] = [0.1, 0.2, 0.3];
const RED: [f32; 3] = [1.0, 0.0, 0.0];

#[test]
fn the_view_follows_the_bones_and_shapes() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(mut vrm) = load(name) else { return };
        vrm.nodes.placement = Placement {
            translation: Vec3::new(1.0, 2.0, 3.0),
            rotation: Quat::from_rotation_y(1.0),
            scale: 0.5,
        };
        run(&mut vrm, 0.1, 60);
        let bones = lines(&vrm, |view| view.bones = Some(COLOR));
        assert_eq!(bones.len(), vrm.springs.joints().len());
        for (line, joint) in bones.iter().zip(vrm.springs.joints()) {
            assert_eq!(line.color, COLOR);
            assert!(line.from.distance(vrm.nodes[joint.node].world().w_axis.truncate()) < 1e-6);
        }

        // Every point of the outline is as far from the center as the radius says.
        let head = vrm.nodes[vrm.humanoid.node(Bone::Head).unwrap()].world().w_axis.truncate();
        vrm.springs.obstacles = vec![Shape::Sphere { offset: head, radius: 0.1, inside: false }];
        let sphere = lines(&vrm, |view| view.obstacles = Some(COLOR));
        assert!(!sphere.is_empty());
        assert!(sphere.iter().all(|l| (l.from.distance(head) - 0.1).abs() < 1e-5));
        let tail = head + Vec3::Y * 0.3;
        vrm.springs.obstacles = vec![Shape::Capsule { offset: head, tail, radius: 0.1, inside: true }];
        for line in lines(&vrm, |view| view.obstacles = Some(COLOR)) {
            for point in [line.from, line.to] {
                let near = head + Vec3::Y * (point.y - head.y).clamp(0.0, 0.3);
                assert!((point.distance(near) - 0.1).abs() < 1e-5);
            }
        }
        let own = vrm.springs.colliders.len();
        assert_eq!(own == 0, lines(&vrm, |view| view.colliders = Some(COLOR)).is_empty());
    }
}

#[test]
fn the_view_shows_touches() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(mut vrm) = load(name) else { return };
        let red = |vrm: &Vrm| {
            let show = |view: &mut PhysicsView| (view.obstacles, view.touching) = (Some(COLOR), Some(RED));
            lines(vrm, show).iter().all(|line| line.color == RED)
        };
        let point = end(&vrm, 0);
        vrm.springs.obstacles =
            vec![Shape::Sphere { offset: point + Vec3::Y * 9.0, radius: 0.05, inside: false }];
        vrm.update(FRAME);
        assert!(!red(&vrm), "{name}");
        // The end is pushed out to the surface, and rests on it.
        vrm.springs.obstacles = vec![Shape::Sphere { offset: point, radius: 0.02, inside: false }];
        run(&mut vrm, 0.2, 60);
        assert!(red(&vrm), "{name}");
    }
}

/// The drawn edge must be where the simulation really stops the bone.
#[test]
fn the_view_draws_limits_where_bones_stop() {
    let Some(vrm) = load(SAMPLE_B) else { return };
    let rotation = Quat::from_rotation_z(0.2);
    for limit in [
        Limit::Cone { angle: 0.4, rotation },
        Limit::Hinge { angle: 0.4, rotation },
        Limit::Spherical { pitch: 0.4, yaw: 0.3, rotation },
    ] {
        let mut vrm = vrm.clone();
        vrm.springs.settings_mut().next().unwrap().limit = Some(limit);
        // From every side except from above, as the bone hangs down.
        for way in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::Z, Vec3::NEG_Z] {
            let mut vrm = vrm.clone();
            vrm.springs.settings_mut().next().unwrap().stiffness = 0.0;
            vrm.springs.wind = way * 50.0;
            run(&mut vrm, 1.0, 60);
            let point = end(&vrm, 0);
            let edge = lines(&vrm, |view| view.limits = Some(COLOR));
            let gap = |line: &Line| {
                let way = line.to - line.from;
                let t = (point - line.from).dot(way) / way.length_squared();
                point.distance(line.from + way * t.clamp(0.0, 1.0))
            };
            let gap = edge.iter().map(gap).fold(f32::MAX, f32::min);
            assert!(gap < 5e-4, "{limit:?} {way}: {gap}");
        }
    }
}

#[test]
fn settling_hangs_still_in_the_next_update() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(vrm) = load(name) else { return };
        let after = |settle: bool| {
            let mut vrm = vrm.clone();
            // The gaze turns the head after the pose, and must be part of it.
            if let Some(look_at) = &mut vrm.look_at {
                look_at.follow = Some(Follow { head_seconds: 0.0, ..Follow::default() });
                look_at.gaze = Gaze::Angles { yaw: 50.0, pitch: 0.0 };
            }
            vrm.humanoid.set_rotation(Bone::Spine, Quat::from_rotation_x(0.6));
            vrm.nodes.placement.translation = Vec3::new(0.4, 0.0, 0.0);
            if settle {
                vrm.springs.settle();
            }
            vrm.update(FRAME);
            let first = bends(&vrm);
            let mut worst = 0.0f32;
            for _ in 0..60 {
                vrm.update(FRAME);
                worst = worst.max(mean_difference(&bends(&vrm), &first));
            }
            worst
        };
        let (still, moving) = (after(true), after(false));
        println!("{name}: {still:.2} and {moving:.2} degrees");
        assert!(still < 0.5 && moving > still * 4.0, "{name}: {still} {moving}");
    }
}

/// Walking through a room feels the same whether the app moves the avatar or an
/// animation moves its hips, and both can be calmed.
#[test]
fn walking_can_be_calmed() {
    for name in [SAMPLE_B, SAMPLE_0X, SAMPLE_A] {
        let Some(vrm) = load(name) else { return };
        let calm = bends(&vrm);
        let walk = |influence: f32, max_body_speed: f32, moves_hips: bool| {
            let mut vrm = vrm.clone();
            (vrm.springs.influence, vrm.springs.max_body_speed) = (influence, max_body_speed);
            let hips = vrm.humanoid.hips_position();
            for i in 1..=60 {
                let place = Vec3::Z * (i as f32 * 0.02);
                match moves_hips {
                    true => vrm.humanoid.set_hips_position(hips + place),
                    false => vrm.nodes.placement.translation = place,
                }
                vrm.update(FRAME);
            }
            // The tips of the old format's strands don't count. One slips off a collider here.
            let has_child: Vec<_> =
                vrm.springs.joints().iter().map(|j| !vrm.nodes[j.node].children().is_empty()).collect();
            let inner = |bends: &[Quat]| -> Vec<Quat> {
                bends.iter().zip(&has_child).filter(|(_, has)| **has).map(|(bend, _)| *bend).collect()
            };
            difference(&inner(&bends(&vrm)), &inner(&calm))
        };
        let (moved, animated) = (walk(1.0, f32::INFINITY, false), walk(1.0, f32::INFINITY, true));
        let (calmer, also_calmer) = (walk(0.25, f32::INFINITY, false), walk(1.0, 0.3, true));
        println!("{name}: {moved:.1} {animated:.1}, calmer {calmer:.1} {also_calmer:.1} degrees");
        assert!((moved - animated).abs() < 0.5 && (calmer - also_calmer).abs() < 0.5, "{name}");
        assert!(moved > 5.0 && calmer < moved * 0.4, "{name}");
    }
}
