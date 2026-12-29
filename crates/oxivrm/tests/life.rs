//! Breathing, weight shifts and glances, tested on real avatars.

mod common;

use common::*;
use oxivrm::{glam::*, *};

const DT: f32 = 1.0 / 60.0;
const AVATARS: [&str; 3] = [SAMPLE_B, SAMPLE_0X, SAMPLE_A];

fn each(mut test: impl FnMut(&str, f32, Vrm)) {
    for name in AVATARS {
        let Some(bytes) = avatar(name) else { continue };
        let vrm = Vrm::from_slice(&bytes).unwrap();
        for size in [1.0, 12.0] {
            let mut vrm = vrm.clone();
            vrm.nodes.placement = Placement {
                translation: Vec3::new(3.0, 0.5, -2.0) * size,
                rotation: Quat::from_rotation_y(0.7),
                scale: size,
            };
            vrm.humanoid.set_rotation(Bone::LeftUpperArm, Quat::from_rotation_z(-1.25));
            vrm.humanoid.set_rotation(Bone::RightUpperArm, Quat::from_rotation_z(1.25));
            vrm.update(DT);
            test(name, size, vrm);
        }
    }
}

fn at(vrm: &Vrm, bone: Bone) -> Vec3 {
    vrm.nodes[vrm.humanoid.node(bone).unwrap()].world().w_axis.truncate()
}

fn turned(vrm: &Vrm, bone: Bone) -> Quat {
    vrm.nodes[vrm.humanoid.node(bone).unwrap()].world_rotation()
}

const FEET: [Bone; 2] = [Bone::LeftFoot, Bone::RightFoot];

/// How far bones got from where they were, in meters at size 1.
fn wander(vrm: &mut Vrm, bones: &[Bone], seconds: f32) -> Vec<f32> {
    let size = vrm.nodes.placement.scale;
    let start: Vec<Vec3> = bones.iter().map(|b| at(vrm, *b)).collect();
    let mut most = vec![0.0f32; bones.len()];
    for _ in 0..(seconds / DT) as usize {
        vrm.update(DT);
        for ((most, bone), start) in most.iter_mut().zip(bones).zip(&start) {
            *most = most.max(at(vrm, *bone).distance(*start) / size);
        }
    }
    most
}

#[test]
fn the_body_moves_a_little_and_the_feet_do_not() {
    each(|name, size, mut vrm| {
        for planted in [false, true] {
            let mut vrm = vrm.clone();
            vrm.limbs.feet = planted.then(Feet::default);
            vrm.life = Some(Life::new(3));
            let head = turned(&vrm, Bone::Head);
            let bones = [Bone::LeftFoot, Bone::RightFoot, Bone::Hips, Bone::Head, Bone::LeftHand];
            let most = wander(&mut vrm, &bones, 20.0);
            println!("{name} x{size} planted {planted}: {most:.4?}");
            assert!(most[0] < 0.002 && most[1] < 0.002);
            assert!(most[2] > 0.008 && most[2] < 0.05 && most[3] > 0.01 && most[3] < 0.08 && most[4] < 0.1);
            assert!(head.angle_between(turned(&vrm, Bone::Head)).to_degrees() < 20.0);
        }
        vrm.life = Some(Life::default());
        let pose = Bone::ALL.map(|b| (vrm.humanoid.rotation(b), vrm.humanoid.hips_position()));
        wander(&mut vrm, &[], 5.0);
        let after = Bone::ALL.map(|b| (vrm.humanoid.rotation(b), vrm.humanoid.hips_position()));
        let eyes = [Bone::LeftEye, Bone::RightEye];
        for ((bone, a), b) in Bone::ALL.into_iter().zip(pose).zip(after) {
            assert!(a == b || eyes.contains(&bone), "{bone:?} in the pose changed");
        }
    });
}

#[test]
fn nothing_jumps_and_strength_0_ends_it() {
    each(|name, size, mut vrm| {
        vrm.update(DT);
        let bones = [Bone::Hips, Bone::Head, Bone::LeftHand, Bone::LeftLowerLeg, Bone::RightUpperArm];
        let still = bones.map(|b| (at(&vrm, b), turned(&vrm, b)));
        vrm.life = Some(Life::new(5));
        let (mut last, mut jerk) = (still, 0.0f32);
        let (mut step, mut turn) = ([Vec3::ZERO; 5], 0.0f32);
        for _ in 0..60 * 30 {
            vrm.update(DT);
            let now = bones.map(|b| (at(&vrm, b), turned(&vrm, b)));
            for i in 0..bones.len() {
                let way = (now[i].0 - last[i].0) / size;
                jerk = jerk.max(way.distance(step[i]));
                step[i] = way;
                turn = turn.max(now[i].1.angle_between(last[i].1).to_degrees());
            }
            last = now;
        }
        println!("{name} x{size}: at most {turn:.3} degrees a frame, steps change by {jerk:.5} m");
        assert!(turn < 0.8 && jerk < 0.0008);
        vrm.life.as_mut().unwrap().strength = 0.0;
        for _ in 0..240 {
            vrm.update(DT);
        }
        for (bone, (place, rotation)) in bones.into_iter().zip(still) {
            assert!(at(&vrm, bone).distance(place) < 0.002 * size, "{name} x{size} {bone:?}");
            assert!(turned(&vrm, bone).angle_between(rotation) < 0.01, "{name} x{size} {bone:?}");
        }
    });
}

