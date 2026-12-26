//! Copies of avatars, simpler meshes for distance, and avatars that nobody can see.
//! Skips everything if there is no GPU or software renderer.

#[path = "../examples/common/mod.rs"]
mod common;

use oxivrm::{
    Bone, FirstPerson, Gltf, Preset, Vrm,
    glam::{Quat, Vec3},
};
use oxivrm_wgpu::{Avatar, Camera, Loader, Quality, Renderer, Scene, wgpu};

struct Setup {
    gpu: (wgpu::Device, wgpu::Queue),
    renderer: Renderer,
    loader: Loader,
    gltf: Gltf,
}

/// `None` without a GPU or the sample avatars.
fn setup() -> Option<Setup> {
    let Some(gpu) = common::gpu() else {
        assert!(
            std::env::var_os("SKIP_MISSING").is_some(),
            "no GPU or software renderer found, see Tests in README.md"
        );
        eprintln!("skipped: no GPU or software renderer found");
        return None;
    };
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../avatars/sample-a.vrm");
    let Ok(file) = std::fs::read(path) else {
        assert!(
            std::env::var_os("SKIP_MISSING").is_some(),
            "run scripts/fetch-avatars.sh, see Tests in README.md"
        );
        eprintln!("skipped: run scripts/fetch-avatars.sh");
        return None;
    };
    let renderer = Renderer::new(&gpu.0, &gpu.1, common::FORMAT, Quality::Medium);
    let loader = renderer.loader(&gpu.0, &gpu.1);
    Some(Setup { loader, renderer, gltf: Gltf::from_vec(file).unwrap(), gpu })
}

/// The whole avatar, `pixels` high.
fn scene(pixels: u32) -> (Scene, (u32, u32)) {
    let camera = Camera { fov: 0.4, ..Camera::look_at(Vec3::new(1.5, 1.2, 4.5), Vec3::Y * 0.8) };
    (Scene { camera, ..Scene::default() }, (pixels * 5 / 4, pixels * 5 / 4))
}

impl Setup {
    fn load(&self, loader: &Loader) -> (Vrm, Avatar) {
        let mut vrm = Vrm::from_gltf(&self.gltf).unwrap();
        vrm.humanoid.set_rotation(Bone::LeftUpperArm, Quat::from_rotation_z(-1.2));
        vrm.humanoid.set_rotation(Bone::RightLowerArm, Quat::from_rotation_y(1.9));
        vrm.reset_springs();
        let avatar = loader.load(&self.gltf, &vrm).unwrap();
        (vrm, avatar)
    }

    fn draw(&mut self, (scene, size): &(Scene, (u32, u32)), avatars: &[&Avatar]) -> Vec<u8> {
        common::picture(&self.gpu, &mut self.renderer, *size, scene, avatars)
    }
}

/// The average difference, from 0 to 255.
fn difference(a: &[u8], b: &[u8]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.len() as f64
}

#[test]
fn copies_look_the_same_and_move_on_their_own() {
    let Some(mut s) = setup() else { return };
    let (vrm, avatar) = s.load(&s.loader);
    let before = s.draw(&scene(300), &[&avatar]);
    let mut other = vrm.clone();
    let mut copy = s.loader.copy(&avatar, &other);
    assert!(copy.gpu_bytes() * 15 < avatar.gpu_bytes(), "{} {}", copy.gpu_bytes(), avatar.gpu_bytes());
    assert!(s.draw(&scene(300), &[&copy]) == before);

    other.humanoid.set_rotation(Bone::LeftUpperArm, Quat::from_rotation_z(0.5));
    other.expressions.set(Preset::Happy, 1.0);
    other.materials.iter_mut().for_each(|m| m.color = [1.0, 0.0, 0.0, 1.0]);
    other.update(0.0);
    copy.update(&s.gpu.1, &other, 0.0);
    assert!(s.draw(&scene(300), &[&avatar]) == before, "the first avatar does not follow its copy");
    assert!(difference(&s.draw(&scene(300), &[&copy]), &before) > 1.0);

    drop(avatar);
    other.clone_from(&vrm);
    copy.update(&s.gpu.1, &other, 0.0);
    assert!(s.draw(&scene(300), &[&copy]) == before, "copies outlive the first avatar");
}

