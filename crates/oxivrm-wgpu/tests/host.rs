//! Draws avatars into the picture of a pretend engine, and checks that they fit into it.
//! Skips everything if there is no GPU or software renderer.

#[path = "../examples/common/mod.rs"]
mod common;

use oxivrm::{
    Gltf, Vrm,
    glam::{Mat4, Vec3},
};
use oxivrm_wgpu::{
    ApartObjects, Avatar, BodyShadow, Camera, Glow, HostPicture, HostShadow, Lighting, Quality, Renderer,
    Scene, Style, wgpu,
};

const SIZE: (u32, u32) = (240, 320);
const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const MAP: u32 = 512;

struct Engine {
    gpu: (wgpu::Device, wgpu::Queue),
    renderer: Renderer,
    vrm: Vrm,
    avatar: Avatar,
    gltf: Gltf,
}

/// What the engine has drawn before the avatars.
#[derive(Clone, Copy)]
struct Before {
    /// Depth of everything in the picture, from 0 for nothing to 1 at the camera.
    depth: f32,
    /// Depth of everything in its shadow map.
    shadow: Option<f32>,
}

const NOTHING: Before = Before { depth: 0.0, shadow: None };

fn engine() -> Option<Engine> {
    let Some(gpu) = common::gpu() else {
        assert!(
            std::env::var_os("SKIP_MISSING").is_some(),
            "no GPU or software renderer found, see Tests in README.md"
        );
        eprintln!("skipped: no GPU or software renderer found");
        return None;
    };
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../avatars/sample-b.vrm");
    let Ok(file) = std::fs::read(path) else {
        assert!(
            std::env::var_os("SKIP_MISSING").is_some(),
            "run scripts/fetch-avatars.sh, see Tests in README.md"
        );
        eprintln!("skipped: run scripts/fetch-avatars.sh");
        return None;
    };
    let gltf = Gltf::from_vec(file).unwrap();
    let mut vrm = Vrm::from_gltf(&gltf).unwrap();
    vrm.update(0.0);
    let renderer = Renderer::for_host(&gpu.0, &gpu.1, COLOR, 4, Quality::Medium);
    let avatar = Avatar::new(&gpu.0, &gpu.1, &renderer, &gltf, &vrm).unwrap();
    Some(Engine { gpu, renderer, vrm, avatar, gltf })
}

fn plain_scene(style: Style) -> Scene {
    // Without the steps that an engine does by itself.
    let style = Style { protect_highlights: false, film: None, ..style };
    Scene { style, glow: Glow { strength: 0.0, ..Glow::default() }, ..Scene::default() }
}

/// The map of a light above and in front, with a depth of 1 close to it.
fn light_map(lighting: &Lighting, half: f32) -> Mat4 {
    let direction = lighting.direction.normalize();
    let camera = Camera::look_at(Vec3::Y + direction * 20.0, Vec3::Y);
    let scale = Mat4::from_scale(Vec3::new(1.0 / half, 1.0 / half, 1.0 / 40.0));
    Mat4::from_translation(Vec3::new(0.0, 0.0, 1.0)) * scale * camera.view
}

