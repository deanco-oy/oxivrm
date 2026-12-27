//! What the texture formats of desktop and phone GPUs have in common: blocks of 4x4 pixels
//! in 16 bytes, whose colors lie on a line between two stored ones.

use glam::{Mat4, Vec4};

/// Bytes of a compressed block.
pub(crate) const BLOCK: usize = 16;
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
    // One row of blocks. Browsers replace slow code with fast code only between two calls, so this must stay a
    // function of its own.
    let work_row = |y: usize, part: &mut [u8]| {
        let lines =
            [0, 1, 2, 3].map(|i| &pixels.as_chunks::<4>().0[(y + i).min(height - 1) * width..][..width]);
        let mut damaged = 0;
        for (x, block) in part.as_chunks_mut::<BLOCK>().0.iter_mut().enumerate() {
            let x = x * 4;
            let mut block_pixels = [[0; 4]; 16];
            for (line, four) in lines.iter().zip(block_pixels.as_chunks_mut::<4>().0) {
                match line.get(x..x + 4) {
                    Some(line) => four.copy_from_slice(line),
                    None => *four = std::array::from_fn(|i| line[(x + i).min(width - 1)]),
                }
            }
            let (bytes, error) = encode(&block_pixels);
            *block = bytes;
            damaged += usize::from(error > VISIBLE);
        }
        damaged
    };
    let work = |first: usize, part: &mut [u8]| {
        let rows = part.chunks_exact_mut(row).enumerate();
        rows.map(|(i, part)| on_its_own(|| work_row((first + i) * 4, part))).sum::<usize>()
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

#[inline(never)]
fn on_its_own<T>(work: impl FnOnce() -> T) -> T {
    work()
}

/// The two ends of a line through color space, and each pixel's step along it.
pub(crate) struct Line {
    pub ends: [[u32; 4]; 2],
    pub steps: [u8; 16],
    pub error: f32,
}

/// Red, green, blue and alpha of 16 pixels, four pixels at a time, which processors work on faster than
/// on one pixel after the other.
pub(crate) type Channels = [[Vec4; 4]; 4];

pub(crate) fn channels(block: &[[u8; 4]; 16]) -> Channels {
    let four = |c: usize, i: usize| Vec4::from_array(std::array::from_fn(|k| f32::from(block[i * 4 + k][c])));
    std::array::from_fn(|c| std::array::from_fn(|i| four(c, i)))
}

fn sum(four: [Vec4; 4]) -> f32 {
    ((four[0] + four[1]) + (four[2] + four[3])).element_sum()
}

/// The dot product of each pixel, seen from `origin`, and a direction.
fn dots(channels: &Channels, origin: Vec4, direction: Vec4) -> [Vec4; 4] {
    let part = |c: usize, i: usize| (channels[c][i] - origin[c]) * direction[c];
    std::array::from_fn(|i| (part(0, i) + part(1, i)) + (part(2, i) + part(3, i)))
}

/// A line whose steps are not whole numbers in bytes yet.
struct Guess {
    ends: [[u32; 4]; 2],
    steps: [Vec4; 4],
    /// How far each pixel is from the first end to the second, out of 64.
    shares: [Vec4; 4],
    error: f32,
}

impl Line {
    /// The line that suits these pixels best. `last` is the highest step, `share` turns steps into how far they
    /// are from the first end to the second, out of 64, and `round` a color into one that can be stored.
    ///
    /// All sums of colors and shares are exact, so their order does not matter.
    pub fn fit(
        channels: &Channels,
        last: u8,
        share: impl Fn(Vec4) -> Vec4,
        round: impl Fn(Vec4) -> [u32; 4],
    ) -> Self {
        let total = Vec4::from_array(channels.map(sum));
        let mean = total / 16.0;
        // The direction in which the pixels differ most.
        let apart: Channels = std::array::from_fn(|c| channels[c].map(|four| four - mean[c]));
        let spread = |a: usize, b: usize| sum(std::array::from_fn(|i| apart[a][i] * apart[b][i]));
        let (xy, xz, xw, yz, yw, zw) =
            (spread(0, 1), spread(0, 2), spread(0, 3), spread(1, 2), spread(1, 3), spread(2, 3));
        let spread = Mat4::from_cols(
            Vec4::new(spread(0, 0), xy, xz, xw),
            Vec4::new(xy, spread(1, 1), yz, yw),
            Vec4::new(xz, yz, spread(2, 2), zw),
            Vec4::new(xw, yw, zw, spread(3, 3)),
        );
        let widest = [spread.x_axis, spread.y_axis, spread.z_axis, spread.w_axis];
        let widest = widest.into_iter().max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()));
        let mut direction = widest.unwrap_or_default();
        for _ in 0..4 {
            direction = (spread * direction).normalize_or_zero();
        }
        let along = dots(channels, mean, direction);
        let ends = [
            along.into_iter().fold(Vec4::ZERO, Vec4::min).min_element(),
            along.into_iter().fold(Vec4::ZERO, Vec4::max).max_element(),
        ];

        let ends = ends.map(|end| round(mean + direction * end));
        let mut best = Guess::new(channels, last, &share, ends);
        for _ in 0..3 {
            // The two ends that fit these steps best, by least squares.
            let shares = best.shares.map(|four| four / 64.0);
            let t = sum(shares);
            let bb = sum(shares.map(|four| four * four));
            let b = channels.map(|channel| sum(std::array::from_fn(|i| channel[i] * shares[i])));
            let b = Vec4::from_array(b);
            let (aa, ab, a) = (16.0 - 2.0 * t + bb, t - bb, total - b);
            let determinant = aa * bb - ab * ab;
            if determinant < 1e-3 {
                break;
            }
            let ends = [(a * bb - b * ab) / determinant, (b * aa - a * ab) / determinant];
            let ends = ends.map(&round);
            // The same ends give the same steps.
            if ends == best.ends {
                break;
            }
            let next = Guess::new(channels, last, &share, ends);
            if next.error >= best.error {
                break;
            }
            best = next;
        }
        let steps = best.steps.map(|four| four.to_array());
        let steps = std::array::from_fn(|i| steps[i / 4][i % 4] as u8);
        Self { ends: best.ends, steps, error: best.error }
    }

    /// The same line from the other end. `last` is its highest step.
    pub fn flip(&mut self, last: u8) {
        self.steps = self.steps.map(|step| last - step);
        self.ends.swap(0, 1);
    }
}

