//! Compresses pixels to BC7, which takes a quarter of the memory of RGBA8.
//!
//! It writes two of BC7's eight modes, which keeps it small and quick enough to
//! run while an avatar loads. Mode 6 has two RGBA colors per block of 4x4 pixels
//! and 16 steps between them, and suits smooth shading. Mode 5 has 4 steps for the
//! color and 4 separate ones for the transparency, and suits cut-out edges.

use glam::Vec4;

use crate::blocks::{BLOCK, Bits, Line, between, channels};

/// The highest of 16 and of 4 steps.
const FINE: u8 = 15;
const COARSE: u8 = 3;

/// How far a step is from the first end of a line to the second, out of 64. The GPU has tables with these numbers.
fn share(last: u8) -> impl Fn(Vec4) -> Vec4 {
    move |step| (step * (64.0 / f32::from(last)) + 0.5).floor()
}

/// Turns a line around if its first step has the highest bit set, because that bit is not stored.
fn turn(mut line: Line, last: u8) -> Line {
    if line.steps[0] > last / 2 {
        line.flip(last);
    }
    line
}

/// Seven bits as the GPU widens them to eight.
fn widen(seven: u32) -> u32 {
    seven << 1 | seven >> 6
}

fn put_steps(bits: &mut Bits, steps: [u8; 16], count: u32) {
    bits.put(steps[0].into(), count - 1);
    steps[1..].iter().for_each(|step| bits.put((*step).into(), count));
}

/// The compressed block, and its squared error.
pub(crate) fn encode(block: &[[u8; 4]; 16]) -> ([u8; BLOCK], f32) {
    if block.iter().all(|p| p == &block[0]) {
        return (flat(block[0]), 0.0);
    }
    let pixels = channels(block);
    let opaque = block.iter().all(|p| p[3] == 255);
    let together = Line::fit(&pixels, FINE, share(FINE), |color| {
        // All channels share their lowest bit.
        let [even, odd] = [0.0, 1.0].map(|low| {
            let shown = ((color - low) * 0.5).round().clamp(Vec4::ZERO, Vec4::splat(127.0)) * 2.0 + low;
            (shown, shown.distance_squared(color))
        });
        // Only odd values reach 255, and what was solid must stay solid.
        let shown = if opaque || odd.1 <= even.1 { odd.0 } else { even.0 };
        shown.to_array().map(|c| c as u32)
    });
    if block.iter().any(|p| p[3] != block[0][3]) {
        let [red, green, blue, alpha] = pixels;
        let nothing = [Vec4::ZERO; 4];
        let colors = Line::fit(&[red, green, blue, nothing], COARSE, share(COARSE), |color| {
            let seven = (color * (127.0 / 255.0)).round().clamp(Vec4::ZERO, Vec4::splat(127.0));
            seven.to_array().map(|c| widen(c as u32))
        });
        let alphas = Line::fit(&[nothing, nothing, nothing, alpha], COARSE, share(COARSE), |alpha| {
            alpha.round().clamp(Vec4::ZERO, Vec4::splat(255.0)).to_array().map(|c| c as u32)
        });
        if colors.error + alphas.error < together.error {
            let error = colors.error + alphas.error;
            return (apart(colors, alphas), error);
        }
    }

    // Mode 6.
    let Line { ends, steps, error } = turn(together, FINE);
    let mut bits = Bits::default();
    bits.put(1 << 6, 7);
    (0..4).for_each(|c| ends.iter().for_each(|end| bits.put(end[c] >> 1, 7)));
    ends.iter().for_each(|end| bits.put(end[0] & 1, 1));
    put_steps(&mut bits, steps, 4);
    (bits.all().to_le_bytes(), error)
}

/// Mode 5, for colors and transparency that do not change together.
fn apart(colors: Line, alphas: Line) -> [u8; BLOCK] {
    let (colors, alphas) = (turn(colors, COARSE), turn(alphas, COARSE));
    let mut bits = Bits::default();
    // The two zeros above the mode say that no channels are swapped.
    bits.put(1 << 5, 8);
    (0..3).for_each(|c| colors.ends.iter().for_each(|end| bits.put(end[c] >> 1, 7)));
    alphas.ends.iter().for_each(|end| bits.put(end[3], 8));
    put_steps(&mut bits, colors.steps, 2);
    put_steps(&mut bits, alphas.steps, 2);
    bits.all().to_le_bytes()
}

/// Where the second of four steps is.
const THIRD: u32 = 21;

