//! Planted feet and reaching hands, tested on real avatars at several sizes.

mod common;

use common::*;
use oxivrm::{glam::*, *};

const DT: f32 = 1.0 / 60.0;
const AVATARS: [&str; 3] = [SAMPLE_B, SAMPLE_0X, SAMPLE_A];
const SIZES: [f32; 3] = [0.1, 1.0, 12.0];

/// Every avatar, at every size, turned and away from the origin.
fn each(mut test: impl FnMut(&str, f32, Vrm)) {
    for name in AVATARS {
        let Some(bytes) = avatar(name) else { continue };
        let vrm = Vrm::from_slice(&bytes).unwrap();
        for size in SIZES {
            let mut vrm = vrm.clone();
            vrm.nodes.placement = Placement {
                translation: Vec3::new(3.0, 0.5, -2.0) * size,
                rotation: Quat::from_rotation_y(0.7),
                scale: size,
            };
            relax(&mut vrm);
            vrm.update(DT);
            test(name, size, vrm);
        }
    }
}

/// Arms down, with slightly bent elbows.
fn relax(vrm: &mut Vrm) {
    let pose =
        [(Bone::LeftUpperArm, Bone::LeftLowerArm, 1.0), (Bone::RightUpperArm, Bone::RightLowerArm, -1.0)];
    for (upper, lower, side) in pose {
        vrm.humanoid.set_rotation(upper, Quat::from_rotation_z(-1.25 * side));
        vrm.humanoid.set_rotation(lower, Quat::from_rotation_y(-0.3 * side));
    }
}

fn at(vrm: &Vrm, bone: Bone) -> Vec3 {
    vrm.nodes[vrm.humanoid.node(bone).unwrap()].world().w_axis.truncate()
}

fn turned(vrm: &Vrm, bone: Bone) -> Quat {
    vrm.nodes[vrm.humanoid.node(bone).unwrap()].world_rotation()
}

/// From the avatar's own space, in meters at size 1, to the world.
fn spot(vrm: &Vrm, x: f32, y: f32, z: f32) -> Vec3 {
    let Placement { translation, rotation, scale } = vrm.nodes.placement;
    translation + rotation * Vec3::new(x, y, z) * scale
}

fn arm(vrm: &Vrm) -> f32 {
    let p = |b| vrm.humanoid.rest_position(b).unwrap();
    p(Bone::RightUpperArm).distance(p(Bone::RightLowerArm))
        + p(Bone::RightLowerArm).distance(p(Bone::RightHand))
}

/// A point in front of the right shoulder, as a part of the arm's length.
fn ahead(vrm: &Vrm, x: f32, y: f32, z: f32) -> Vec3 {
    let shoulder = vrm.humanoid.rest_position(Bone::RightUpperArm).unwrap();
    let p = shoulder + Vec3::new(x, y, z) * arm(vrm);
    spot(vrm, p.x, p.y, p.z)
}

fn run(vrm: &mut Vrm, seconds: f32) {
    (0..(seconds / DT).round() as usize).for_each(|_| vrm.update(DT));
}

fn all_finite(vrm: &Vrm) -> bool {
    vrm.nodes.iter().all(|n| n.world().is_finite())
}

#[test]
fn hands_arrive_smoothly_with_every_part_of_the_hand() {
    each(|name, size, mut vrm| {
        for touch in [Touch::Joint, Touch::Palm, Touch::Tip] {
            for (x, y, z) in [(0.2, -0.3, 0.6), (-0.4, 0.3, 0.5), (0.3, 0.8, 0.3), (0.5, -0.4, 0.4)] {
                let goal = Goal { touch, ..Goal::at(ahead(&vrm, x, y, z)) };
                vrm.limbs.reach(Limb::RightHand, goal, 0.5);
                let (mut last, mut fastest) = (None, 0.0f32);
                for _ in 0..60 {
                    let before = at(&vrm, Bone::RightHand);
                    vrm.update(DT);
                    let step = at(&vrm, Bone::RightHand) - before;
                    if let Some(last) = last {
                        fastest = fastest.max((step - last as Vec3).length() / size);
                    }
                    last = Some(step);
                }
                let left = vrm.limbs.distance(Limb::RightHand).unwrap() / size;
                println!("{name} x{size} {touch:?} {x} {y} {z}: {left:.5} m left, jerk {fastest:.4}");
                assert!(left < 0.002 && fastest < 0.06 && all_finite(&vrm));
            }
        }
    });
}