impl Guess {
    /// Gives each pixel the closest step between two ends.
    fn new(channels: &Channels, last: u8, share: impl Fn(Vec4) -> Vec4, ends: [[u32; 4]; 2]) -> Self {
        let [from, to] = ends.map(|end| Vec4::from_array(end.map(|c| c as f32)));
        let (line, last) = (to - from, f32::from(last));
        let scale = last / line.length_squared().max(1e-6);
        let steps = dots(channels, from, line);
        let steps = steps.map(|four| (four * scale + 0.5).clamp(Vec4::ZERO, Vec4::splat(last)).floor());
        let shares = steps.map(share);
        let mut error = Vec4::ZERO;
        for (c, channel) in channels.iter().enumerate() {
            for (four, share) in channel.iter().zip(shares) {
                // The same as `between`, as these numbers are small enough to be exact.
                let shown = ((share * line[c] + (from[c] * 64.0 + 32.0)) / 64.0).floor();
                let gap = *four - shown;
                error += gap * gap;
            }
        }
        Self { ends, steps, shares, error: error.element_sum() }
    }
}

/// How the GPU blends two stored values.
pub(crate) fn between(from: u32, to: u32, share: u32) -> u32 {
    (from * (64 - share) + to * share + 32) >> 6
}

/// Collects a block from its lowest bit up. In halves, because shifting 128 bits is slow in WebAssembly.
#[derive(Default)]
pub(crate) struct Bits {
    halves: [u64; 2],
    pub count: u32,
}

impl Bits {
    pub fn put(&mut self, value: u32, count: u32) {
        let value = u64::from(value);
        match self.count {
            0 => self.halves[0] = value,
            1..64 => {
                self.halves[0] |= value << self.count;
                self.halves[1] |= value >> (64 - self.count);
            }
            _ => self.halves[1] |= value << (self.count - 64),
        }
        self.count += count;
    }

    pub fn all(&self) -> u128 {
        u128::from(self.halves[0]) | u128::from(self.halves[1]) << 64
    }
}
