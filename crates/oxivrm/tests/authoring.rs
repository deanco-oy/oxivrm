//! Animations that are built from keys, recorded and saved.

mod common;

use common::*;
use oxivrm::{glam::*, *};
use serde_json::json;

const DT: f32 = 1.0 / 60.0;
const AVATARS: [&str; 3] = [SAMPLE_B, SAMPLE_0X, SAMPLE_A];
const NOW: Play =
    Play { fade: 0.0, speed: 1.0, repeat: Repeat::Hold, mask: Mask::ALL, blend: Blend::Replace };

fn load(name: &str) -> Option<Vrm> {
    avatar(name).map(|bytes| Vrm::from_slice(&bytes).unwrap())
}

/// The avatar as it is `time` seconds into the animation.
fn shown(avatar: &Vrm, animation: &Animation, time: f32) -> Vrm {
    let mut avatar = avatar.clone();
    let mut animator = Animator::new();
    animator.play(0, std::sync::Arc::new(animation.clone()), NOW);
    animator.update(time, &mut avatar);
    avatar.update(0.0);
    avatar
}

/// The largest distance between the same bones, in meters, and between the same expressions.
fn difference(a: &Vrm, b: &Vrm) -> (f32, f32) {
    let bone = |vrm: &Vrm, bone| {
        let (position, _) = vrm.humanoid.world(&vrm.nodes, bone).unwrap();
        let placement = vrm.nodes.placement;
        placement.rotation.inverse() * (position - placement.translation) / placement.scale
    };
    let far = Bone::ALL.map(|i| bone(a, i).distance(bone(b, i))).into_iter().fold(0.0, f32::max);
    let faces = a.expressions.effective_weights().into_iter().zip(b.expressions.effective_weights());
    (far, faces.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max))
}

fn raise() -> Animation {
    let mut raise = Animation::default();
    let up = Quat::from_rotation_z(1.0);
    assert!(raise.set_bone(Bone::LeftUpperArm, Curve::Linear, [(0.0, Quat::IDENTITY), (1.0, up)]));
    raise
}

#[test]
fn a_built_animation_plays() {
    for name in AVATARS {
        let Some(avatar) = load(name) else { return };
        let mut animation = raise();
        animation.set_hips(Curve::Linear, [(0.0, Vec3::Y), (2.0, Vec3::new(0.0, 0.5, 1.0))]);
        assert!(animation.set_expression(Preset::Happy, Curve::Step, [(0.0, 0.0), (0.5, 0.75)]));
        animation.set_gaze(Curve::Linear, [(0.0, (0.0, 0.0)), (1.0, (20.0, -10.0))]);
        assert_eq!(animation.duration, 2.0);
        let now = shown(&avatar, &animation, 1.0);
        assert!(now.humanoid.rotation(Bone::LeftUpperArm).angle_between(Quat::from_rotation_z(1.0)) < 1e-3);
        let height = avatar.humanoid.rest_position(Bone::Hips).unwrap().y;
        assert!(now.humanoid.hips_position().distance(Vec3::new(0.0, 0.75, 0.5) * height) < 1e-4);
        assert_eq!(now.expressions.weight(Preset::Happy), Some(0.75));
        assert_eq!(shown(&avatar, &animation, 0.49).expressions.weight(Preset::Happy), Some(0.0));
        // To the left and up, as an app would ask for it.
        let mut asked = avatar.clone();
        asked.look_at.as_mut().unwrap().gaze = Gaze::Angles { yaw: 20.0, pitch: -10.0 };
        asked.update(0.0);
        if avatar.look_at.as_ref().unwrap().kind == LookAtKind::Bone {
            let eye = |vrm: &Vrm| vrm.humanoid.world(&vrm.nodes, Bone::LeftEye).unwrap().1;
            assert!((eye(&asked) * Vec3::Z).x > 0.01 && (eye(&asked) * Vec3::Z).y > 0.0);
            let head = shown(&avatar, &animation, 1.0).humanoid.rotation(Bone::Head);
            assert!((head * eye(&asked)).angle_between(eye(&now)) < 1e-3);
        } else {
            let look = |vrm: &Vrm| vrm.expressions.weight(Preset::LookLeft).unwrap();
            assert!(look(&asked) > 0.0 && (look(&asked) - look(&now)).abs() < 1e-3);
        }
    }
}