#[test]
fn a_seated_or_walking_avatar_does_not_shift_its_weight() {
    each(|name, size, mut vrm| {
        for leg in [Bone::LeftUpperLeg, Bone::RightUpperLeg] {
            vrm.humanoid.set_rotation(leg, Quat::from_rotation_x(-1.5));
        }
        let hips = vrm.humanoid.hips_position();
        vrm.humanoid.set_hips_position(hips * Vec3::new(1.0, 0.55, 1.0));
        vrm.update(DT);
        vrm.life = Some(Life::new(3));
        let most = wander(&mut vrm, &[Bone::Hips, Bone::Head, Bone::LeftFoot], 15.0);
        println!("{name} x{size}: seated {most:.4?}");
        assert!(most[0] < 1e-4 && most[1] > 0.003 && most[2] < 1e-4);
    });
}

#[test]
fn eyes_wander_but_stay_near_their_target() {
    each(|name, size, mut vrm| {
        if size != 1.0 {
            return;
        }
        vrm.life = Some(Life::new(9));
        let ahead = vrm.nodes.placement.rotation * Vec3::Z;
        let head = at(&vrm, Bone::Head);
        let target = head + ahead * 2.0 * size;
        // Where the eyes point, whether bones or expressions move them.
        let gaze = |vrm: &Vrm| match vrm.look_at.as_ref().unwrap().kind {
            LookAtKind::Bone => {
                let eyes = vrm.humanoid.rotation(Bone::LeftEye) * Vec3::Z;
                eyes.x.atan2(eyes.z).to_degrees()
            }
            LookAtKind::Expression => {
                let look = |side| vrm.expressions.weight(side).unwrap_or(0.0);
                (look(Preset::LookLeft) - look(Preset::LookRight)) * 10.0
            }
        };
        for point in [false, true] {
            if point {
                vrm.look_at_point(target);
            }
            let (mut near, mut most) = (0, 0.0f32);
            for _ in 0..60 * 60 {
                vrm.update(DT);
                let x = gaze(&vrm);
                near += (x.abs() < 1.5) as u32;
                most = most.max(x.abs());
            }
            let near = near as f32 / 3600.0;
            println!("{name} target {point}: near it {near:.2} of the time, at most {most:.1}");
            assert!(most > 1.5 && if point { near > 0.8 } else { near < 0.95 });
        }
    });
}

#[test]
fn life_goes_with_animations_and_reaching_hands() {
    each(|name, size, mut vrm| {
        vrm.life = Some(Life::new(4));
        vrm.limbs.feet = Some(Feet::default());
        let hips = at(&vrm, Bone::Hips);
        let ahead = vrm.nodes.placement.rotation * Vec3::Z;
        let goal = hips + (ahead * 0.3 + Vec3::Y * 0.2) * size;
        vrm.limbs.reach(Limb::LeftHand, Goal::at(goal), 0.4);
        wander(&mut vrm, &[], 1.5);
        for _ in 0..500 {
            vrm.update(DT);
            assert!(vrm.limbs.distance(Limb::LeftHand).unwrap() < 0.003 * size, "{name} x{size}");
        }
        assert!(FEET.iter().all(|b| at(&vrm, *b).is_finite()));
    });
}

#[test]
fn breathing_is_the_same_at_any_frame_rate_and_seeds_differ() {
    let Some(bytes) = avatar(SAMPLE_B) else { return };
    let vrm = Vrm::from_slice(&bytes).unwrap();
    let run = |fps: u32, seed: u64| {
        let mut vrm = vrm.clone();
        let mut life = Life::new(seed);
        life.glancing = 0.0;
        vrm.life = Some(life);
        (0..fps * 20).for_each(|_| vrm.update(1.0 / fps as f32));
        [Bone::Head, Bone::LeftHand, Bone::Hips].map(|b| at(&vrm, b))
    };
    let [slow, normal, fast] = [30, 60, 240].map(|fps| run(fps, 1));
    let other = run(60, 2);
    let apart = |a: [Vec3; 3], b: [Vec3; 3]| a.iter().zip(b).map(|(a, b)| a.distance(b)).fold(0.0, f32::max);
    println!("{} {} {}", apart(slow, fast), apart(normal, fast), apart(normal, other));
    assert!(apart(slow, fast) < 0.003 && apart(normal, fast) < 0.002 && apart(normal, other) > 0.004);
}

#[test]
fn odd_settings_do_no_harm() {
    let Some(bytes) = avatar(SAMPLE_0X) else { return };
    for odd in [f32::NAN, f32::INFINITY, -5.0, 1e9] {
        let mut vrm = Vrm::from_slice(&bytes).unwrap();
        let mut life = Life::default();
        (life.strength, life.breathing, life.breaths_per_minute) = (odd, odd, odd);
        (life.swaying, life.glancing) = (odd, odd);
        vrm.life = Some(life);
        for dt in [0.0, 0.016, 5.0, 1000.0, 0.016] {
            vrm.update(dt);
            assert!(vrm.nodes.iter().all(|n| n.world().is_finite()), "{odd} {dt}");
        }
    }
}