impl Engine {
    fn texture(&self, size: (u32, u32), format: wgpu::TextureFormat, samples: u32) -> wgpu::Texture {
        let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        if samples == 1 {
            usage |= wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING;
        }
        self.gpu.0.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    /// A picture of `whole` pixels, with the avatar in the part that starts at `origin`. Also gives
    /// the depths in the engine's shadow map, after avatars have cast their shadows.
    fn draw(
        &self,
        scene: &Scene,
        before: Before,
        origin: (u32, u32),
        whole: (u32, u32),
    ) -> (Vec<[u8; 4]>, Vec<f32>) {
        self.draw_copying(scene, before, origin, whole, false)
    }

    /// `copy` lets the renderer copy shadows instead of drawing the avatar into the engine's map.
    fn draw_copying(
        &self,
        scene: &Scene,
        before: Before,
        origin: (u32, u32),
        whole: (u32, u32),
        copy: bool,
    ) -> (Vec<[u8; 4]>, Vec<f32>) {
        let (device, queue) = &self.gpu;
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let picture = self.texture(whole, COLOR, 1);
        let sampled = view(&self.texture(whole, COLOR, 4));
        let depth = view(&self.texture(whole, DEPTH, 4));
        let map = self.texture((MAP, MAP), DEPTH, 1);
        let (picture_view, map_view) = (view(&picture), view(&map));
        let mut encoder = device.create_command_encoder(&Default::default());
        let clear = |encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, depth: f32, color| {
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: color,
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(depth),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
        };
        let color = |load| wgpu::RenderPassColorAttachment {
            view: &sampled,
            depth_slice: None,
            resolve_target: Some(&picture_view),
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        };
        let load = |view| wgpu::RenderPassDepthStencilAttachment {
            view,
            depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
            stencil_ops: None,
        };
        clear(&mut encoder, &map_view, before.shadow.unwrap_or(0.0), &[]);
        let empty = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        clear(&mut encoder, &depth, before.depth, &[Some(color(empty))]);

        let light = light_map(&scene.lighting, 3.0);
        let theirs = [HostShadow { map: &map_view, view_proj: light }];
        let host = HostPicture {
            scene,
            view_proj: scene.camera.view_projection(SIZE),
            size: SIZE,
            origin,
            perspective: true,
            reflections: 1.0,
            shadows: if before.shadow.is_some() { &theirs } else { &[] },
        };
        let avatars = [&self.avatar];
        let mut camera = self.renderer.host_view(device);
        self.renderer.prepare(device, queue, &mut encoder, &mut camera, &host, &avatars);
        let caster = self.renderer.host_caster(device);
        let style = &scene.style;
        let copy = copy.then_some(&camera);
        self.renderer.cast(
            (device, queue),
            &mut encoder,
            &caster,
            copy,
            load(&map_view),
            light,
            MAP,
            style,
            &avatars,
        );
        let color = color(wgpu::LoadOp::Load);
        self.renderer.draw(&mut encoder, &camera, &host, color, load(&depth), &avatars);
        let pixels = self.read::<8>(encoder, &picture, whole).into_iter().map(shown).collect();
        let encoder = device.create_command_encoder(&Default::default());
        let depths = self.read::<4>(encoder, &map, (MAP, MAP));
        (pixels, depths.into_iter().map(f32::from_le_bytes).collect())
    }

    /// Every pixel, which takes `N` bytes.
    fn read<const N: usize>(
        &self,
        mut encoder: wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        size: (u32, u32),
    ) -> Vec<[u8; N]> {
        let (device, queue) = &self.gpu;
        let row = (size.0 * N as u32).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * size.1) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let layout =
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None };
        let target = wgpu::TexelCopyBufferInfo { buffer: &buffer, layout };
        encoder.copy_texture_to_buffer(texture.as_image_copy(), target, texture.size());
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = buffer.slice(..).get_mapped_range().unwrap();
        let rows = data.chunks(row as usize).flat_map(|r| r[..size.0 as usize * N].as_chunks::<N>().0);
        rows.copied().collect()
    }
}

fn covered(pixels: &[[u8; 4]]) -> usize {
    pixels.iter().filter(|p| p[3] > 0).count()
}

/// Mean brightness of the pixels that an avatar covers.
fn brightness(pixels: &[[u8; 4]]) -> f32 {
    let sum: f32 = pixels.iter().map(|p| p[0] as f32 + p[1] as f32 + p[2] as f32).sum();
    sum / covered(pixels) as f32 / 3.0
}

/// How many pixels differ by more than `most` in some channel.
fn differing(a: &[[u8; 4]], b: &[[u8; 4]], most: u8) -> usize {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > most)).count()
}

fn half(bytes: [u8; 2]) -> f32 {
    let bits = u16::from_le_bytes(bytes);
    let (exponent, mantissa) = ((bits >> 10 & 31) as i32, (bits & 1023) as f32 / 1024.0);
    let size = if exponent == 0 { mantissa / 16384.0 } else { (1.0 + mantissa) * 2f32.powi(exponent - 15) };
    if bits >> 15 == 1 { -size } else { size }
}

/// A linear color as the screen shows it.
fn shown(pixel: [u8; 8]) -> [u8; 4] {
    let [r, g, b, a] = [0, 2, 4, 6].map(|i| half([pixel[i], pixel[i + 1]]));
    let encode = |c: f32| {
        let c = (c / a.max(1e-5)).clamp(0.0, 1.0);
        let encoded = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
        (encoded * a * 255.0).round() as u8
    };
    [encode(r), encode(g), encode(b), (a * 255.0).round() as u8]
}

