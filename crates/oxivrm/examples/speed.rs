//! Measures the time per frame on avatars given as arguments.
//!
//! `cargo run --release --example speed -- avatars/*.vrm`

use std::time::Instant;

use oxivrm::{Bone, Preset, Vrm, glam::*};

const FRAMES: u32 = 6000;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path)?;
        let start = Instant::now();
        let mut vrm = Vrm::from_slice(&bytes)?;
        let load = start.elapsed();
        vrm.look_at_point(Vec3::new(0.7, 1.9, 1.2));
        let mut times = Vec::new();
        for frame in 0..FRAMES * 2 {
            let angle = 0.6 * (frame as f32 / 60.0 * 8.0).sin();
            let start = Instant::now();
            vrm.humanoid.set_rotation(Bone::Head, Quat::from_rotation_y(angle));
            vrm.expressions.set(Preset::Aa, angle.abs());
            vrm.update(1.0 / 60.0);
            times.push(start.elapsed().as_secs_f64() * 1e6);
        }
        // The first half only warms up.
        let mut times = times.split_off(FRAMES as usize);
        times.sort_by(f64::total_cmp);
        let at = |part: f64| times[(times.len() as f64 * part) as usize];
        let (nodes, joints) = (vrm.nodes.len(), vrm.springs.joints().len());
        println!(
            "{path}: {nodes} nodes, {joints} spring joints, load {:.1} ms, frame {:.1} us median, {:.1} us at the 99th percentile",
            load.as_secs_f64() * 1e3,
            at(0.5),
            at(0.99)
        );
    }
    Ok(())
}
