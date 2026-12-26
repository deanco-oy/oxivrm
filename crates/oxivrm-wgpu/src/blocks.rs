//! What the texture formats of desktop and phone GPUs have in common: blocks of 4x4 pixels
//! in 16 bytes, whose colors lie on a line between two stored ones.

use glam::{Mat4, Vec4};

/// Bytes of a compressed block.
pub(crate) const BLOCK: usize = 16;
/// The most steps between two stored colors.
pub(crate) const STEPS: usize = 16;
/// The squared error of a block from which its colors look different: about 14 out of
/// 255 for each pixel.
const VISIBLE: f32 = 16.0 * 192.0;

/// Compresses an RGBA8 image with `encode`, using every processor core. Images whose size is
/// not a multiple of four repeat their last row and column. Also returns the
/// share of blocks that lost a visible amount of color.
pub(crate) fn compress(
    pixels: &[u8],
    width: u32,
    height: u32,
    encode: impl Fn(&[[u8; 4]; 16]) -> ([u8; BLOCK], f32) + Sync,
) -> (Vec<u8>, f32) {
    let (width, height) = (width as usize, height as usize);
    let row = width.div_ceil(4) * BLOCK;
    let rows = height.div_ceil(4);
    let mut out = vec![0; row * rows];
    // Threads cost more than they save on small images.
    let threads = match rows * row {
        0..0x4000 => 1,
        _ => std::thread::available_parallelism().map_or(1, usize::from).min(rows),
    };
    let work = |first: usize, part: &mut [u8]| {
        let mut damaged = 0;
        for (i, block) in part.as_chunks_mut::<BLOCK>().0.iter_mut().enumerate() {
            let (x, y) = (i % (row / BLOCK) * 4, (first + i / (row / BLOCK)) * 4);
            let block_pixels = std::array::from_fn(|p| {
                let at = ((y + p / 4).min(height - 1) * width + (x + p % 4).min(width - 1)) * 4;
                [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
            });
            let (bytes, error) = encode(&block_pixels);
            *block = bytes;
            damaged += usize::from(error > VISIBLE);
        }
        damaged
    };
    let share_of = |damaged: usize| (damaged * BLOCK) as f32 / (rows * row) as f32;
    if threads == 1 {
        let damaged = work(0, &mut out);
        return (out, share_of(damaged));
    }
    let share = rows.div_ceil(threads);
    let damaged = std::thread::scope(|scope| {
        let parts = out.chunks_mut(share * row).enumerate();
        let work = &work;
        let workers: Vec<_> = parts.map(|(i, part)| scope.spawn(move || work(i * share, part))).collect();
        workers.into_iter().map(|worker| worker.join().expect("compressing does not panic")).sum()
    });
    (out, share_of(damaged))
}

/// The two ends of a line through color space, and each pixel's step along it.
pub(crate) struct Line {
    pub ends: [[u32; 4]; 2],
    pub steps: [u8; 16],
    pub error: f32,
}

impl Line {
    /// The line that suits these pixels best. `round` turns a color into one that can be stored.
    pub fn fit(pixels: &[Vec4; 16], shares: &[u32], round: impl Fn(Vec4) -> [u32; 4]) -> Self {
        let mean = pixels.iter().sum::<Vec4>() / 16.0;
        // The direction in which the pixels differ most.
        let mut spread = Mat4::ZERO;
        for pixel in pixels {
            let d = *pixel - mean;
            spread += Mat4::from_cols(d * d.x, d * d.y, d * d.z, d * d.w);
        }
        let widest = [spread.x_axis, spread.y_axis, spread.z_axis, spread.w_axis];
        let widest = widest.into_iter().max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()));
        let mut direction = widest.unwrap_or_default();
        for _ in 0..4 {
            direction = (spread * direction).normalize_or_zero();
        }
        let along = pixels.map(|pixel| (pixel - mean).dot(direction));
        let ends = [along.into_iter().fold(0.0, f32::min), along.into_iter().fold(0.0, f32::max)];

        let mut best = Self::through(pixels, shares, ends.map(|end| round(mean + direction * end)));
        for _ in 0..3 {
            // The two ends that fit these steps best, by least squares.
            let (mut aa, mut ab, mut bb, mut a, mut b) = (0.0, 0.0, 0.0, Vec4::ZERO, Vec4::ZERO);
            for (pixel, step) in pixels.iter().zip(best.steps) {
                let t = shares[usize::from(step)] as f32 / 64.0;
                aa += (1.0 - t) * (1.0 - t);
                ab += (1.0 - t) * t;
                bb += t * t;
                a += *pixel * (1.0 - t);
                b += *pixel * t;
            }
            let determinant = aa * bb - ab * ab;
            if determinant < 1e-3 {
                break;
            }
            let ends = [(a * bb - b * ab) / determinant, (b * aa - a * ab) / determinant];
            let next = Self::through(pixels, shares, ends.map(&round));
            if next.error >= best.error {
                break;
            }
            best = next;
        }
        best
    }

    /// Gives each pixel the closest step between two ends.
    pub fn through(pixels: &[Vec4; 16], shares: &[u32], ends: [[u32; 4]; 2]) -> Self {
        let last = shares.len() - 1;
        let mut palette = [Vec4::ZERO; STEPS];
        for (color, share) in palette.iter_mut().zip(shares) {
            *color =
                Vec4::from_array(std::array::from_fn(|c| between(ends[0][c], ends[1][c], *share) as f32));
        }
        let line = palette[last] - palette[0];
        let scale = last as f32 / line.length_squared().max(1e-6);
        let mut error = 0.0;
        let steps = pixels.map(|pixel| {
            let step = ((pixel - palette[0]).dot(line) * scale + 0.5).clamp(0.0, last as f32) as usize;
            error += (pixel - palette[step]).length_squared();
            step as u8
        });
        Self { ends, steps, error }
    }

    /// The same line from the other end. `last` is its highest step.
    pub fn flip(&mut self, last: u8) {
        self.steps = self.steps.map(|step| last - step);
        self.ends.swap(0, 1);
    }
}

/// How the GPU blends two stored values.
pub(crate) fn between(from: u32, to: u32, share: u32) -> u32 {
    (from * (64 - share) + to * share + 32) >> 6
}

/// Collects a block from its lowest bit up.
#[derive(Default)]
pub(crate) struct Bits {
    pub bits: u128,
    pub count: u32,
}

impl Bits {
    pub fn put(&mut self, value: u32, count: u32) {
        self.bits |= u128::from(value) << self.count;
        self.count += count;
    }
}