/// One color, exactly: every value lies a third of the way between two that can be stored.
fn flat(color: [u8; 4]) -> [u8; BLOCK] {
    let color = color.map(u32::from);
    let mut ends = [[0; 4]; 2];
    for c in 0..3 {
        let near = color[c] / 2;
        let pairs = (near.saturating_sub(1)..=near).flat_map(|a| (a..=(a + 2).min(127)).map(move |b| (a, b)));
        let exact =
            pairs.map(|(a, b)| (widen(a), widen(b))).find(|(a, b)| between(*a, *b, THIRD) == color[c]);
        let (from, to) = exact.unwrap_or((color[c], color[c]));
        (ends[0][c], ends[1][c]) = (from, to);
    }
    let line = |ends| Line { ends, steps: [1; 16], error: 0.0 };
    apart(line(ends), line([color; 2]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_where_the_gpu_has_them() {
        let fine = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];
        for (last, shares) in [(FINE, &fine[..]), (COARSE, &[0, THIRD, 43, 64])] {
            for (step, wanted) in shares.iter().enumerate() {
                assert_eq!(share(last)(Vec4::splat(step as f32)), Vec4::splat(*wanted as f32));
            }
        }
    }

    fn compress(pixels: &[u8], width: u32, height: u32) -> (Vec<u8>, f32) {
        crate::blocks::compress(pixels, width, height, encode)
    }

    fn decode(blocks: &[u8], width: usize, height: usize) -> Vec<[u8; 4]> {
        let mut out = vec![[0; 4]; width * height];
        for (i, block) in blocks.as_chunks::<BLOCK>().0.iter().enumerate() {
            let (x, y) = (i % width.div_ceil(4) * 4, i / width.div_ceil(4) * 4);
            let mut pixels = [0; 64];
            bcdec_rs::bc7(block, &mut pixels, 16);
            for (p, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                if x + p % 4 < width && y + p / 4 < height {
                    out[(y + p / 4) * width + x + p % 4] = *pixel;
                }
            }
        }
        out
    }

    fn largest_gap(pixels: &[[u8; 4]], width: usize) -> u8 {
        let height = pixels.len() / width;
        let (blocks, _) = compress(pixels.as_flattened(), width as u32, height as u32);
        assert_eq!(blocks.len(), width.div_ceil(4) * height.div_ceil(4) * BLOCK);
        let shown = decode(&blocks, width, height);
        let gaps = pixels.iter().zip(&shown).flat_map(|(a, b)| (0..4).map(|c| a[c].abs_diff(b[c])));
        gaps.max().unwrap()
    }

    #[test]
    fn flat_colors_are_exact() {
        for c in 0..=255u8 {
            for color in [[c, c, c, 255], [c, 255 - c, 7, 255], [c, 8, 255 - c, c], [c, 3, 100, 0]] {
                let gap = largest_gap(&[color; 16], 4);
                // Zero next to 255 cannot be stored exactly.
                assert!(
                    gap <= u8::from(color.contains(&255) && color.contains(&0)),
                    "{color:?} is {gap} off"
                );
            }
        }
    }

    #[test]
    fn smooth_shading_stays_close() {
        let shade = |i: usize| (i % 64 * 3 + i / 64) as u8;
        let pixels: Vec<_> = (0..64 * 64).map(|i| [shade(i), 200 - shade(i) / 2, 90, 255]).collect();
        assert!(largest_gap(&pixels, 64) <= 2);
        let faded: Vec<_> = (0..64 * 64).map(|i| [200, 100, 50, shade(i)]).collect();
        assert!(largest_gap(&faded, 64) <= 2);
    }

    #[test]
    fn damaged_blocks_are_counted() {
        let calm: Vec<_> = (0..64 * 64).map(|i| [(i % 64) as u8; 4]).collect();
        assert!(compress(calm.as_flattened(), 64, 64).1 == 0.0);
        // Colors of a palette that share a block.
        let palette = [[255, 0, 200, 255], [0, 200, 80, 255], [20, 20, 90, 255], [250, 140, 0, 255]];
        let mixed: Vec<_> = (0..64 * 64).map(|i| palette[(i / 2 + i / 128) % 4]).collect();
        assert!(compress(mixed.as_flattened(), 64, 64).1 > 0.4);
    }

    #[test]
    fn solid_pixels_stay_solid() {
        let noise = |i: usize, k: usize| (i.wrapping_mul(2_654_435_761).wrapping_mul(k) >> 13) as u8;
        let pixels: Vec<_> = (0..512 * 512).map(|i| [noise(i, 1), noise(i, 3), noise(i, 7), 255]).collect();
        let shown = decode(&compress(pixels.as_flattened(), 512, 512).0, 512, 512);
        assert!(shown.iter().all(|p| p[3] == 255));
    }

    #[test]
    fn colors_survive_where_transparency_changes() {
        // White nothing around a dark lash, which one line through color space cannot follow.
        let lash = [[60, 20, 20, 255], [90, 40, 40, 255], [255, 255, 255, 0], [90, 40, 40, 128]];
        let pixels: Vec<_> = (0..16).map(|i| lash[(i + i / 4) % 4]).collect();
        assert!(largest_gap(&pixels, 4) <= 40, "{}", largest_gap(&pixels, 4));
    }

    #[test]
    fn sizes_that_are_not_multiples_of_four_work() {
        for (width, height) in [(1, 1), (2, 1), (1, 2), (5, 3), (7, 9)] {
            let pixels = vec![[10, 20, 30, 255]; width * height];
            assert!(largest_gap(&pixels, width) <= 1, "{width}x{height}");
        }
    }
}
