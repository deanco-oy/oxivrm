//! What shiny surfaces reflect.

use std::{
    f32::consts::{PI, TAU},
    sync::Arc,
};

use glam::{Vec2, Vec3};

use crate::memory::{Keeper, Memory, Owned};

/// The width of a side of the finest cube, in pixels.
const SIDE: u32 = 128;
/// Each level is half as wide as the one before and shows how a rougher surface reflects.
/// avatar.wgsl and prop.wgsl know this number.
const LEVELS: u32 = 6;
/// The height of the panorama that the cubes are made from.
const HEIGHT: usize = 256;
/// How many directions a rough surface gathers light from.
const SAMPLES: usize = 64;

/// What shiny surfaces reflect, such as metal and polished leather. It is for materials without
/// MToon and for props. Cel-shaded parts have painted reflections of their own, and only get light from
/// it if you ask for that.
///
/// Give it to [`Renderer::set_surroundings`](crate::Renderer::set_surroundings). It takes half a
/// megabyte of GPU memory. Clones share it.
#[derive(Debug, Clone, PartialEq)]
pub struct Surroundings {
    /// 1 shows them as bright as they were made.
    pub brightness: f32,
    /// Turns them around the vertical axis, in radians.
    pub turn: f32,
    /// How much of their light falls on surfaces that don't shine, for materials without MToon and for
    /// props. 0 by default: then only [`Lighting`](crate::Lighting) lights them. With 1, a white wall in a
    /// room that is white all around looks white.
    pub diffuse: f32,
    /// The same for the cel-shaded parts of avatars. 0 by default.
    pub toon: f32,
    pub(crate) view: wgpu::TextureView,
    _memory: Arc<Memory>,
}

impl Surroundings {
    /// A bright photo studio with a large soft light in front and two at the sides. It fits
    /// most scenes. In dark ones, lower [`Surroundings::brightness`].
    pub fn studio(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        // Where the lights are, half their width and height as seen from the middle, and how bright.
        let lights = [
            (Vec3::new(-0.6, 0.7, 1.0), Vec2::new(0.55, 0.35), 3.0),
            (Vec3::new(1.0, 0.25, 0.1), Vec2::new(0.16, 0.7), 2.5),
            (Vec3::new(-0.7, 0.4, -1.0), Vec2::new(0.2, 0.5), 2.5),
        ];
        Self::from_fn(device, queue, |direction| {
            let up = direction.y;
            let walls = if up > 0.0 { 0.3 + 0.3 * up } else { 0.3 + 0.18 * up };
            let mut light = Vec3::splat(walls);
            for (place, half, brightness) in lights {
                let forward = place.normalize();
                let right = Vec3::Y.cross(forward).normalize();
                let ahead = direction.dot(forward).max(1e-3);
                let on_it = Vec2::new(direction.dot(right), direction.dot(forward.cross(right))) / ahead;
                // From 1 in the middle to 0 a little past the edge.
                let inside = ((half - on_it.abs()) / 0.05 + 0.5).clamp(Vec2::ZERO, Vec2::ONE);
                light += Vec3::splat(inside.x * inside.y * brightness);
            }
            light.into()
        })
    }

    /// From a panorama that shows all directions, twice as wide as it is high, such as an HDR
    /// photo of a room. `colors` are linear, from the top left corner row by row. The middle of
    /// the picture is what a camera sees that looks along -Z.
    ///
    /// Sides above 512 pixels gain nothing. `None` if there are too few colors.
    pub fn from_panorama(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        (width, height): (u32, u32),
        colors: &[[f32; 3]],
    ) -> Option<Self> {
        let (width, height) = (width as usize, height as usize);
        if width == 0 || height == 0 || colors.len() < width.checked_mul(height)? {
            return None;
        }
        // The part of the picture that each of our pixels covers, which is at least one pixel.
        let range = |i: usize, ours: usize, theirs: usize| {
            let start = i * theirs / ours;
            start..((i + 1) * theirs / ours).max(start + 1)
        };
        let mut pixels = Vec::with_capacity(2 * HEIGHT * HEIGHT);
        for y in 0..HEIGHT {
            let rows = range(y, HEIGHT, height);
            for x in 0..2 * HEIGHT {
                let columns = range(x, 2 * HEIGHT, width);
                let count = (rows.len() * columns.len()) as f32;
                let row = |y: usize| &colors[y * width..][columns.clone()];
                let sum: Vec3 = rows.clone().flat_map(row).map(|c| usable(*c)).sum();
                pixels.push(sum / count);
            }
        }
        Some(Self::from_pixels(device, queue, pixels))
    }