#[test]
fn loading_can_leave_submitting_to_the_program() {
    let Some(mut s) = setup() else { return };
    let loader = s.loader.clone();
    let number = |s: &Setup| format!("{:?}", s.gpu.1.submit([]));
    let digits = |text: String| text.split(|c: char| !c.is_ascii_digit()).find_map(|n| n.parse::<u64>().ok());
    let mut submits = |loader: &Loader| {
        let before = digits(number(&s)).unwrap();
        let avatar = s.load(loader).1;
        let count = digits(number(&s)).unwrap() - before - 1;
        (count, s.draw(&scene(300), &[&avatar]))
    };
    let (some, usual) = submits(&loader);
    let (none, picture) = submits(&loader.without_submits());
    assert!(some > 0 && none == 0, "{some} and {none}");
    assert!(picture == usual);
}

#[test]
fn simpler_meshes_are_exact_up_close_and_hard_to_see_far_away() {
    let Some(mut s) = setup() else { return };
    let (_, full) = s.load(&s.loader);
    let (_, simpler) = s.load(&s.loader.clone().for_crowds());
    let mut close = scene(1100);
    close.0.style.shadows = false;
    assert!(s.draw(&close, &[&full]) == s.draw(&close, &[&simpler]));
    for pixels in [200, 100, 50, 25] {
        let mut scene = scene(pixels);
        let original = s.draw(&scene, &[&full]);
        let changed = difference(&original, &s.draw(&scene, &[&simpler]));
        scene.0.camera.shift.x = 0.5 / (scene.1.0 as f32);
        let moved = difference(&original, &s.draw(&scene, &[&full]));
        assert!(changed > 0.0, "a simpler mesh is used at {pixels} pixels");
        assert!(
            changed < moved * 0.6,
            "at {pixels} pixels {changed} is too close to a shift by a quarter of a pixel, {moved}"
        );
    }
}

#[test]
fn simpler_meshes_have_no_head_in_first_person_either() {
    let Some(mut s) = setup() else { return };
    let mut vrm = Vrm::from_gltf(&s.gltf).unwrap();
    vrm.first_person.iter_mut().for_each(|(_, kind)| *kind = FirstPerson::Auto);
    let full = s.loader.load(&s.gltf, &vrm).unwrap();
    let simpler = s.loader.clone().for_crowds().load(&s.gltf, &vrm).unwrap();
    let mut scene = scene(100);
    let usual = difference(&s.draw(&scene, &[&full]), &s.draw(&scene, &[&simpler]));
    scene.0.first_person = Some(0);
    let shown = difference(&s.draw(&scene, &[&full]), &s.draw(&scene, &[&simpler]));
    assert!(shown > 0.0 && shown < usual, "{shown}, and {usual} with the head");
}

#[test]
fn a_simpler_mesh_casts_the_same_shadow() {
    let Some(mut s) = setup() else { return };
    let (_, full) = s.load(&s.loader);
    let (_, simpler) = s.load(&s.loader.clone().for_crowds());
    let mut close = scene(1100);
    close.0.style.body_shadow = Some(Default::default());
    let expected = s.draw(&close, &[&full]);
    let shown = s.draw(&close, &[&simpler]);
    close.0.style.shadows = false;
    let shadows = difference(&expected, &s.draw(&close, &[&full]));
    let changed = difference(&expected, &shown);
    assert!(changed > 0.0, "the shadow map shows less detail than the picture, and gets a simpler mesh");
    assert!(changed < shadows * 0.01, "{changed} of {shadows}");
}

#[test]
fn avatars_outside_the_picture_only_leave_their_shadows() {
    let Some(mut s) = setup() else { return };
    let (vrm, avatar) = s.load(&s.loader);
    let mut shot = scene(300);
    shot.0.lighting.direction = Vec3::new(1.0, 0.5, 0.0);
    let alone = s.draw(&shot, &[&avatar]);
    let mut at = |place: Vec3| {
        let mut other = vrm.clone();
        other.nodes.placement.translation = place;
        other.reset_springs();
        let other = s.loader.copy(&avatar, &other);
        difference(&s.draw(&shot, &[&avatar, &other]), &alone)
    };
    let shaded = at(Vec3::new(2.2, 0.6, 0.0));
    assert!(shaded > 0.5, "it stands between the light and the other one: {shaded}");
    assert!(at(Vec3::new(-6.0, 0.0, 0.0)) < 0.5, "its shadow falls away from the other one");
}

