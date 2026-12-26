//! Measures how long a frame keeps the graphics card and the processor busy,
//! with each feature switched off in turn: `gpu_cost avatar.vrm [width height]`.
//! It draws without a window or a frame limit, so that both run at full speed.
//! The processor's part is only the drawing, without moving the avatar.

mod common;

use std::error::Error;

use oxivrm::{Bone, Gltf, Vrm, glam::Vec3};
use oxivrm_wgpu::{Camera, Quality, Renderer, Scene, Style, wgpu};

/// With simpler meshes for shadows and for distance.
#[cfg(feature = "crowds")]
const SIMPLER: [&str; 2] = ["medium, simpler meshes", "same, body shadow"];

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    let file = args.get(1).ok_or("usage: gpu_cost avatar.vrm [width height]")?;
    let size = match &args[2..] {
        [w, h, ..] => (w.parse()?, h.parse()?),
        _ => (1000, 1200),
    };
    let frames = std::env::var("FRAMES").map_or(Ok(400), |f| f.parse::<usize>())?;
    let gpu =
        common::gpu_with(wgpu::Features::TEXTURE_COMPRESSION_BC | common::TIMING).ok_or("no GPU found")?;
    if !gpu.0.features().contains(common::TIMING) {
        return Err("this GPU cannot measure time".into());
    }
    println!("{}, {} x {}", gpu.0.adapter_info().name, size.0, size.1);

    let gltf = Gltf::from_vec(std::fs::read(file)?)?;
    let mut vrm = Vrm::from_gltf(&gltf)?;
    vrm.update(0.0);
    let head = vrm.humanoid.node(Bone::Head).map_or(1.4, |n| vrm.nodes[n].world().w_axis.y);
    let whole = Camera::default();
    let face = Camera::look_at(Vec3::new(0.2, head, 1.1), Vec3::Y * head);

    println!("{:24}{:^22}{:^22}", "median ms per frame", "whole body", "face");
    println!("{:24}{:>11}{:>11}{:>11}{:>11}", "", "graphics", "processor", "graphics", "processor");
    let on = Scene::default();
    let mut no_shadows = on.clone();
    no_shadows.style.shadows = false;
    let mut no_rim = on.clone();
    no_rim.lighting.rim.width = 0.0;
    let mut no_glow = on.clone();
    no_glow.glow.strength = 0.0;
    let mut body = on.clone();
    body.style.body_shadow = Some(Default::default());
    let mut plain = Scene { style: Style::PLAIN, ..on.clone() };
    plain.glow.strength = 0.0;
    let rows = [
        ("high", Quality::High, &on),
        ("medium", Quality::Medium, &on),
        ("medium, body shadow", Quality::Medium, &body),
        ("medium, no shadows", Quality::Medium, &no_shadows),
        ("medium, no rim light", Quality::Medium, &no_rim),
        ("medium, no glow", Quality::Medium, &no_glow),
        ("medium, plain MToon", Quality::Medium, &plain),
        ("low", Quality::Low, &on),
        #[cfg(feature = "crowds")]
        (SIMPLER[0], Quality::Medium, &on),
        #[cfg(feature = "crowds")]
        (SIMPLER[1], Quality::Medium, &body),
    ];
    for (name, quality, scene) in rows {
        let mut renderer = Renderer::new(&gpu.0, &gpu.1, common::FORMAT, quality);
        let loader = renderer.loader(&gpu.0, &gpu.1);
        #[cfg(feature = "crowds")]
        let loader = if SIMPLER.contains(&name) { loader.for_crowds() } else { loader };
        let avatar = loader.load(&gltf, &vrm)?;
        let times = [whole, face].map(|camera| {
            let scene = Scene { camera, ..scene.clone() };
            common::time(&gpu, size, frames, |view| {
                renderer.render(&gpu.0, &gpu.1, view, size, &scene, &[&avatar]);
            })
        });
        let [[a, b], [c, d]] = times;
        println!("{name:24}{a:11.3}{b:11.3}{c:11.3}{d:11.3}");
    }
    Ok(())
}