#[test]
fn bad_keys_do_no_harm() {
    let turn = Quat::from_rotation_x;
    let mut animation = Animation::default();
    let keys = [
        (1.0, turn(1.0)),
        (f32::NAN, turn(2.0)),
        (0.5, Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0)),
        (-1.0, turn(2.0)),
        (0.0, turn(0.0) * 3.0),
        (0.25, Quat::from_xyzw(0.0, 0.0, 0.0, 0.0)),
    ];
    animation.set_bone(Bone::Head, Curve::Smooth, keys);
    animation.set_expression(Preset::Happy, Curve::Linear, [(0.0, 7.0), (0.5, f32::NAN)]);
    animation.set_hips(Curve::Linear, [(0.0, Vec3::INFINITY)]);
    // Eyes and the expressions that look somewhere belong to the gaze.
    assert!(!animation.set_bone(Bone::LeftEye, Curve::Linear, [(5.0, turn(1.0))]));
    assert!(!animation.set_expression(Preset::LookUp, Curve::Linear, [(5.0, 1.0)]));
    assert!(animation.set_expression("lookSmug", Curve::Linear, [(0.0, 0.5)]));
    assert_eq!(animation.duration, 1.0);
    let file = Gltf::from_slice(&animation.to_vrma()).unwrap();
    assert_eq!(file.json.animations[0].channels.len(), 3);
    let Some(avatar) = load(SAMPLE_B) else { return };
    let now = shown(&avatar, &animation, 1.0);
    assert!(now.humanoid.rotation(Bone::Head).angle_between(turn(1.0)) < 1e-3);
    assert_eq!(now.expressions.weight(Preset::Happy), Some(1.0));
    // No keys take a bone out again.
    animation.set_bone(Bone::Head, Curve::Linear, []);
    assert!(shown(&avatar, &animation, 1.0).humanoid.rotation(Bone::Head) == Quat::IDENTITY);
}

#[test]
fn smooth_keys_do_not_overshoot_and_loop_without_a_stop() {
    let Some(avatar) = load(SAMPLE_B) else { return };
    let weights = |keys: &[(f32, f32)]| {
        let mut animation = Animation::default();
        animation.set_expression(Preset::Happy, Curve::Smooth, keys.iter().copied());
        let at = |time| shown(&avatar, &animation, time).expressions.weight(Preset::Happy).unwrap();
        (0..=200).map(|i| at(animation.duration * i as f32 / 200.0)).collect::<Vec<_>>()
    };
    let hold = weights(&[(0.0, 0.2), (0.1, 0.8), (1.0, 0.8), (1.2, 0.5), (2.0, 0.4)]);
    assert!(hold.iter().all(|w| (0.1999..=0.8001).contains(w)));
    assert!(hold[10..=100].iter().all(|w| (w - 0.8).abs() < 1e-3));
    // It starts slowly.
    assert!(hold[1] - hold[0] < 0.02 && hold[5] - hold[4] > 0.05);
    let wave = weights(&[(0.0, 0.5), (1.0, 1.0), (3.0, 0.0), (4.0, 0.5)]);
    let (start, end) = (wave[1] - wave[0], wave[200] - wave[199]);
    assert!(start > 0.005 && (start - end).abs() < 0.001, "{start} {end}");
}