    /// From the linear color that is seen in each direction.
    pub fn from_fn(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mut color: impl FnMut(Vec3) -> [f32; 3],
    ) -> Self {
        let mut pixels = Vec::with_capacity(2 * HEIGHT * HEIGHT);
        for y in 0..HEIGHT {
            for x in 0..2 * HEIGHT {
                let place = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) / HEIGHT as f32;
                pixels.push(usable(color(seen_at(place))));
            }
        }
        Self::from_pixels(device, queue, pixels)
    }

    fn from_pixels(device: &wgpu::Device, queue: &wgpu::Queue, pixels: Vec<Vec3>) -> Self {
        let size = wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 6 };
        let texture = cube(device, size, LEVELS);
        let panorama = Panorama::new(pixels);
        for level in 0..LEVELS {
            let side = SIDE >> level;
            let lobe = lobe(level as f32 / (LEVELS - 1) as f32);
            let mut data: Vec<u32> = Vec::with_capacity((side * side * 6) as usize);
            for face in 0..6 {
                for y in 0..side {
                    for x in 0..side {
                        let place = (Vec2::new(x as f32, y as f32) + 0.5) / side as f32 * 2.0 - 1.0;
                        data.push(pack(panorama.gather(on_cube(face, place).normalize(), &lobe)));
                    }
                }
            }
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { mip_level: level, ..texture.as_image_copy() },
                bytemuck::cast_slice(&data),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(side * 4),
                    rows_per_image: Some(side),
                },
                wgpu::Extent3d { width: side, height: side, ..size },
            );
        }
        let memory = Arc::new(Keeper::new(device, queue).keep([Owned::Texture(&texture)]));
        Self {
            brightness: 1.0,
            turn: 0.0,
            diffuse: 0.0,
            toon: 0.0,
            view: cube_view(&texture),
            _memory: memory,
        }
    }
}

/// For when there are none.
pub(crate) fn nothing(device: &wgpu::Device) -> wgpu::TextureView {
    let size = wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 6 };
    cube_view(&cube(device, size, 1))
}

fn cube(device: &wgpu::Device, size: wgpu::Extent3d, levels: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("oxivrm surroundings"),
        size,
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgb9e5Ufloat,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        // OpenGL wants to know this from the start.
        #[cfg(not(oxivrm_wgpu30))]
        texture_binding_view_dimension: Some(wgpu::TextureViewDimension::Cube),
    })
}

fn cube_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..Default::default()
    })
}

/// Photos can hold broken pixels.
fn usable(color: [f32; 3]) -> Vec3 {
    Vec3::from(color.map(|c| if c > 0.0 { c.min(60000.0) } else { 0.0 }))
}

/// The direction of a place in a panorama that is 2 wide and 1 high.
fn seen_at(place: Vec2) -> Vec3 {
    let (around, down) = ((place.x - 1.0) * PI, place.y * PI);
    Vec3::new(around.sin() * down.sin(), down.cos(), -around.cos() * down.sin())
}

/// The reverse.
fn place_of(direction: Vec3) -> Vec2 {
    let around = direction.x.atan2(-direction.z);
    Vec2::new(around / PI + 1.0, direction.y.clamp(-1.0, 1.0).acos() / PI)
}

/// A place on a side of a cube, each from -1 to 1, in the order that GPUs expect.
fn on_cube(face: u32, p: Vec2) -> Vec3 {
    match face {
        0 => Vec3::new(1.0, -p.y, -p.x),
        1 => Vec3::new(-1.0, -p.y, p.x),
        2 => Vec3::new(p.x, 1.0, p.y),
        3 => Vec3::new(p.x, -1.0, -p.y),
        4 => Vec3::new(p.x, -p.y, 1.0),
        _ => Vec3::new(-p.x, -p.y, -1.0),
    }
}

/// Three numbers of 9 bits that share an exponent of 5 bits.
fn pack(color: Vec3) -> u32 {
    let most = color.max_element().clamp(1e-6, 65000.0);
    // 2 to this power is above the largest one, also after rounding.
    let mut exponent = (most.log2().floor() as i32 + 1).max(-15);
    if (most / 2f32.powi(exponent - 9)).round() >= 512.0 {
        exponent += 1;
    }
    let [r, g, b] = color.to_array().map(|c| (c / 2f32.powi(exponent - 9)).round().min(511.0) as u32);
    r | g << 9 | b << 18 | ((exponent + 15) as u32) << 27
}

/// Where a surface of some roughness gathers light from, around the mirrored direction along Z:
/// the direction, how much it counts, and which level of the panorama covers its share.
fn lobe(roughness: f32) -> Vec<(Vec3, f32, f32)> {
    if roughness == 0.0 {
        return vec![(Vec3::Z, 1.0, 0.0)];
    }
    let a2 = roughness.powi(4);
    let pixel = 4.0 * PI / (2 * HEIGHT * HEIGHT) as f32;
    let all = (0..SAMPLES).map(|i| {
        let share = (i as f32 + 0.5) / SAMPLES as f32;
        let angle = (i as f32 * 0.618_034).fract() * TAU;
        // The middle between both directions, spread as the GGX formula says.
        let cos2 = (1.0 - share) / (1.0 + (a2 - 1.0) * share);
        let (cos, sin) = (cos2.sqrt(), (1.0 - cos2).max(0.0).sqrt());
        let half = Vec3::new(sin * angle.cos(), sin * angle.sin(), cos);
        let to = half * 2.0 * cos - Vec3::Z;
        let density = a2 / (PI * (cos2 * (a2 - 1.0) + 1.0).powi(2)) / 4.0;
        let covers = 1.0 / (SAMPLES as f32 * density);
        (to, to.z, (0.5 * (covers / pixel).log2() + 0.5).max(0.0))
    });
    let mut all: Vec<_> = all.filter(|(_, weight, _)| *weight > 0.0).collect();
    let sum: f32 = all.iter().map(|(_, weight, _)| weight).sum();
    all.iter_mut().for_each(|(_, weight, _)| *weight /= sum);
    all
}