#[test]
fn a_released_arm_is_back_in_its_pose() {
    each(|name, size, mut vrm| {
        vrm.update(DT);
        let (hand, elbow, turn) =
            (at(&vrm, Bone::RightHand), at(&vrm, Bone::RightLowerArm), turned(&vrm, Bone::RightHand));
        // Too far for the arm alone, so that the back bends as well.
        let goal = ahead(&vrm, 0.1, -0.5, 1.2);
        vrm.limbs.reach(Limb::RightHand, Goal::at(goal), 0.4);
        run(&mut vrm, 1.0);
        println!("{name} x{size}: {:.4} m left", vrm.limbs.distance(Limb::RightHand).unwrap() / size);
        assert!(vrm.limbs.distance(Limb::RightHand).unwrap() < 0.003 * size);
        vrm.limbs.release(Limb::RightHand, 0.4);
        let mut fastest = 0.0f32;
        for _ in 0..60 {
            let before = at(&vrm, Bone::RightHand);
            vrm.update(DT);
            fastest = fastest.max(before.distance(at(&vrm, Bone::RightHand)) / size);
        }
        println!("  back at most {fastest:.3} m per frame");
        assert!(fastest < 0.12);
        assert!(hand.distance(at(&vrm, Bone::RightHand)) < 1e-3 * size);
        assert!(elbow.distance(at(&vrm, Bone::RightLowerArm)) < 1e-3 * size);
        assert!(turn.angle_between(turned(&vrm, Bone::RightHand)) < 0.01);
        assert_eq!(vrm.limbs.distance(Limb::RightHand), None);
    });
}

#[test]
fn starting_to_reach_or_let_go_shows_no_jump() {
    each(|name, size, mut vrm| {
        run(&mut vrm, 0.1);
        let bones = [Bone::RightHand, Bone::RightLowerArm, Bone::RightUpperArm, Bone::LeftHand, Bone::Head];
        let look = |vrm: &Vrm| bones.map(|b| (at(vrm, b), turned(vrm, b)));
        let (mut most, mut most_turn) = (0.0f32, 0.0f32);
        for step in 0..8 {
            let before = look(&vrm);
            match step % 4 {
                0 => vrm.limbs.reach(Limb::RightHand, Goal::at(ahead(&vrm, 0.0, -0.4, 1.3)), 0.5),
                1 => {
                    let rotation = Some(Quat::from_rotation_y(1.0));
                    let goal = Goal { rotation, ..Goal::at(ahead(&vrm, -1.0, 0.2, 0.9)) };
                    vrm.limbs.reach(Limb::LeftHand, goal, 0.5);
                }
                2 => vrm.limbs.release(Limb::RightHand, 0.5),
                _ => vrm.limbs.release(Limb::LeftHand, 0.5),
            }
            vrm.update(1e-4);
            for (a, b) in before.into_iter().zip(look(&vrm)) {
                most = most.max(a.0.distance(b.0) / size);
                most_turn = most_turn.max(a.1.angle_between(b.1).to_degrees());
            }
            println!("{name} x{size} step {step}: {most:.5} m, {most_turn:.3} degrees");
            // Every second change comes in the middle of the one before.
            run(&mut vrm, if step % 2 == 0 { 0.2 } else { 1.2 });
        }
        println!("{name} x{size}: {most:.5} m, {most_turn:.3} degrees");
        assert!(most < 0.004 && most_turn < 1.0);
    });
}

#[test]
fn a_hand_holds_its_rotation_and_leans_its_elbow() {
    each(|name, size, mut vrm| {
        let rotation = Quat::from_rotation_y(1.2);
        let point = ahead(&vrm, 0.1, -0.3, 0.6);
        let high = Goal {
            rotation: Some(rotation),
            bend_toward: Some(point + Vec3::Y * 9.0 * size),
            ..Goal::at(point)
        };
        vrm.limbs.reach(Limb::RightHand, high, 0.3);
        run(&mut vrm, 1.0);
        let up = at(&vrm, Bone::RightLowerArm).y;
        let low = Goal { bend_toward: Some(point - Vec3::Y * 9.0 * size), ..high };
        vrm.limbs.reach(Limb::RightHand, low, 0.3);
        run(&mut vrm, 1.0);
        println!(
            "{name} x{size}: the elbow is {:.3} m higher",
            (up - at(&vrm, Bone::RightLowerArm).y) / size
        );
        assert!(up - at(&vrm, Bone::RightLowerArm).y > 0.1 * size);
        assert!(vrm.limbs.distance(Limb::RightHand).unwrap() < 0.002 * size);

        // The same turn on all avatars, compared with the hand in the T-pose.
        let bytes = avatar(name).unwrap();
        let rest = turned(&Vrm::from_slice(&bytes).unwrap(), Bone::RightHand);
        assert!((rotation * rest).angle_between(turned(&vrm, Bone::RightHand)) < 0.01);
    });
}