#[test]
fn saved_animations_come_back_the_same() {
    for name in AVATARS {
        let Some(avatar) = load(name) else { return };
        let mut animation = Animation::default();
        for (i, curve) in [Curve::Linear, Curve::Smooth, Curve::Step].into_iter().enumerate() {
            let turn = |angle| Quat::from_rotation_y(angle) * Quat::from_rotation_x(angle / 2.0);
            let keys = [0.0, 0.8, -0.5, 1.2].into_iter().enumerate();
            let keys = keys.map(|(i, angle)| (i as f32 * 0.5, angle));
            let bone = [Bone::RightUpperArm, Bone::Head, Bone::LeftIndexDistal][i];
            animation.set_bone(bone, curve, keys.clone().map(|(t, angle)| (t, turn(angle))));
            let face = ["happy", "my own", "blink"][i];
            animation.set_expression(face, curve, keys);
        }
        animation.set_hips(Curve::Smooth, [(0.0, Vec3::Y), (1.0, Vec3::new(0.2, 0.7, 0.1)), (1.5, Vec3::Y)]);
        animation.set_gaze(Curve::Smooth, [(0.0, (0.0, 0.0)), (1.0, (20.0, -10.0))]);
        animation.name = Some("Wave \"hello\"".into());
        animation.extras = json!({ "steps": [0.5, 1.0] });
        animation.duration = 2.5;
        let saved = Animation::from_slice(&animation.to_vrma()).unwrap();
        // And once more, with what the file says about the skeleton.
        let again = Animation::from_slice(&saved.to_vrma()).unwrap();
        for saved in [saved, again] {
            assert_eq!((&saved.name, &saved.extras), (&animation.name, &animation.extras));
            assert_eq!(saved.duration, 2.5);
            for i in 0..=50 {
                let time = i as f32 * 0.05;
                let (far, face) =
                    difference(&shown(&avatar, &animation, time), &shown(&avatar, &saved, time));
                assert!(far < 1e-4 && face < 1e-4, "{name} at {time}: {far} m, {face}");
            }
        }
    }
}

#[test]
fn saved_keys_are_in_the_order_that_gltf_wants() {
    let mut jump = Animation::default();
    let keys = [(0.0, 0.0), (0.0, 0.2), (0.5, 0.2), (0.5, 0.9), (0.5, 1.0), (1.0, 1.0)];
    jump.set_expression(Preset::Happy, Curve::Linear, keys);
    for animation in [jump, Animation::default()] {
        let file = Gltf::from_slice(&animation.to_vrma()).unwrap();
        for sampler in &file.json.animations[0].samplers {
            let times = file.read_f32(sampler.input).unwrap();
            assert!(times.windows(2).all(|t| t[0] < t[1]), "{times:?}");
        }
    }
}

#[test]
fn an_empty_animation_can_be_saved() {
    let saved = Animation::from_slice(&Animation::default().to_vrma()).unwrap();
    assert_eq!(saved.duration, 0.0);
}

#[test]
fn files_with_their_own_axes_can_be_saved_again() {
    let (Some(file), Some(avatar)) = (avatar(MOTION), load(SAMPLE_A)) else { return };
    let motion = Animation::from_slice(&file).unwrap();
    let saved = Animation::from_slice(&motion.to_vrma()).unwrap();
    assert_eq!(motion.duration, saved.duration);
    for i in 0..40 {
        let time = motion.duration * i as f32 / 40.0;
        let (far, face) = difference(&shown(&avatar, &motion, time), &shown(&avatar, &saved, time));
        assert!(far < 2e-4 && face < 1e-4, "at {time}: {far} m, {face}");
    }
}

#[test]
fn a_recording_shows_what_happened() {
    let Some(file) = avatar(MOTION) else { return };
    let motion = std::sync::Arc::new(Animation::from_slice(&file).unwrap());
    for name in AVATARS {
        let Some(still) = load(name) else { return };
        let mut avatar = still.clone();
        avatar.nodes.placement = Placement {
            translation: Vec3::new(3.0, 1.0, -2.0),
            rotation: Quat::from_rotation_y(2.0),
            scale: 1.5,
        };
        avatar.expressions.blinking = Some(Blinking::new(3));
        #[cfg(feature = "limbs")]
        {
            avatar.limbs.feet = Some(Feet::default());
            avatar.life = Some(Life::new(3));
        }
        let look_at = avatar.look_at.as_mut().unwrap();
        (look_at.gaze, look_at.follow) = (Gaze::Point(Vec3::new(3.0, 2.0, 5.0)), Some(Follow::default()));
        let mut animator = Animator::new();
        animator.play(0, motion.clone(), Play::default());
        let mut recorder = Recorder::default();
        let mut frames = Vec::new();
        for frame in 0..240 {
            if frame == 60 {
                avatar.expressions.fade(Preset::Happy, 0.7, 0.3);
            }
            animator.update(DT, &mut avatar);
            avatar.update(DT);
            recorder.record(DT, &avatar);
            frames.push(avatar.clone());
        }
        assert!((recorder.seconds() - 239.0 * DT).abs() < 1e-3);
        let recording = recorder.finish();
        assert!((recording.duration - 239.0 * DT).abs() < 1e-3);
        let file = recording.to_vrma();
        let recording = Animation::from_slice(&file).unwrap();
        let (mut far, mut face) = (0.0f32, 0.0f32);
        for (i, frame) in frames.iter().enumerate() {
            let (a, b) = difference(frame, &shown(&still, &recording, i as f32 * DT));
            (far, face) = (far.max(a), face.max(b));
        }
        println!("{name}: {:.2} mm, {face:.4}, {} KB", far * 1000.0, file.len() / 1024);
        assert!(far < 0.002 && face < 0.01, "{name}: {far} m, {face}");
    }
}

