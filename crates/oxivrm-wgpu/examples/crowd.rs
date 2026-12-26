//! Draws a crowd and measures it: `crowd avatar.vrm [more.vrm] [count=100] [picture=out.png]
//! [size=1920x1080] [threads=..]`. All but the first avatar of each file are copies.

mod common;

use std::{error::Error, time::Instant};

use oxivrm::{
    Bone, Gltf, Life, Vrm,
    glam::{Quat, Vec3},
};
use oxivrm_wgpu::{Avatar, Camera, Quality, Renderer, Scene, wgpu};

/// How often each crowd has its turn.
const ROUNDS: usize = 3;
/// How many frames they move before the first turn.
const CALM_DOWN: usize = 180;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let option = |name: &str| args.iter().find_map(|a| a.strip_prefix(name)?.strip_prefix('='));
    let files: Vec<&String> = args.iter().filter(|a| !a.contains('=')).collect();
    if files.is_empty() {
        return Err(
            "usage: crowd avatar.vrm [more.vrm] [count=100] [picture=out.png] [size=1920x1080] [threads=8]"
                .into(),
        );
    }
    let count: usize = option("count").map_or(Ok(100), str::parse)?;
    let (width, height) = option("size").unwrap_or("1920x1080").split_once('x').ok_or("size is not WxH")?;
    let size = (width.parse()?, height.parse()?);
    let frames = std::env::var("FRAMES").map_or(Ok(300), |f| f.parse::<usize>())?;
    let threads = match option("threads") {
        Some(threads) => threads.parse::<usize>()?.max(1),
        None => std::thread::available_parallelism().map_or(1, |n| n.get()),
    };
    let gpu =
        common::gpu_with(wgpu::Features::TEXTURE_COMPRESSION_BC | common::TIMING).ok_or("no GPU found")?;
    println!("{}, {} x {}, {count} avatars", gpu.0.adapter_info().name, size.0, size.1);

    // They stand in rows, a little more than a meter apart, in front of the camera.
    let across = (count as f32).sqrt().ceil() as usize;
    let place = |i: usize| {
        let (column, row) = ((i % across) as f32, (i / across) as f32);
        let shift = if (i / across).is_multiple_of(2) { 0.0 } else { 0.5 };
        Vec3::new((column + shift - (across - 1) as f32 * 0.5) * 1.1, 0.0, -row * 1.2)
    };
    let (lighting, background) = common::mood("day");
    let camera = Camera { fov: 0.8, ..Camera::look_at(Vec3::new(0.0, 1.9, 3.0), Vec3::new(0.0, 0.9, -2.0)) };
    let scene = Scene { camera, lighting, background, ..Scene::default() };

    let mut renderer = Renderer::new(&gpu.0, &gpu.1, common::FORMAT, Quality::Medium);
    let mut crowds = Vec::new();
    for simpler in [false, true] {
        let mut loader = renderer.loader(&gpu.0, &gpu.1);
        if simpler {
            loader = loader.for_crowds();
        }
        let mut crowd: Vec<(Vrm, Avatar)> = Vec::new();
        for file in &files {
            let gltf = Gltf::from_vec(std::fs::read(file)?)?;
            let vrm = Vrm::from_gltf(&gltf)?;
            crowd.push((vrm.clone(), loader.load(&gltf, &vrm)?));
        }
        for i in 0..count {
            if i >= files.len() {
                let (vrm, avatar) = &crowd[i % files.len()];
                let copy = (vrm.clone(), loader.copy(avatar, vrm));
                crowd.push(copy);
            }
            let vrm = &mut crowd[i].0;
            let turn = ((i * 37) % 11) as f32 * 0.1 - 0.5;
            vrm.nodes.placement.translation = place(i);
            vrm.nodes.placement.rotation = Quat::from_rotation_y(turn);
            vrm.humanoid.set_rotation(Bone::LeftUpperArm, Quat::from_rotation_z(-1.2));
            vrm.humanoid.set_rotation(Bone::RightUpperArm, Quat::from_rotation_z(1.2 - 0.3 * turn));
            vrm.life = Some(Life::new(i as u64));
            vrm.reset_springs();
        }
        crowd.truncate(count);
        crowds.push(crowd);
    }

    // Moves everybody by a frame.
    let advance = |crowd: &mut [(Vrm, Avatar)], simpler: bool| {
        let step = |(vrm, avatar): &mut (Vrm, Avatar)| {
            let dt = 1.0 / 60.0;
            let dt = if simpler { avatar.due(dt, &scene.camera, size) } else { Some(dt) };
            if let Some(dt) = dt {
                vrm.update(dt);
                avatar.update(&gpu.1, vrm, dt);
            }
        };
        // Avatars do not depend on each other.
        std::thread::scope(|scope| {
            for part in crowd.chunks_mut(count.div_ceil(threads).max(1)) {
                scope.spawn(move || part.iter_mut().for_each(step));
            }
        });
    };
    // It takes a moment until calm avatars count as calm.
    for (simpler, crowd) in [false, true].into_iter().zip(&mut crowds) {
        for _ in 0..CALM_DOWN {
            advance(crowd, simpler);
            gpu.1.submit([]);
        }
    }

    // They take turns, so that whatever else the computer does slows down both.
    let mut results = [const { Vec::new() }; 2];
    for _ in 0..ROUNDS {
        for (simpler, crowd) in [false, true].into_iter().zip(&mut crowds) {
            let mut moving = Vec::new();
            let times = common::time(&gpu, size, frames.div_ceil(ROUNDS), |view| {
                let start = Instant::now();
                advance(crowd, simpler);
                moving.push(start.elapsed().as_secs_f64() * 1e3);
                let avatars: Vec<_> = crowd.iter().map(|c| &c.1).collect();
                renderer.render(&gpu.0, &gpu.1, view, size, &scene, &avatars);
            });
            results[simpler as usize].push([times[0], times[1], median(moving)]);
        }
    }
    println!("{threads} threads move the avatars");
    println!(
        "{:34}{:>10}{:>10}{:>10}{:>10}",
        "median ms per frame", "graphics", "processor", "to move", "MB"
    );
    let names = ["every avatar in full", "cheaper with distance"];
    for ((name, crowd), rounds) in names.into_iter().zip(&crowds).zip(results) {
        let [graphics, processor, to_move] = [0, 1, 2].map(|k| median(rounds.iter().map(|r| r[k]).collect()));
        let bytes = crowd.iter().map(|c| c.1.gpu_bytes()).sum::<u64>() as f64 / 1e6;
        println!("{name:34}{graphics:10.2}{processor:10.2}{to_move:10.2}{bytes:10.0}");
    }
    if let Some(path) = option("picture") {
        // The same pose in both pictures, so that only the meshes can differ.
        let [full, simpler] = &mut crowds[..] else { unreachable!("there are two") };
        for ((vrm, _), (_, avatar)) in full.iter().zip(simpler) {
            avatar.update(&gpu.1, vrm, 0.0);
        }
        for (prefix, crowd) in ["full-", ""].into_iter().zip(&crowds) {
            let avatars: Vec<_> = crowd.iter().map(|c| &c.1).collect();
            let pixels = common::picture(&gpu, &mut renderer, size, &scene, &avatars);
            let mut path = std::path::PathBuf::from(path);
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            path.set_file_name(format!("{prefix}{name}"));
            image::save_buffer(&path, &pixels, size.0, size.1, image::ColorType::Rgba8)?;
        }
    }
    Ok(())
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}