#[test]
fn a_moving_goal_is_followed_and_far_goals_do_no_harm() {
    each(|_, size, mut vrm| {
        let path = |vrm: &Vrm, t: f32| ahead(vrm, (t * 2.0).sin() * 0.4, (t * 3.0).cos() * 0.3, 0.6);
        vrm.limbs.reach(Limb::RightHand, Goal::at(path(&vrm, 0.0)), 0.3);
        for frame in 0..120 {
            let goal = Goal::at(path(&vrm, frame as f32 * DT));
            vrm.limbs.follow(Limb::RightHand, goal);
            vrm.update(DT);
            assert!(frame < 40 || vrm.limbs.distance(Limb::RightHand).unwrap() < 0.002 * size);
        }
        let shoulder = at(&vrm, Bone::RightUpperArm);
        let odd = [Vec3::X * 1e6, shoulder, at(&vrm, Bone::Hips), Vec3::NAN, Vec3::NEG_Y * 50.0 * size];
        for point in odd {
            vrm.limbs.reach(Limb::RightHand, Goal::at(point), 0.0);
            vrm.limbs.reach(Limb::LeftFoot, Goal::at(point), 0.0);
            run(&mut vrm, 0.1);
            assert!(all_finite(&vrm), "{point}");
        }
    });
}

#[test]
fn planting_the_feet_leaves_a_standing_avatar_alone() {
    each(|name, size, mut vrm| {
        vrm.update(DT);
        let before: Vec<Mat4> =
            Bone::ALL.iter().filter_map(|b| vrm.humanoid.node(*b)).map(|n| vrm.nodes[n].world()).collect();
        vrm.limbs.feet = Some(Feet::default());
        run(&mut vrm, 1.0);
        let nodes = Bone::ALL.iter().filter_map(|b| vrm.humanoid.node(*b));
        let most = nodes
            .zip(before)
            .map(|(n, old)| vrm.nodes[n].world().w_axis.distance(old.w_axis) / size)
            .fold(0.0, f32::max);
        println!("{name} x{size}: {most:.5} m");
        assert!(most < 0.003);
        assert!(vrm.limbs.is_standing(Limb::LeftFoot) && vrm.limbs.is_standing(Limb::RightFoot));
    });
}

#[test]
fn feet_stay_while_the_body_sways_and_crouches() {
    each(|name, size, mut vrm| {
        vrm.limbs.feet = Some(Feet::default());
        vrm.update(DT);
        let feet = [Bone::LeftFoot, Bone::RightFoot];
        let start = feet.map(|b| at(&vrm, b));
        let hips = vrm.humanoid.hips_position();
        let mut most = 0.0f32;
        for frame in 0..240 {
            let t = frame as f32 * DT;
            let sway = Vec3::new(0.08 * (t * 3.0).sin(), -0.15 + 0.15 * (t * 2.0).cos(), 0.04 * t.sin());
            vrm.humanoid.set_hips_position(hips + sway * hips.y);
            vrm.humanoid.set_rotation(Bone::Hips, Quat::from_rotation_y(0.2 * (t * 2.0).sin()));
            vrm.update(DT);
            for (foot, start) in feet.into_iter().zip(start) {
                most = most.max(at(&vrm, foot).distance(start) / size);
            }
        }
        println!("{name} x{size}: feet moved {most:.5} m");
        assert!(most < 0.003);
    });
}