#[test]
fn calm_avatars_move_less_often() {
    let Some(s) = setup() else { return };
    let (mut vrm, mut avatar) = s.load(&s.loader);
    let dt = 1.0 / 60.0;
    let (scene, size) = scene(150);
    let mut steps = |turn: f32| {
        let mut steps = 0;
        for i in 0..240 {
            vrm.humanoid.set_rotation(Bone::LeftUpperArm, Quat::from_rotation_z(turn * i as f32));
            if let Some(dt) = avatar.due(dt, &scene.camera, size) {
                vrm.update(dt);
                avatar.update(&s.gpu.1, &vrm, dt);
                steps += (i >= 120) as u32;
            }
        }
        steps
    };
    let (calm, busy) = (steps(0.0), steps(0.05));
    assert!(calm * 2 < busy, "{calm} {busy}");
}

#[test]
fn small_avatars_move_less_often() {
    let Some(s) = setup() else { return };
    let (_, mut avatar) = s.load(&s.loader);
    let dt = 1.0 / 60.0;
    let mut steps = |pixels: u32, turn: f32| {
        let (mut scene, size) = scene(pixels);
        scene.camera.view = glam_turn(turn) * scene.camera.view;
        let steps: Vec<f32> = (0..120).filter_map(|_| avatar.due(dt, &scene.camera, size)).collect();
        let time: f32 = steps.iter().sum();
        assert!((time - 2.0).abs() < 0.21, "no time is lost: {time}");
        steps.len()
    };
    assert_eq!(steps(1000, 0.0), 120);
    let (small, tiny, behind) = (steps(60, 0.0), steps(15, 0.0), steps(1000, 3.0));
    assert!(small < 100 && small > tiny && tiny >= 19, "{small} {tiny}");
    assert!((19..=21).contains(&behind), "{behind}");
}

/// Puts copies in a row that leads away from the camera and to the right.
fn row(s: &Setup, vrm: &Vrm, avatar: &Avatar, count: usize) -> Vec<Avatar> {
    let copy = |i: usize| {
        let mut other = vrm.clone();
        other.nodes.placement.translation = Vec3::new(3.0, 0.0, -4.0) * i as f32;
        other.reset_springs();
        s.loader.copy(avatar, &other)
    };
    (1..=count).map(copy).collect()
}

#[test]
fn a_wide_crowd_keeps_fine_shadows_up_close_and_has_some_far_away() {
    let Some(mut s) = setup() else { return };
    let (vrm, avatar) = s.load(&s.loader);
    // Close to the face, where only the first avatar is in the picture.
    let camera = Camera { fov: 0.35, ..Camera::look_at(Vec3::new(0.3, 1.5, 1.5), Vec3::Y * 1.2) };
    let face = (Scene { camera, ..Scene::default() }, (300, 300));
    let alone = s.draw(&face, &[&avatar]);
    let others = row(&s, &vrm, &avatar, 6);
    let everybody: Vec<&Avatar> = [&avatar].into_iter().chain(&others).collect();
    let mut without = face.clone();
    without.0.style.shadows = false;
    let shadows = difference(&alone, &s.draw(&without, &[&avatar]));
    let changed = difference(&alone, &s.draw(&face, &everybody));
    assert!(changed * 10.0 < shadows, "{changed} of {shadows}");

    // The last one is in the far map.
    let last = Vec3::new(18.0, 0.8, -24.0);
    // The view goes over the shoulders of the closer ones, which get the fine map.
    let camera = Camera { fov: 0.08, ..Camera::look_at(Vec3::new(-1.0, 1.4, 4.5), last) };
    let mut far = (Scene { camera, ..Scene::default() }, (300, 300));
    let shaded = s.draw(&far, &everybody);
    far.0.style.shadows = false;
    assert!(difference(&shaded, &s.draw(&far, &everybody)) > 0.2);
}

fn glam_turn(angle: f32) -> oxivrm::glam::Mat4 {
    oxivrm::glam::Mat4::from_rotation_y(angle)
}