#[test]
fn looks_the_same_as_in_a_picture_of_our_own() {
    let Some(engine) = engine() else { return };
    let (device, queue) = &engine.gpu;
    let mut own = Renderer::new(device, queue, common::FORMAT, Quality::Medium);
    let avatar = Avatar::new(device, queue, &own, &engine.gltf, &engine.vrm).unwrap();
    let body = Style { body_shadow: Some(BodyShadow::default()), ..Style::default() };
    for (name, style) in [("default", Style::default()), ("plain", Style::PLAIN), ("body shadow", body)] {
        let scene = plain_scene(style);
        let ours = common::picture(&engine.gpu, &mut own, SIZE, &scene, &[&avatar]);
        let ours: Vec<[u8; 4]> = ours.as_chunks::<4>().0.to_vec();
        let (theirs, _) = engine.draw(&scene, NOTHING, (0, 0), SIZE);
        assert!(covered(&theirs) > 5000);
        let wrong = differing(&ours, &theirs, 1);
        assert!(wrong <= 8, "{name}: {wrong} of {} pixels differ", covered(&theirs));
    }
}

#[test]
fn textures_of_a_part_look_the_same_too() {
    let Some(engine) = engine() else { return };
    let (device, queue) = &engine.gpu;
    let mut own = Renderer::new(device, queue, common::FORMAT, Quality::Medium);
    let avatar = Avatar::new(device, queue, &own, &engine.gltf, &engine.vrm).unwrap();
    // Next to the middle of a wide picture.
    let whole = (640, 320);
    let camera = Camera::look_at(Vec3::new(1.0, 1.0, 4.0), Vec3::new(0.6, 0.8, 0.0));
    let scene = Scene { camera, ..plain_scene(Style::default()) };
    let ours = common::picture(&engine.gpu, &mut own, whole, &scene, &[&avatar]);
    let ours = ours.as_chunks::<4>().0;
    let mut apart = Renderer::new(device, queue, common::FORMAT, Quality::Medium);
    let seen = apart.render_apart(device, queue, whole, &scene, &[&avatar], &[]).unwrap();
    assert!(!seen.is_empty && seen.size.0 < whole.0 / 2, "{:?}", seen.size);
    let shadow = seen.shadow.unwrap();
    assert!(shadow.depth.texture().width() > 0 && shadow.matrix != Mat4::IDENTITY);
    assert!((shadow.part.1 - shadow.part.0).element_product() < 0.8, "{:?}", shadow.part);

    // The textures are only for reading in shaders.
    let copy = engine.texture(seen.size, COLOR, 1);
    let mut encoder = device.create_command_encoder(&Default::default());
    let blitter = wgpu::util::TextureBlitter::new(device, COLOR);
    blitter.copy(device, &mut encoder, seen.color, &copy.create_view(&Default::default()));
    let theirs: Vec<_> = engine.read::<8>(encoder, &copy, seen.size).into_iter().map(shown).collect();
    let rows = ours.chunks(whole.0 as usize).skip(seen.origin.1 as usize).take(seen.size.1 as usize);
    let (left, right) = (seen.origin.0 as usize, (seen.origin.0 + seen.size.0) as usize);
    let part: Vec<[u8; 4]> = rows.flat_map(|row| &row[left..right]).copied().collect();
    assert_eq!(covered(ours), covered(&part), "nothing is missing outside");
    let wrong = differing(&part, &theirs, 2);
    assert!(wrong <= 8, "{wrong} of {} pixels differ", covered(&theirs));

    let away = Camera::look_at(Vec3::new(0.0, 1.0, 4.0), Vec3::new(0.0, 1.0, 9.0));
    let scene = Scene { camera: away, ..scene };
    let seen = apart.render_apart(device, queue, whole, &scene, &[&avatar], &[]).unwrap();
    assert!(seen.is_empty && seen.shadow.is_some());
}