/// A panorama in several sizes, each half as wide as the one before.
struct Panorama(Vec<Vec<Vec3>>);

impl Panorama {
    fn new(pixels: Vec<Vec3>) -> Self {
        let mut levels = vec![pixels];
        let mut height = HEIGHT;
        while height > 4 {
            let finer = levels.last().expect("there is one");
            let width = 2 * height;
            height /= 2;
            let mut next = Vec::with_capacity(2 * height * height);
            for y in 0..height {
                // Rows close to a pole cover less of the sphere.
                let size = |row: usize| ((row as f32 + 0.5) / (2 * height) as f32 * PI).sin();
                let (upper, lower) = (size(2 * y), size(2 * y + 1));
                for x in 0..2 * height {
                    let pair =
                        |row: usize| (finer[row * width + 2 * x] + finer[row * width + 2 * x + 1]) * 0.5;
                    next.push((pair(2 * y) * upper + pair(2 * y + 1) * lower) / (upper + lower));
                }
            }
            levels.push(next);
        }
        Self(levels)
    }

    fn at(&self, place: Vec2, level: usize) -> Vec3 {
        let height = HEIGHT >> level;
        let p = place * height as f32 - 0.5;
        let (corner, part) = (p.floor(), p - p.floor());
        let pixel = |dx: i32, dy: i32| {
            let x = (corner.x as i32 + dx).rem_euclid(2 * height as i32) as usize;
            let y = (corner.y as i32 + dy).clamp(0, height as i32 - 1) as usize;
            self.0[level][y * 2 * height + x]
        };
        let row = |dy| pixel(0, dy).lerp(pixel(1, dy), part.x);
        row(0).lerp(row(1), part.y)
    }

    fn gather(&self, direction: Vec3, lobe: &[(Vec3, f32, f32)]) -> Vec3 {
        let (side, other) = direction.any_orthonormal_pair();
        let last = self.0.len() - 1;
        let light = lobe.iter().map(|&(to, weight, level)| {
            let place = place_of(side * to.x + other * to.y + direction * to.z);
            let (level, part) = ((level as usize).min(last), level.fract());
            let finer = self.at(place, level);
            weight * finer.lerp(self.at(place, (level + 1).min(last)), part)
        });
        light.sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unpack(p: u32) -> Vec3 {
        let part = |shift: u32| ((p >> shift) & 511) as f32;
        Vec3::new(part(0), part(9), part(18)) * 2f32.powi((p >> 27) as i32 - 24)
    }

    #[test]
    fn colors_survive_packing() {
        for color in [[0.0; 3], [1.0, 0.5, 0.25], [0.9999, 0.0, 0.3], [511.6, 3.0, 40.0], [60000.0, 1.0, 0.0]]
        {
            let color = Vec3::from(color);
            let error = (unpack(pack(color)) - color).abs().max_element();
            assert!(error <= color.max_element() / 500.0, "{color} {}", unpack(pack(color)));
        }
    }

    #[test]
    fn places_and_directions_match() {
        for place in [[0.1, 0.1], [1.0, 0.5], [1.9, 0.8], [0.5, 0.95]].map(Vec2::from) {
            assert!(place_of(seen_at(place)).distance(place) < 1e-4, "{place}");
        }
        assert!(seen_at(Vec2::new(1.0, 0.5)).distance(Vec3::NEG_Z) < 1e-6);
        assert!(seen_at(Vec2::new(1.5, 0.5)).distance(Vec3::X) < 1e-6);
    }

    #[test]
    fn rough_surfaces_keep_the_average() {
        // Brighter toward +X. A rough mirror evens that out, and does not add or lose light.
        let mut pixels = Vec::new();
        for i in 0..2 * HEIGHT * HEIGHT {
            let place = Vec2::new((i % (2 * HEIGHT)) as f32 + 0.5, (i / (2 * HEIGHT)) as f32 + 0.5);
            pixels.push(Vec3::splat(1.0 + seen_at(place / HEIGHT as f32).x));
        }
        let panorama = Panorama::new(pixels);
        let mut last = 2.1;
        for level in 0..LEVELS {
            let lobe = lobe(level as f32 / (LEVELS - 1) as f32);
            let [bright, middle, dark] = [Vec3::X, Vec3::Y, Vec3::NEG_X].map(|d| panorama.gather(d, &lobe).x);
            assert!((middle - 1.0).abs() < 0.03 && (bright + dark - 2.0).abs() < 0.03);
            assert!(bright < last, "{level} {bright}");
            last = bright;
        }
        assert!((1.3..1.8).contains(&last), "{last}");
    }
}