#[test]
fn feet_find_the_ground_on_stairs_and_slopes() {
    each(|name, size, mut vrm| {
        vrm.limbs.feet = Some(Feet::default());
        let Placement { translation, rotation, .. } = vrm.nodes.placement;
        let step = 0.12 * vrm.humanoid.rest_position(Bone::Hips).unwrap().y * size;
        // The left foot stands on a stair.
        let stair = |p: Vec3| {
            let left = (rotation.inverse() * (p - translation)).x > 0.0;
            let height = translation.y + if left { step } else { 0.0 };
            Some(Ground { point: Vec3::new(p.x, height, p.z), normal: Vec3::Y })
        };
        (0..90).for_each(|_| vrm.update_on(DT, stair));
        for (foot, height) in [(Bone::LeftFoot, step), (Bone::RightFoot, 0.0)] {
            let rest = vrm.humanoid.rest_position(foot).unwrap().y * size;
            let off = at(&vrm, foot).y - translation.y - rest - height;
            println!("{name} x{size} {foot:?}: {:.5} m off", off / size);
            assert!(off.abs() < 0.003 * size);
        }

        let normal = Vec3::new(0.2, 1.0, 0.1).normalize();
        let slope = |p: Vec3| {
            let height = translation.y - (p - translation).dot(normal * Vec3::new(1.0, 0.0, 1.0)) / normal.y;
            Some(Ground { point: Vec3::new(p.x, height, p.z), normal })
        };
        let flat = [Bone::LeftFoot, Bone::RightFoot].map(|b| turned(&Vrm::clone(&vrm), b));
        (0..90).for_each(|_| vrm.update_on(DT, slope));
        for (foot, flat) in [Bone::LeftFoot, Bone::RightFoot].into_iter().zip(flat) {
            let tilt = turned(&vrm, foot) * flat.inverse() * Vec3::Y;
            assert!(tilt.angle_between(normal).to_degrees() < 1.0, "{name} x{size} {foot:?}");
        }
    });
}

#[test]
fn a_foot_left_behind_takes_a_step() {
    each(|name, size, mut vrm| {
        vrm.limbs.feet = Some(Feet::default());
        run(&mut vrm, 0.2);
        let side = vrm.nodes.placement.rotation * Vec3::X;
        let feet = [(Limb::LeftFoot, Bone::LeftFoot), (Limb::RightFoot, Bone::RightFoot)];
        let rest = vrm.humanoid.rest_position(Bone::LeftFoot).unwrap().y;
        let (mut highest, mut fastest, mut both) = (0.0f32, 0.0f32, 0);
        for frame in 0..240 {
            if frame < 120 {
                vrm.nodes.placement.translation += side * 0.3 * size * DT;
            }
            let before = feet.map(|f| at(&vrm, f.1));
            vrm.update(DT);
            both += feet.iter().all(|f| !vrm.limbs.is_standing(f.0)) as u32;
            for (foot, before) in feet.iter().zip(before) {
                let now = at(&vrm, foot.1);
                highest = highest.max((now.y - vrm.nodes.placement.translation.y) / size - rest);
                fastest = fastest.max(now.distance(before) / size);
                if vrm.limbs.is_standing(foot.0) && frame > 200 {
                    assert!(now.distance(before) < 1e-4 * size);
                }
            }
        }
        println!("{name} x{size}: lifts {highest:.3} m, {fastest:.3} m per frame, both up for {both} frames");
        assert!(highest > 0.02 && highest < 0.12 && fastest < 0.05 && both < 20);
        assert!(feet.iter().all(|f| vrm.limbs.is_standing(f.0)));
        let reach = vrm.limbs.feet.unwrap().slack * vrm.humanoid.rest_position(Bone::Hips).unwrap().y;
        let home = vrm.humanoid.rest_position(Bone::LeftFoot).unwrap();
        assert!(at(&vrm, Bone::LeftFoot).distance(spot(&vrm, home.x, home.y, home.z)) < reach * 1.05 * size);
    });
}

#[test]
fn feet_are_the_same_at_any_frame_rate() {
    let Some(bytes) = avatar(SAMPLE_B) else { return };
    let vrm = Vrm::from_slice(&bytes).unwrap();
    let ends = [30, 60, 240].map(|fps| {
        let mut vrm = vrm.clone();
        vrm.limbs.feet = Some(Feet::default());
        vrm.limbs.reach(Limb::RightHand, Goal::at(ahead(&vrm, 0.2, 0.2, 0.6)), 0.6);
        for frame in 1..=fps * 2 {
            let t = frame as f32 / fps as f32;
            vrm.nodes.placement.translation = Vec3::X * 0.25 * t;
            if t <= 0.3 {
                vrm.update(1.0 / fps as f32);
            }
        }
        at(&vrm, Bone::RightHand)
    });
    println!("{ends:?}");
    assert!(ends[0].distance(ends[2]) < 0.012 && ends[1].distance(ends[2]) < 0.006);
}