#[test]
fn eyes_keep_their_own_part() {
    let Some(engine) = engine() else { return };
    let (device, queue) = &engine.gpu;
    let mut apart = Renderer::new(device, queue, common::FORMAT, Quality::Medium);
    let avatar = Avatar::new(device, queue, &apart, &engine.gltf, &engine.vrm).unwrap();
    let look = |renderer: &mut Renderer, x: f32| {
        let camera = Camera::look_at(Vec3::new(x, 1.2, 2.5), Vec3::new(x, 1.0, 0.0));
        let scene = plain_scene(Style { shadows: true, ..Style::default() });
        let seen = renderer.render_apart(device, queue, SIZE, &Scene { camera, ..scene }, &[&avatar], &[]);
        let seen = seen.unwrap();
        (seen.color.clone(), seen.size)
    };
    let read = |(color, size): &(wgpu::TextureView, (u32, u32))| {
        let copy = engine.texture(*size, COLOR, 1);
        let mut encoder = device.create_command_encoder(&Default::default());
        let blitter = wgpu::util::TextureBlitter::new(device, COLOR);
        blitter.copy(device, &mut encoder, color, &copy.create_view(&Default::default()));
        engine.read::<8>(encoder, &copy, *size).into_iter().map(shown).collect::<Vec<_>>()
    };
    let one = look(&mut apart, -0.03);
    let bytes = apart.gpu_bytes();
    let alone = [read(&one), read(&look(&mut apart, 0.03))];
    assert!(differing(&alone[0], &alone[1], 8) > 50, "the eyes see something else");

    for _ in 0..2 {
        apart.choose_apart_view(0, 2);
        let left = look(&mut apart, -0.03);
        apart.choose_apart_view(1, 2);
        let right = look(&mut apart, 0.03);
        assert_ne!(left.0, right.0);
        assert_eq!(differing(&read(&left), &alone[0], 2), 0, "the first stays while the second is drawn");
        assert_eq!(differing(&read(&right), &alone[1], 2), 0);
    }
    assert!(apart.gpu_bytes() > bytes);
    // Something that both refer to changes between them. The first one is still shown.
    apart.choose_apart_view(0, 2);
    let left = look(&mut apart, -0.03);
    apart.choose_apart_view(1, 2);
    apart.set_picture(None);
    look(&mut apart, 0.03);
    assert_eq!(differing(&read(&left), &alone[0], 2), 0);
    apart.choose_apart_view(0, 1);
    assert_eq!(differing(&read(&look(&mut apart, -0.03)), &alone[0], 2), 0);
    assert_eq!(apart.gpu_bytes(), bytes, "the second eye is gone");
}

#[test]
fn objects_of_the_engine_shade_a_part() {
    let Some(engine) = engine() else { return };
    let (device, queue) = &engine.gpu;
    let mut apart = Renderer::new(device, queue, common::FORMAT, Quality::Medium);
    let avatar = Avatar::new(device, queue, &apart, &engine.gltf, &engine.vrm).unwrap();
    let scene = plain_scene(Style { shadows: true, ..Style::default() });
    let mut brightness = |objects: Option<ApartObjects>| {
        apart.set_apart_objects(device, objects);
        let seen = apart.render_apart(device, queue, SIZE, &scene, &[&avatar], &[]).unwrap();
        let (size, matrix) = (seen.size, seen.shadow.unwrap().matrix);
        let copy = engine.texture(size, COLOR, 1);
        let mut encoder = device.create_command_encoder(&Default::default());
        let blitter = wgpu::util::TextureBlitter::new(device, COLOR);
        blitter.copy(device, &mut encoder, seen.color, &copy.create_view(&Default::default()));
        let pixels = engine.read::<8>(encoder, &copy, size).into_iter().map(shown);
        (pixels.map(|p| u64::from(p[1])).sum::<u64>(), matrix)
    };
    let (alone, matrix) = brightness(None);
    let map = |depth: f32| {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(depth),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        queue.submit([encoder.finish()]);
        view
    };
    let places = |scale: f32, offset: f32| {
        let to_places = Mat4::from_translation(Vec3::new(0.5, 0.5, offset));
        to_places * Mat4::from_scale(Vec3::new(0.5, 0.5, scale)) * matrix
    };
    // Depth may grow or shrink on the way from the light.
    for (matrix, close, empty) in [(places(1.0, 0.0), 0.0, 1.0), (places(-1.0, 1.0), 1.0, 0.0)] {
        let (shaded, _) = brightness(Some(ApartObjects { depth: &map(close), matrix }));
        assert!(shaded < alone * 95 / 100, "{shaded} of {alone}");
        let (free, _) = brightness(Some(ApartObjects { depth: &map(empty), matrix }));
        assert_eq!(free, alone, "nothing is there");
    }
    assert_eq!(brightness(None).0, alone);
}

#[test]
fn hides_behind_the_engines_objects_and_in_front_of_them() {
    let Some(engine) = engine() else { return };
    let scene = plain_scene(Style::default());
    let body = Style { body_shadow: Some(BodyShadow::default()), ..Style::default() };
    // The avatar stands 4 m away, and the depth is `near / distance`.
    let wall = |distance: f32| Before { depth: scene.camera.near / distance, ..NOTHING };
    let (free, _) = engine.draw(&scene, NOTHING, (0, 0), SIZE);
    for scene in [scene.clone(), plain_scene(body)] {
        let (behind, _) = engine.draw(&scene, wall(3.0), (0, 0), SIZE);
        assert_eq!(covered(&behind), 0, "a wall at 3 m hides it");
        let (front, _) = engine.draw(&scene, wall(5.0), (0, 0), SIZE);
        assert!(covered(&front).abs_diff(covered(&free)) < 20, "a wall at 5 m does not");
        let (inside, _) = engine.draw(&scene, wall(4.0), (0, 0), SIZE);
        let share = covered(&inside) as f32 / covered(&free) as f32;
        assert!((0.1..0.95).contains(&share), "a wall through the body hides a part: {share}");
    }
}