#[test]
fn a_recording_plays_on_an_avatar_of_another_size() {
    let (Some(a), Some(b)) = (load(SAMPLE_A), load(SAMPLE_0X)) else { return };
    let mut avatar = a.clone();
    let mut recorder = Recorder::default();
    for frame in 0..30 {
        let rest = avatar.humanoid.rest_position(Bone::Hips).unwrap();
        avatar.humanoid.set_hips_position(rest * (1.0 - frame as f32 * 0.01));
        avatar.update(DT);
        recorder.record(DT, &avatar);
        // Paused frames add nothing.
        recorder.record(0.0, &avatar);
    }
    let recording = recorder.finish();
    let end = shown(&b, &recording, recording.duration).humanoid.hips_position().y;
    let rest = b.humanoid.rest_position(Bone::Hips).unwrap().y;
    assert!((end / rest - 0.71).abs() < 1e-3);
}

#[test]
fn long_recordings_keep_their_time() {
    let json = json!({ "asset": { "version": "2.0" }, "nodes": [{}], "extensions": { "VRMC_vrm": {
        "specVersion": "1.0", "humanoid": { "humanBones": { "hips": { "node": 0 } } },
        "expressions": { "preset": { "happy": {} } } } } });
    let mut avatar = Vrm::from_slice(json.to_string().as_bytes()).unwrap();
    let mut recorder = Recorder::default();
    let (dt, mut still) = (1.0 / 144.0, avatar.clone());
    for frame in 0..=144 * 3600 {
        if frame == 144 * 1800 {
            // Until now it did nothing.
            avatar.expressions.add(Expression { name: "late".into(), ..Expression::default() });
            still = avatar.clone();
            assert!(avatar.expressions.set("late", 1.0));
            avatar.update(0.0);
        }
        recorder.record(dt, &avatar);
    }
    assert!((recorder.seconds() - 3600.0).abs() < 0.01, "{}", recorder.seconds());
    let recording = recorder.finish();
    let late = |time| shown(&still, &recording, time).expressions.weight("late");
    assert_eq!((late(1000.0), late(1700.0), late(1900.0)), (Some(0.0), Some(0.0), Some(1.0)));
}

#[test]
fn a_cut_piece_moves_like_the_whole() {
    let Some(avatar) = load(SAMPLE_B) else { return };
    for curve in [Curve::Linear, Curve::Smooth, Curve::Step] {
        let mut whole = Animation::default();
        let keys = [0.0, 0.8, -0.5, 1.2, 0.3].into_iter().enumerate().map(|(i, v)| (0.5 + i as f32 * 0.5, v));
        let turn = |angle| Quat::from_rotation_y(angle) * Quat::from_rotation_x(angle / 2.0);
        whole.set_bone(Bone::Head, curve, keys.clone().map(|(time, angle)| (time, turn(angle))));
        whole.set_expression("happy", curve, keys.clone());
        whole.set_hips(curve, keys.clone().map(|(time, v)| (time, Vec3::new(v, 1.0, time))));
        whole.duration = 3.0;
        // Between keys, on keys, before the first and after the last one.
        for (start, end) in
            [(0.7, 1.8), (1.0, 2.0), (0.0, 0.3), (0.2, 0.9), (2.2, 2.9), (2.6, 3.0), (0.0, 3.0)]
        {
            let mut piece = whole.clone();
            piece.cut(start, end);
            assert!((piece.duration - (end - start)).abs() < 1e-6);
            // The last moment is left out, because `Step` changes there.
            for i in 0..50 {
                let time = (end - start) * (i as f32 + 0.5) / 50.0;
                let (a, b) = (shown(&avatar, &whole, start + time), shown(&avatar, &piece, time));
                let name = format!("{curve:?} from {start} to {end} at {time}");
                let angle = a.humanoid.rotation(Bone::Head).angle_between(b.humanoid.rotation(Bone::Head));
                assert!(angle < 2e-3, "{name}: {angle}");
                let weight = |vrm: &Vrm| vrm.expressions.weight("happy").unwrap();
                assert!((weight(&a) - weight(&b)).abs() < 1e-4, "{name}");
                assert!(a.humanoid.hips_position().distance(b.humanoid.hips_position()) < 1e-4, "{name}");
            }
            assert_eq!(Animation::from_slice(&piece.to_vrma()).unwrap().duration, piece.duration);
        }
    }
}