#[test]
fn switching_the_feet_on_and_off_shows_no_jump() {
    each(|name, size, mut vrm| {
        // The legs are bent, so the feet are not where the ground is.
        vrm.humanoid.set_rotation(Bone::LeftUpperLeg, Quat::from_rotation_x(-0.5));
        run(&mut vrm, 0.1);
        let bones = [Bone::Hips, Bone::LeftFoot, Bone::RightFoot, Bone::LeftLowerLeg, Bone::Head];
        for on in [true, false] {
            let before = bones.map(|b| at(&vrm, b));
            vrm.limbs.feet = on.then(Feet::default);
            let high = |p: Vec3| Some(Ground { point: p.with_y(0.55 * size), normal: Vec3::Y });
            vrm.update_on(1e-4, high);
            let most =
                bones.iter().zip(before).map(|(b, old)| at(&vrm, *b).distance(old)).fold(0.0, f32::max);
            println!("{name} x{size} {on}: {:.5} m", most / size);
            assert!(most < 0.004 * size);
            (0..60).for_each(|_| vrm.update_on(DT, high));
        }
    });
}

#[test]
fn a_seated_avatar_keeps_its_feet_on_the_floor() {
    each(|name, size, mut vrm| {
        let bend = |vrm: &mut Vrm, bone, x: f32| vrm.humanoid.set_rotation(bone, Quat::from_rotation_x(x));
        for (upper, lower) in
            [(Bone::LeftUpperLeg, Bone::LeftLowerLeg), (Bone::RightUpperLeg, Bone::RightLowerLeg)]
        {
            bend(&mut vrm, upper, -1.5);
            bend(&mut vrm, lower, 1.5);
        }
        // The hips are where the animation's own chair was.
        let rest = |b| vrm.humanoid.rest_position(b).unwrap();
        let shin = rest(Bone::LeftLowerLeg).y;
        let chair = shin + rest(Bone::Hips).y - rest(Bone::LeftUpperLeg).y;
        let feet = [Bone::LeftFoot, Bone::RightFoot].map(|foot| (foot, rest(foot).y));
        vrm.humanoid.set_hips_position(rest(Bone::Hips).with_y(chair));
        vrm.limbs.feet = Some(Feet { sink: 0.0, ..Feet::default() });
        for other in [-0.3, 0.0, 0.3] {
            vrm.limbs.shift = Vec3::Y * other * shin * size;
            run(&mut vrm, 1.0);
            let floor = vrm.nodes.placement.translation.y;
            let hips = (at(&vrm, Bone::Hips).y - floor) / size;
            assert!((hips - chair - other * shin).abs() < 0.002);
            for (foot, rest) in feet {
                let off = (at(&vrm, foot).y - floor) / size - rest;
                println!("{name} x{size} seat {other} {foot:?}: {off:.4} m above the floor");
                assert!(off.abs() < 0.01);
            }
        }
    });
}

#[test]
fn a_hand_lies_flat_on_a_surface() {
    each(|name, size, mut vrm| {
        for (limb, bone, tip) in [
            (Limb::RightHand, Bone::RightHand, Bone::RightMiddleProximal),
            (Limb::LeftHand, Bone::LeftHand, Bone::LeftMiddleProximal),
        ] {
            let normal = Vec3::new(0.1, 1.0, 0.2).normalize();
            let ahead_of = vrm.nodes.placement.rotation * Vec3::Z;
            let rest = turned(&Vrm::from_slice(&avatar(name).unwrap()).unwrap(), bone);
            vrm.limbs.reach(limb, Goal::on(limb, ahead(&vrm, 0.3, -0.5, 0.5), normal, ahead_of), 0.2);
            run(&mut vrm, 0.6);
            let hand = turned(&vrm, bone) * rest.inverse();
            assert!((hand * Vec3::Y).angle_between(normal) < 0.01);
            let fingers = (at(&vrm, tip) - at(&vrm, bone)).normalize();
            assert!(fingers.dot(ahead_of) > 0.85, "{name} x{size}: {fingers} is not along {ahead_of}");
            assert!(vrm.limbs.distance(limb).unwrap() < 0.002 * size);
        }
    });
}

