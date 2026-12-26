//! Times the animator with 52 bones and 61 keys each, and planted feet with two
//! reaching hands, and life without an animation. Run it in release mode:
//! `cargo run --release --example animation_cost avatars/sample-b.vrm`
use std::{hint::black_box, sync::Arc, time::Instant};

use oxivrm::{Animation, Animator, Feet, Goal, Life, Limb, Limbs, Mask, Play, Vrm, glam::Vec3};

#[path = "../tests/common/mod.rs"]
mod common;

fn main() {
    let path = std::env::args().nth(1).expect("pass a .vrm file");
    let mut vrm = Vrm::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let motion = |shift: usize| -> Arc<Animation> {
        let bones = oxivrm::Bone::ALL.iter().filter(|b| !b.name().contains("Eye") && b.name() != "jaw");
        let bones = bones.enumerate().map(|(i, bone)| {
            let key = |k: usize| {
                let mut angles = [0.0; 3];
                angles[i % 3] = 10.0 * (k as f32 / 30.0 * std::f32::consts::PI + (i + shift) as f32).sin();
                angles
            };
            (bone.name(), (0..=60).map(key).collect())
        });
        common::Motion { bones: bones.collect(), seconds: 2.0, ..Default::default() }.load()
    };
    for layers in [1u8, 3] {
        let mut animator = Animator::new();
        for layer in 0..layers {
            animator.play(
                layer,
                motion(layer as usize),
                Play { fade: 0.0, mask: Mask::ALL, ..Play::default() },
            );
            if layer > 0 {
                animator.set_strength(layer, 0.5);
            }
        }
        let frames = 100_000;
        (0..frames / 5).for_each(|_| animator.update(1.0 / 60.0, &mut vrm));
        let start = Instant::now();
        for _ in 0..frames {
            animator.update(1.0 / 60.0, &mut vrm);
            black_box(&vrm.humanoid);
        }
        println!("{layers} layers: {:.1} µs per frame", start.elapsed().as_secs_f64() * 1e6 / frames as f64);
    }
    let frames = 100_000;
    let time = |vrm: &mut Vrm| {
        let start = Instant::now();
        (0..frames).for_each(|_| vrm.update(1.0 / 60.0));
        start.elapsed().as_secs_f64() * 1e6 / frames as f64
    };
    vrm.humanoid.reset_pose();
    let without = time(&mut vrm);
    vrm.limbs.feet = Some(Feet::default());
    let feet = time(&mut vrm);
    for hand in [Limb::LeftHand, Limb::RightHand] {
        vrm.limbs.reach(hand, Goal::at(Vec3::new(0.0, 1.1, 0.35)), 0.3);
    }
    let all = time(&mut vrm);
    println!("feet: {:.1} µs per frame, with both hands: {:.1} µs", feet - without, all - without);
    vrm.limbs = Limbs::default();
    vrm.life = Some(Life::default());
    println!("life, and the hair and clothes that it keeps moving: {:.1} µs", time(&mut vrm) - without);
}