#[test]
fn a_cut_ends_before_a_sudden_change() {
    let Some(avatar) = load(SAMPLE_B) else { return };
    let mut jump = Animation::default();
    jump.set_expression("happy", Curve::Linear, [(0.0, 0.2), (1.0, 0.2), (1.0, 0.9), (2.0, 0.9)]);
    let (mut before, mut after) = (jump.clone(), jump.clone());
    before.cut(f32::NEG_INFINITY, 1.0);
    after.cut(1.0, f32::INFINITY);
    let weight = |animation, time| shown(&avatar, animation, time).expressions.weight("happy").unwrap();
    assert!((weight(&before, 1.0) - 0.2).abs() < 1e-5 && (weight(&after, 0.0) - 0.9).abs() < 1e-5);
    before.cut(0.8, 0.2);
    assert_eq!(before.duration, 0.0);
}

#[test]
fn a_walk_can_stay_in_place() {
    let Some(avatar) = load(SAMPLE_B) else { return };
    let height = avatar.humanoid.rest_position(Bone::Hips).unwrap().y;
    for curve in [Curve::Linear, Curve::Smooth] {
        let mut walk = Animation::default();
        let swing = |i: u32| if i % 2 == 0 { 0.03 } else { -0.03 };
        let up = |i: u32| 1.0 + swing(i);
        walk.set_hips(curve, (0..=4).map(|i| (i as f32 * 0.5, Vec3::new(swing(i), up(i), i as f32 * 0.6))));
        assert_eq!(walk.bones().collect::<Vec<_>>(), [Bone::Hips]);
        let (mut still, mut swaying) = (walk.clone(), walk.clone());
        still.stay_in_place(false);
        swaying.stay_in_place(true);
        let mut most = 0.0f32;
        for i in 0..=40 {
            let time = i as f32 * 0.05;
            let at = |animation| shown(&avatar, animation, time).humanoid.hips_position() / height;
            let (a, b, c) = (at(&walk), at(&still), at(&swaying));
            assert!((a.y - b.y).abs() < 1e-5 && (a.y - c.y).abs() < 1e-5);
            assert!(b.x.abs() < 1e-5 && b.z.abs() < 1e-5);
            // It starts and stops softly with `Smooth`, so that much of the way stays.
            assert!(c.z.abs() < if curve == Curve::Linear { 1e-4 } else { 0.1 }, "{curve:?} {time}: {c}");
            most = most.max((a.x - 0.03 - c.x).abs());
        }
        assert!(most < 1e-4, "the sway changed by {most}");
    }
    Animation::default().stay_in_place(true);
}

#[test]
fn an_animation_tells_what_it_moves() {
    let mut animation = raise();
    animation.set_expression("happy", Curve::Linear, [(0.0, 1.0)]);
    let bones: Vec<Bone> = animation.bones().collect();
    assert!(bones.contains(&Bone::LeftUpperArm) && !bones.contains(&Bone::Hips));
    animation.set_hips(Curve::Linear, [(0.0, Vec3::Y)]);
    assert_eq!(animation.bones().next(), Some(Bone::Hips));
    assert_eq!(animation.expressions().collect::<Vec<_>>(), ["happy"]);
}
