//! Animation controls, gaze and face, tested on real avatars.

mod common;

use common::*;
use oxivrm::{
    glam::*,
    serde_json::{self, json},
    *,
};

const DT: f32 = 1.0 / 60.0;
const AVATARS: [&str; 3] = [SAMPLE_B, SAMPLE_0X, SAMPLE_A];

fn load(name: &str) -> Option<Vrm> {
    avatar(name).map(|bytes| Vrm::from_slice(&bytes).unwrap())
}

fn hold(bones: &[(&'static str, [f32; 3])]) -> std::sync::Arc<Animation> {
    let bones = bones.iter().map(|(bone, angles)| (*bone, vec![*angles; 2])).collect();
    Motion { bones, seconds: 2.0, ..Motion::default() }.load()
}

fn angles(vrm: &Vrm, bone: Bone) -> Vec3 {
    vrm.humanoid.rotation(bone).to_scaled_axis().map(f32::to_degrees)
}

fn world(vrm: &Vrm, bone: Bone) -> Quat {
    vrm.nodes[vrm.humanoid.node(bone).unwrap()].world_rotation()
}

const NOW: Play =
    Play { fade: 0.0, speed: 1.0, repeat: Repeat::Loop, mask: Mask::ALL, blend: Blend::Replace };

#[test]
fn a_changed_mind_does_not_make_the_arm_jump() {
    for name in AVATARS {
        let Some(mut vrm) = load(name) else { return };
        let (low, high) =
            (hold(&[("rightUpperArm", [0.0; 3])]), hold(&[("rightUpperArm", [0.0, 0.0, 90.0])]));
        let mut animator = Animator::new();
        animator.play(0, low.clone(), NOW);
        animator.update(DT, &mut vrm);
        animator.play(0, high, Play { fade: 0.4, ..NOW });
        let (mut last, mut fastest) = (0.0, 0.0f32);
        for frame in 0..90 {
            if frame == 12 {
                assert!(last > 45.0);
                animator.play(0, low.clone(), Play { fade: 0.4, ..NOW });
            }
            animator.update(DT, &mut vrm);
            let now = angles(&vrm, Bone::RightUpperArm).z;
            fastest = fastest.max((now - last).abs());
            last = now;
        }
        println!("{name}: at most {fastest:.1} degrees per frame, ends at {last:.3}");
        assert!(fastest < 10.0 && last.abs() < 0.01);
    }
}

#[test]
fn transitions_are_the_same_at_any_frame_rate() {
    let Some(vrm) = load(SAMPLE_B) else { return };
    let sweep = |from, to| {
        let bones = vec![("rightUpperArm", vec![[0.0, 0.0, from], [0.0, 0.0, to]])];
        Motion { bones, seconds: 1.0, ..Motion::default() }.load()
    };
    let results = [30, 60, 240].map(|fps| {
        let (mut vrm, mut animator) = (vrm.clone(), Animator::new());
        animator.play(0, sweep(0.0, 40.0), NOW);
        (0..fps / 2).for_each(|_| animator.update(1.0 / fps as f32, &mut vrm));
        animator.play(0, sweep(90.0, 60.0), Play { fade: 0.4, ..NOW });
        (0..fps / 5).for_each(|_| animator.update(1.0 / fps as f32, &mut vrm));
        angles(&vrm, Bone::RightUpperArm).z
    });
    println!("{results:?}");
    assert!((results[0] - results[2]).abs() < 0.05 && (results[1] - results[2]).abs() < 0.05);
}

#[test]
fn a_loop_that_does_not_meet_itself_is_smoothed() {
    let Some(mut vrm) = load(SAMPLE_B) else { return };
    let bones = vec![("rightUpperArm", vec![[0.0; 3], [0.0, 0.0, 40.0]])];
    let motion = Motion { bones, seconds: 1.0, ..Motion::default() }.load();
    let mut animator = Animator::new();
    animator.play(0, motion, Play { fade: 0.3, ..NOW });
    let (mut last, mut fastest, mut loops) = (0.0, 0.0f32, 0);
    for _ in 0..200 {
        animator.update(DT, &mut vrm);
        loops += animator.events().iter().filter(|e| **e == Event::Looped(0)).count();
        let now = angles(&vrm, Bone::RightUpperArm).z;
        fastest = fastest.max((now - last).abs());
        last = now;
    }
    println!("at most {fastest:.1} degrees per frame");
    assert!(fastest < 6.0 && loops == 3, "{loops} loops");
}

#[test]
fn a_wave_leaves_the_rest_of_the_body_alone() {
    for name in AVATARS {
        let Some(mut vrm) = load(name) else { return };
        let idle = hold(&[
            ("rightUpperArm", [0.0, 0.0, 70.0]),
            ("spine", [0.0; 3]),
            ("leftUpperLeg", [5.0, 0.0, 0.0]),
        ]);
        let wave = hold(&[
            ("rightUpperArm", [0.0, 0.0, -60.0]),
            ("spine", [30.0, 0.0, 0.0]),
            ("upperChest", [20.0, 0.0, 0.0]),
            ("leftUpperLeg", [30.0, 0.0, 0.0]),
        ]);
        let mut animator = Animator::new();
        animator.play(0, idle, NOW);
        animator.play(1, wave, Play { fade: 0.2, mask: Mask::RIGHT_ARM, ..NOW });
        (0..30).for_each(|_| animator.update(DT, &mut vrm));
        assert!(angles(&vrm, Bone::RightUpperArm).abs_diff_eq(Vec3::Z * -60.0, 0.01), "{name}");
        assert!(angles(&vrm, Bone::Spine).length() < 0.01);
        assert!((angles(&vrm, Bone::LeftUpperLeg).x - 5.0).abs() < 0.01);
        animator.stop(1, 0.2);
        (0..30).for_each(|_| animator.update(DT, &mut vrm));
        assert!((angles(&vrm, Bone::RightUpperArm).z - 70.0).abs() < 0.01);
    }
}

#[test]
fn a_missing_bone_does_not_tilt_the_head() {
    for name in AVATARS {
        let Some(mut vrm) = load(name) else { return };
        let level = world(&vrm, Bone::Head);
        let bend = |x| [x, 0.0, 0.0];
        let motion = hold(&[
            ("spine", bend(10.0)),
            ("chest", bend(10.0)),
            ("upperChest", bend(20.0)),
            ("head", bend(-40.0)),
        ]);
        let mut animator = Animator::new();
        animator.play(0, motion, NOW);
        animator.update(DT, &mut vrm);
        vrm.update(DT);
        let tilt = world(&vrm, Bone::Head).angle_between(level).to_degrees();
        println!("{name}: {tilt:.2} degrees, upper chest: {}", vrm.humanoid.node(Bone::UpperChest).is_some());
        assert!(tilt < 0.1);
    }
}

#[test]
fn added_movement_sits_on_top_and_can_be_covered() {
    let Some(mut vrm) = load(SAMPLE_B) else { return };
    let pose = hold(&[("chest", [20.0, 0.0, 0.0])]);
    // Starts at 7 degrees, of which nothing may be added.
    let bones = vec![("chest", vec![[7.0, 0.0, 0.0], [10.0, 0.0, 0.0]])];
    let hips = vec![[0.0, 1.0, 0.0], [0.0, 1.1, 0.0]];
    let breath =
        Motion { bones, hips, faces: vec![("happy", vec![0.1, 0.4])], seconds: 1.0, ..Motion::default() }
            .load();
    let rest = vrm.humanoid.hips_position();
    let mut animator = Animator::new();
    animator.play(0, pose.clone(), NOW);
    animator.play(1, breath, Play { blend: Blend::Add, repeat: Repeat::Hold, ..NOW });
    animator.update(0.0, &mut vrm);
    assert!((angles(&vrm, Bone::Chest).x - 20.0).abs() < 0.01);
    animator.update(2.0, &mut vrm);
    vrm.update(0.0);
    assert!(animator.events().contains(&Event::Ended(1)));
    assert!((angles(&vrm, Bone::Chest).x - 23.0).abs() < 0.01);
    assert!((vrm.humanoid.hips_position() - rest).abs_diff_eq(Vec3::Y * 0.1 * rest.y, 1e-4));
    assert!((vrm.expressions.weight("happy").unwrap() - 0.3).abs() < 1e-3);
    animator.play(2, pose, NOW);
    animator.update(DT, &mut vrm);
    assert!((angles(&vrm, Bone::Chest).x - 20.0).abs() < 0.01);
}

#[test]
fn animations_play_backwards_once_and_say_when_they_end() {
    let Some(mut vrm) = load(SAMPLE_B) else { return };
    let bones = vec![("head", vec![[0.0; 3], [0.0, 40.0, 0.0]])];
    let motion = Motion { bones, seconds: 1.0, ..Motion::default() }.load();
    let mut animator = Animator::new();
    animator.play(3, motion, Play { fade: 0.2, speed: -1.0, repeat: Repeat::Once, ..Play::default() });
    let mut ended = None;
    for frame in 1..=70 {
        animator.update(DT, &mut vrm);
        if frame == 30 {
            assert!((angles(&vrm, Bone::Head).y - 20.0).abs() < 0.1);
        }
        if animator.events().contains(&Event::Ended(3)) {
            assert_eq!(ended.replace(frame), None, "ended twice");
        }
    }
    assert!((47..=49).contains(&ended.unwrap()) && animator.time(3).is_none());
    assert!(angles(&vrm, Bone::Head).length() < 1e-3);
}

/// Where the eyes point compared with the straight line to a target, in degrees.
fn miss(vrm: &Vrm, rest: Quat, target: Vec3) -> f32 {
    let node = vrm.humanoid.node(Bone::Head).unwrap();
    let eyes = vrm.nodes[node].world().transform_point3(vrm.look_at.as_ref().unwrap().offset_from_head);
    let eye = world(vrm, Bone::LeftEye) * rest.inverse() * Vec3::Z;
    eye.angle_between(target - eyes).to_degrees()
}

#[test]
fn eyes_and_head_reach_the_target_together() {
    for name in [SAMPLE_B, SAMPLE_0X] {
        let Some(mut vrm) = load(name) else { return };
        let (eye_rest, head_rest) = (world(&vrm, Bone::LeftEye), world(&vrm, Bone::Head));
        let look = vrm.look_at.as_mut().unwrap();
        let exact = RangeMap { input_max: 90.0, output_scale: 90.0 };
        (look.inner, look.outer, look.up, look.down) = (exact, exact, exact, exact);
        look.follow = Some(Follow::default());
        // The head is also animated, which must not throw the gaze off.
        let nod = Quat::from_euler(EulerRot::YXZ, -0.2, 0.25, 0.1);
        vrm.humanoid.set_rotation(Bone::Head, nod);
        vrm.humanoid.set_rotation(Bone::Neck, Quat::from_rotation_z(0.2));
        let target = Vec3::new(20.0, 8.0, 20.0);
        vrm.look_at_point(target);
        let (mut last, mut fastest) = (world(&vrm, Bone::Head), 0.0f32);
        for frame in 0..180 {
            vrm.update(DT);
            let head = world(&vrm, Bone::Head);
            if frame > 0 {
                fastest = fastest.max(head.angle_between(last).to_degrees());
            }
            last = head;
        }
        let forward = |q: Quat| q * head_rest.inverse() * Vec3::Z;
        let before = Quat::from_rotation_z(0.2) * nod * Vec3::Z;
        let turned = forward(last).angle_between(before).to_degrees();
        let off = miss(&vrm, eye_rest, target);
        println!("{name}: head turned {turned:.1}, at most {fastest:.1} per frame, eyes miss by {off:.2}");
        assert!(turned > 20.0 && fastest < 6.0 && off < 0.6);
        assert!(vrm.humanoid.rotation(Bone::Head).angle_between(nod) < 1e-3, "the pose must not change");

        // Letting go brings everything back to where the pose has it.
        vrm.look_at.as_mut().unwrap().gaze = Gaze::Free;
        (0..240).for_each(|_| vrm.update(DT));
        assert!(forward(world(&vrm, Bone::Head)).angle_between(before) < 1e-2);
        assert!(angles(&vrm, Bone::LeftEye).length() < 0.1);
    }
}

#[test]
fn a_target_that_passes_behind_does_not_whip_the_head() {
    let Some(mut vrm) = load(SAMPLE_B) else { return };
    vrm.look_at.as_mut().unwrap().follow = Some(Follow::default());
    let (mut last, mut fastest) = (None::<Quat>, 0.0f32);
    for frame in 0..900 {
        let angle = 0.7 + frame as f32 * DT * 0.6;
        vrm.look_at_point(Vec3::new(angle.sin() * 5.0, 1.4, angle.cos() * 5.0));
        vrm.update(DT);
        let head = world(&vrm, Bone::Head);
        fastest = fastest.max(last.map_or(0.0, |last| head.angle_between(last).to_degrees()));
        last = Some(head);
    }
    println!("at most {fastest:.1} degrees per frame");
    assert!(fastest < 5.0);
}

#[test]
fn an_animated_gaze_blends_with_a_target() {
    // Sample A moves its eyes with expressions, the other one with bones.
    for name in [SAMPLE_B, SAMPLE_A] {
        let Some(mut vrm) = load(name) else { return };
        let motion = Motion { gaze: vec![-30.0; 2], seconds: 1.0, ..Motion::default() }.load();
        let look = vrm.look_at.as_mut().unwrap();
        look.outer = RangeMap { input_max: 90.0, output_scale: if name == SAMPLE_A { 1.0 } else { 90.0 } };
        look.inner = look.outer;
        let mut animator = Animator::new();
        animator.play(0, motion, NOW);
        let mut yaw = |gaze, strength| {
            let look = vrm.look_at.as_mut().unwrap();
            (look.gaze, look.strength) = (gaze, strength);
            animator.update(DT, &mut vrm);
            vrm.update(DT);
            let weight = |name| vrm.expressions.weight(name).unwrap() * 90.0;
            match name {
                SAMPLE_A => weight("lookLeft") - weight("lookRight"),
                _ => angles(&vrm, Bone::LeftEye).y,
            }
        };
        let left = Gaze::Angles { yaw: 40.0, pitch: 0.0 };
        for (gaze, strength, expected) in
            [(Gaze::Free, 1.0, -30.0), (left, 1.0, 40.0), (left, 0.5, 5.0), (left, 0.0, -30.0)]
        {
            let got = yaw(gaze, strength);
            assert!((got - expected).abs() < 0.1, "{name}: {got} instead of {expected}");
        }
    }
}

#[test]
fn the_app_wins_over_an_animated_face_until_it_lets_go() {
    let Some(mut vrm) = load(SAMPLE_0X) else { return };
    for keys in [vec![0.8, 0.8], vec![0.6, 0.8]] {
        let motion = Motion { faces: vec![("happy", keys)], seconds: 0.01, ..Motion::default() }.load();
        let mut animator = Animator::new();
        animator.play(0, motion, Play { repeat: Repeat::Hold, ..NOW });
        let mut frames = |vrm: &mut Vrm, count| {
            for _ in 0..count {
                animator.update(DT, vrm);
                vrm.update(DT);
            }
            vrm.expressions.weight("happy").unwrap()
        };
        assert!((frames(&mut vrm, 1) - 0.8).abs() < 1e-3);
        vrm.expressions.set(Preset::Happy, 0.1);
        assert_eq!(frames(&mut vrm, 5), 0.1);
        vrm.expressions.set(Preset::Happy, 0.0);
        assert_eq!(frames(&mut vrm, 5), 0.0);
        vrm.expressions.release(Preset::Happy, 0.5);
        assert!((frames(&mut vrm, 15) - 0.4).abs() < 0.01);
        assert!((frames(&mut vrm, 30) - 0.8).abs() < 1e-3);
        vrm.expressions.fade(Preset::Happy, 0.2, 0.5);
        assert!((frames(&mut vrm, 15) - 0.5).abs() < 0.01);
        assert!((frames(&mut vrm, 30) - 0.2).abs() < 1e-3);
        vrm.expressions.reset();
    }
}

#[test]
fn speech_moves_the_mouth_and_gives_it_back() {
    let Some(mut vrm) = load(SAMPLE_B) else { return };
    let cue = |start, end, shape| MouthCue { start, end, shape, strength: 1.0 };
    let cues = [cue(0.0, 0.2, Preset::Aa), cue(0.2, 0.4, Preset::Oh)];
    vrm.expressions.set(Preset::Ee, 0.5);
    let weight = |vrm: &Vrm, preset| vrm.expressions.weight(preset).unwrap();
    let mut widest = 0.0f32;
    for frame in 0..24 {
        vrm.expressions.mouth.follow(&cues, frame as f32 * DT);
        vrm.update(DT);
        if frame == 9 {
            assert!(weight(&vrm, Preset::Aa) > 0.9 && weight(&vrm, Preset::Ee) < 0.05);
        }
        if frame > 6 {
            let vowels = [Preset::Aa, Preset::Ih, Preset::Ou, Preset::Ee, Preset::Oh];
            widest = widest.max(vowels.map(|v| weight(&vrm, v)).iter().sum());
        }
    }
    assert!(widest <= 1.001, "{widest}");
    (0..40).for_each(|_| vrm.update(DT));
    assert_eq!((weight(&vrm, Preset::Aa), weight(&vrm, Preset::Ee)), (0.0, 0.5));
    vrm.expressions.mouth.speak([f32::NAN, 5.0, -1.0, 5.0, 0.0]);
    vrm.update(1.0);
    assert!((weight(&vrm, Preset::Ih) - 0.5).abs() < 1e-3);
}

#[test]
fn blinking_closes_the_eyes_now_and_then() {
    let Some(vrm) = load(SAMPLE_B) else { return };
    let blinks = |seed, fps: u32| {
        let mut vrm = vrm.clone();
        vrm.expressions.blinking = Some(Blinking::new(seed));
        let (mut starts, mut was, mut most) = (Vec::new(), 0.0, 0.0f32);
        for frame in 0..60 * fps {
            vrm.update(1.0 / fps as f32);
            let now = vrm.expressions.weight(Preset::Blink).unwrap();
            if was == 0.0 && now > 0.0 {
                starts.push(frame as f32 / fps as f32);
            }
            (was, most) = (now, most.max(now));
        }
        assert!(most > 0.99, "only {most} closed at {fps} fps");
        starts
    };
    let starts = blinks(1, 60);
    println!("{starts:.1?}");
    assert!((10..=30).contains(&starts.len()));
    assert_eq!(starts, blinks(1, 60));
    assert_ne!(starts, blinks(2, 60));
}

#[test]
fn setting_a_weight_that_is_already_there_is_harmless() {
    let Some(bytes) = avatar(SAMPLE_0X) else { return };
    let mut vrm = Vrm::from_slice(&bytes).unwrap();
    for (weight, seconds) in [(0.0, 0.0), (0.0, 0.3), (0.5, 0.0), (0.5, 0.0), (0.5, f32::NAN)] {
        assert!(vrm.expressions.fade(Preset::Aa, weight, seconds));
        vrm.update(1.0 / 60.0);
        assert_eq!(vrm.expressions.weight(Preset::Aa), Some(weight));
    }
}

#[test]
fn an_app_finds_its_own_data_in_an_animation() {
    let load = |extras| Motion { gaze: vec![0.0; 2], seconds: 1.0, extras, ..Motion::default() }.load();
    let events = json!({ "pour": [0.4, 1.25], "note": null });
    assert_eq!(load([events.clone(), json!(1)]).extras["pour"][1], 1.25);
    assert_eq!(load([json!(null), events.clone()]).extras, events);
    assert!(load(Default::default()).extras.is_null());
}

#[test]
fn a_clip_shorter_than_its_fade_still_shows() {
    let Some(mut vrm) = load(SAMPLE_B) else { return };
    let nod = |angle| Motion {
        bones: vec![("head", vec![[0.0, angle, 0.0]; 2])],
        seconds: 0.2,
        ..Motion::default()
    };
    let mut animator = Animator::new();
    animator.play(0, nod(40.0).load(), Play { repeat: Repeat::Once, ..Play::default() });
    let mut turns = vec![0.0];
    for _ in 0..30 {
        animator.update(DT, &mut vrm);
        turns.push(angles(&vrm, Bone::Head).y);
    }
    let peak = turns.iter().copied().fold(0.0, f32::max);
    let fastest = turns.windows(2).map(|t| (t[1] - t[0]).abs()).fold(0.0, f32::max);
    assert!(peak > 35.0, "turned only {peak} degrees");
    assert!(fastest < 15.0, "jumped {fastest} degrees in a frame");
    assert!(animator.time(0).is_none() && turns.last().unwrap().abs() < 1e-3);
}

#[test]
fn seeking_back_from_the_end_brings_a_clip_back() {
    let Some(mut vrm) = load(SAMPLE_B) else { return };
    let mut animator = Animator::new();
    let clip = hold(&[("head", [0.0, 40.0, 0.0])]);
    animator.play(0, clip, Play { fade: 0.5, repeat: Repeat::Once, ..Play::default() });
    let mut run = |animator: &mut Animator, frames: usize| {
        (0..frames).filter(|_| (animator.update(DT, &mut vrm), !animator.events().is_empty()).1).count()
    };
    assert_eq!(run(&mut animator, 105), 1, "it starts to fade out after 1.5 s");
    animator.seek(0, 0.5);
    assert_eq!(run(&mut animator, 45), 0);
    assert!(animator.time(0).is_some_and(|t| (t - 1.25).abs() < 0.02), "it stopped");
    assert_eq!(run(&mut animator, 60), 1, "it ends once more");
    assert!(animator.time(0).is_none());
    assert!(angles(&vrm, Bone::Head).length() < 1e-3);
}

#[test]
fn a_repeated_time_is_a_sudden_change() {
    let Some(mut vrm) = load(SAMPLE_B) else { return };
    let motion = |times| Motion {
        bones: vec![("head", vec![[0.0; 3], [0.0; 3], [0.0, 40.0, 0.0], [0.0, 40.0, 0.0]])],
        times,
        ..Motion::default()
    };
    let mut animator = Animator::new();
    animator.play(0, motion(vec![0.0, 1.0, 1.0, 2.0]).load(), NOW);
    animator.update(0.0, &mut vrm);
    for (time, turn) in [(0.99, 0.0), (1.0, 40.0), (1.5, 40.0)] {
        animator.seek(0, time);
        animator.update(0.0, &mut vrm);
        assert!((angles(&vrm, Bone::Head).y - turn).abs() < 0.01, "at {time} s");
    }
    assert!(Animation::from_slice(&motion(vec![0.0, 1.0, 0.9, 2.0]).bytes()).is_err());
}

#[test]
fn the_app_moves_any_morph_and_hands_it_back() {
    for name in AVATARS {
        let Some(mut vrm) = load(name) else { return };
        let known = vrm.expressions.morphs().to_vec();
        assert!(!known.is_empty() && known.iter().all(|m| m.name.is_some()), "{name} names all of them");
        let used = |m: &Morph| {
            let mut binds = vrm.expressions.list().iter().flat_map(|e| &e.morphs);
            binds.any(|b| (b.node, b.index) == (m.node, m.index))
        };
        let free = known.iter().find(|m| !used(m)).expect("a morph that no expression uses").clone();
        let bind = vrm.expressions.get_mut(Preset::Aa).unwrap().morphs[0];
        let mouth = known.iter().find(|m| (m.node, m.index) == (bind.node, bind.index)).unwrap().clone();
        let at = |vrm: &Vrm, m: &Morph| vrm.expressions.morph_weights(m.node)[m.index];
        let rest = at(&vrm, &free);

        vrm.expressions.set(Preset::Aa, 1.0);
        assert!(vrm.expressions.set_morph(free.name.as_deref().unwrap(), 0.6));
        assert!(vrm.expressions.set_morph(mouth.name.as_deref().unwrap(), -0.2));
        vrm.update(DT);
        assert_eq!((at(&vrm, &free), at(&vrm, &mouth)), (0.6, -0.2), "{name}");

        vrm.expressions.set_morph(mouth.name.as_deref().unwrap(), None);
        vrm.expressions.set_morph_at(free.node, free.index, f32::NAN);
        vrm.update(DT);
        assert_eq!((at(&vrm, &free), at(&vrm, &mouth)), (0.0, bind.weight), "{name}");

        vrm.expressions.set_morph_at(free.node, free.index, 1.0);
        vrm.expressions.reset();
        vrm.update(DT);
        assert_eq!((at(&vrm, &free), at(&vrm, &mouth)), (rest, 0.0), "{name}");
        assert!(!vrm.expressions.set_morph("no such morph", 1.0));
        assert!(!vrm.expressions.set_morph_at(free.node, 10_000, 1.0));
        assert!(!vrm.expressions.set_morph_at(usize::MAX, 0, 1.0));
    }
}

#[test]
fn added_expressions_work_like_those_from_the_file() {
    let Some(mut vrm) = load(SAMPLE_B) else { return };
    let (first, second) = (vrm.expressions.morphs()[0].clone(), vrm.expressions.morphs()[1].clone());
    let own = |name: &str, morph: &Morph| Expression {
        name: name.into(),
        morphs: vec![MorphBind { node: morph.node, index: morph.index, weight: 0.5 }],
        ..Expression::default()
    };
    let shown = |vrm: &Vrm, m: &Morph| vrm.expressions.morph_weights(m.node)[m.index];
    // The animation already plays when the expression arrives, once replacing and once adding.
    let motion = Motion { faces: vec![("pout", vec![0.2, 0.8])], seconds: 1.0, ..Motion::default() }.load();
    for (blend, expected) in [(Blend::Replace, 0.5), (Blend::Add, 0.3)] {
        let mut vrm = vrm.clone();
        let mut animator = Animator::new();
        animator.play(0, motion.clone(), Play { blend, ..NOW });
        for frame in 0..30 {
            if frame == 10 {
                vrm.expressions.add(own("pout", &first));
            }
            animator.update(DT, &mut vrm);
            vrm.update(DT);
        }
        let weight = vrm.expressions.weight("pout").unwrap();
        assert!((weight - expected).abs() < 1e-3, "{blend:?}: {weight}");
        assert!((shown(&vrm, &first) - 0.5 * weight).abs() < 1e-6);
    }

    // One with a known name takes over its role, and one that is replaced keeps its weight.
    let count = vrm.expressions.list().len();
    vrm.expressions.set(Preset::Blink, 1.0);
    vrm.expressions.add(own("blink", &second));
    assert_eq!(vrm.expressions.list().len(), count);
    let blink = vrm.expressions.get_mut(Preset::Blink).unwrap();
    assert_eq!((blink.preset, blink.group), (Some(Preset::Blink), Some(Group::Blink)));
    vrm.update(DT);
    assert_eq!(shown(&vrm, &second), 0.5);
}

#[test]
fn avatars_keep_the_notes_of_an_app() {
    let load = |scene: serde_json::Value, file: serde_json::Value| {
        let json = json!({ "asset": { "version": "2.0" }, "nodes": [{}], "extras": file, "scene": 1,
            "scenes": [{ "extras": "of another scene" }, { "nodes": [0], "extras": scene }],
            "extensions": { "VRMC_vrm": { "specVersion": "1.0",
                "humanoid": { "humanBones": { "hips": { "node": 0 } } } } } });
        Vrm::from_slice(json.to_string().as_bytes()).unwrap().extras
    };
    let notes = json!({ "outfit": "winter" });
    assert_eq!(load(notes.clone(), json!(1)), notes);
    assert_eq!(load(json!(null), notes.clone()), notes);
    assert!(load(json!(null), json!(null)).is_null());
}