#[test]
fn draws_into_a_part_of_the_picture() {
    let Some(engine) = engine() else { return };
    // Rim light reads the depth around each pixel, so it would show a wrong corner.
    let scene = Scene { lighting: Lighting::NIGHT, ..plain_scene(Style::default()) };
    let (alone, _) = engine.draw(&scene, NOTHING, (0, 0), SIZE);
    let whole = (SIZE.0 * 2, SIZE.1 + 40);
    let (split, _) = engine.draw(&scene, NOTHING, (SIZE.0, 40), whole);
    let part = split.chunks(whole.0 as usize).skip(40).flat_map(|row| &row[SIZE.0 as usize..]);
    let part: Vec<[u8; 4]> = part.copied().collect();
    assert_eq!(covered(&split), covered(&part), "nothing is drawn outside");
    let wrong = differing(&alone, &part, 2);
    assert!(wrong <= 8, "{wrong} pixels differ");
}

#[test]
fn the_engines_objects_shade_avatars() {
    let Some(engine) = engine() else { return };
    let scene = plain_scene(Style::default());
    let light = |shadow| {
        let (pixels, _) = engine.draw(&scene, Before { shadow, ..NOTHING }, (0, 0), SIZE);
        brightness(&pixels)
    };
    let free = light(None);
    assert!((light(Some(0.0)) - free).abs() < 0.01, "an empty map changes nothing");
    // The map is 40 m deep, and the avatar stands in its middle.
    assert!((light(Some(0.3)) - free).abs() < 0.01, "a floor far behind changes nothing");
    let shaded = light(Some(0.7));
    assert!(shaded < free * 0.95, "a roof makes it darker: {shaded} instead of {free}");
    assert!((light(Some(1.0)) - shaded).abs() < 0.01, "so does one that is closer to the light than the map");
}

#[test]
fn avatars_cast_shadows_into_the_engines_map() {
    let Some(engine) = engine() else { return };
    let scene = plain_scene(Style::default());
    let depths = |shadow| engine.draw(&scene, Before { shadow: Some(shadow), ..NOTHING }, (0, 0), SIZE).1;
    let own = depths(0.0);
    let drawn: Vec<f32> = own.iter().copied().filter(|d| *d > 0.0).collect();
    assert!(drawn.len() > 2000, "{} pixels of the map show the avatar", drawn.len());
    // 1 m of the map is 0.025 of its depth.
    assert!(drawn.iter().all(|d| (d - 0.5).abs() < 0.05), "all of it is where the avatar stands");
    assert!(depths(0.9).iter().all(|d| *d == 0.9), "what is closer to the light stays");
}

#[test]
fn copied_shadows_are_like_drawn_ones() {
    let Some(engine) = engine() else { return };
    let scene = plain_scene(Style::default());
    for behind in [0.0, 0.3] {
        let before = Before { shadow: Some(behind), ..NOTHING };
        let map = |copy| engine.draw_copying(&scene, before, (0, 0), SIZE, copy).1;
        let (drawn, copied) = (map(false), map(true));
        assert_ne!(drawn, copied, "it copies");
        let count = drawn.iter().filter(|d| **d > behind).count();
        // Only pixels at the edge may be hit or missed.
        let close = |a: f32, i: usize| {
            let near = [i, i - 1, i + 1, i - MAP as usize, i + MAP as usize];
            near.into_iter().any(|i| (a - copied[i]).abs() < 0.0005)
        };
        let edge = |i: &usize| (drawn[*i] > behind) != (copied[*i] > behind);
        let edges = (0..drawn.len()).filter(edge).count();
        let wrong = (0..drawn.len()).filter(|&i| drawn[i] > behind && !close(drawn[i], i)).count();
        println!("{edges} edges, {wrong} wrong of {count}");
        assert!(edges < count / 20, "{edges} of {count} pixels at edges differ");
        assert!(wrong < count / 100, "{wrong} of {count} pixels have another depth");
    }
}