#[test]
fn feet_do_not_slide_in_a_walk() {
    let swing = |phase: f32| (0..=24).map(move |i| (i as f32 / 24.0 + phase).fract());
    // Half the time a leg goes back on the ground, and then it comes forward bent.
    let hip = |t: f32| if t < 0.5 { -22.0 + 88.0 * t } else { 22.0 - 88.0 * (t - 0.5) };
    let knee = |t: f32| if t < 0.5 { 0.0 } else { 50.0 * ((t - 0.5) * std::f32::consts::TAU).sin().max(0.0) };
    let bones = [
        ("leftUpperLeg", "leftLowerLeg", "leftFoot", 0.0),
        ("rightUpperLeg", "rightLowerLeg", "rightFoot", 0.5),
    ]
    .into_iter()
    .flat_map(|(upper, lower, foot, phase)| {
        [
            (upper, swing(phase).map(|t| [hip(t), 0.0, 0.0]).collect()),
            (lower, swing(phase).map(|t| [knee(t), 0.0, 0.0]).collect()),
            (foot, swing(phase).map(|t| [-hip(t) - knee(t), 0.0, 0.0]).collect()),
        ]
    })
    .collect();
    // The hips sink when the legs are apart.
    let hips = swing(0.0).map(|t| [0.0, 1.0 - 0.9 * (1.0 - hip(t).to_radians().cos()), 0.0]).collect();
    let walk = Motion { bones, hips, seconds: 1.0, ..Motion::default() }.load();
    each(|name, size, vrm| {
        let rest = |b| vrm.humanoid.rest_position(b).unwrap();
        let leg = rest(Bone::LeftUpperLeg).y - rest(Bone::LeftFoot).y;
        // As fast as the feet go back, but not quite.
        let speed = leg * 22f32.to_radians().sin() * 4.0 * 1.07;
        let measure = |feet: Option<Feet>, speed: f32| {
            let (mut vrm, mut animator) = (vrm.clone(), Animator::new());
            vrm.limbs.feet = feet;
            animator.play(0, walk.clone(), Play::default());
            let ahead = vrm.nodes.placement.rotation * Vec3::Z;
            let bones = [Bone::LeftFoot, Bone::RightFoot];
            let (mut slid, mut fastest) = (0.0f32, 0.0f32);
            for frame in 0..360 {
                vrm.nodes.placement.translation += ahead * speed * size * DT;
                let before = bones.map(|b| at(&vrm, b));
                animator.update(DT, &mut vrm);
                vrm.update(DT);
                if frame > 60 {
                    for ((bone, old), phase) in bones.into_iter().zip(before).zip([0.0, 0.5]) {
                        let step = at(&vrm, bone) - old;
                        fastest = fastest.max(step.length() / size);
                        if (0.06..0.46).contains(&((frame as f32 * DT + phase) % 1.0)) {
                            slid += step.with_y(0.0).length() / size / 10.0;
                        }
                    }
                }
            }
            (slid, fastest)
        };
        let (off, on) = (measure(None, speed), measure(Some(Feet::default()), speed));
        let (spot_off, spot_on) = (measure(None, 0.0), measure(Some(Feet::default()), 0.0));
        println!(
            "{name} x{size}: slides {off:.3?} to {on:.3?} m per step; on the spot {spot_off:.3?} to {spot_on:.3?}"
        );
        assert!(off.0 > 0.03 && on.0 < 1e-4 && on.1 < off.1 * 1.05);
        assert!(spot_on.1 < spot_off.1 * 1.05 && spot_on.0 > spot_off.0 * 0.95);
    });
}

#[test]
fn after_a_jump_the_feet_are_on_the_new_ground_at_once() {
    each(|name, size, mut vrm| {
        vrm.limbs.feet = Some(Feet::default());
        run(&mut vrm, 0.5);
        vrm.nodes.placement.translation.x += 5.0 * size;
        let height = vrm.nodes.placement.translation.y + 0.1 * size;
        vrm.reset_springs();
        vrm.update_on(DT, |p| Some(Ground { point: p.with_y(height), normal: Vec3::Y }));
        let off = at(&vrm, Bone::LeftFoot).y
            - height
            - vrm.humanoid.rest_position(Bone::LeftFoot).unwrap().y * size;
        assert!(off.abs() < 0.002 * size, "{name} x{size}: {off}");
    });
}
