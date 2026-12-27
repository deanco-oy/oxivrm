//! Compresses pixels to ASTC with blocks of 4x4 pixels, which takes a quarter of the memory
//! of RGBA8. Phones have it instead of BC7.
//!
//! Each block chooses how to divide its 128 bits. This writes five of the many ways: two
//! for solid colors, two for colors with transparency, and one where the transparency has
//! steps of its own, which suits cut-out edges. Blocks of a single color are exact.

use std::sync::LazyLock;

use glam::Vec4;

use crate::blocks::{BLOCK, Bits, Channels, Line, channels};

/// The most steps between two stored colors.
const STEPS: usize = 16;

/// Three numbers for each end of a line: red, green and blue.
const SOLID: u32 = 8;
/// The same with transparency.
const CLEAR: u32 = 12;

/// The squared error of a block that no other layout needs to improve. Rounding to eight
/// bits causes about as much.
const CLOSE: f32 = 32.0;

/// The values that a stored number can have: a power of two, or three times one.
#[derive(Clone, Copy, PartialEq)]
struct Range {
    threes: bool,
    bits: u32,
}

const fn bits(bits: u32) -> Range {
    Range { threes: false, bits }
}

const fn threes(bits: u32) -> Range {
    Range { threes: true, bits }
}

impl Range {
    /// The highest number.
    fn last(self) -> u8 {
        ((if self.threes { 3 } else { 1 } << self.bits) - 1) as u8
    }

    /// The color that the GPU makes of a stored number, up to 255.
    fn color(self, stored: u32) -> u32 {
        if !self.threes {
            return stored;
        }
        let factor = [22, 11, 5][self.bits as usize - 4];
        let high = (stored & ((1 << self.bits) - 1)) >> 1;
        let spread = high << (10 - self.bits) | high >> (2 * self.bits - 8);
        let flip = if stored & 1 == 1 { 0x1ff } else { 0 };
        let mixed = ((stored >> self.bits) * factor + spread) ^ flip;
        flip & 0x80 | mixed >> 2
    }

    /// The step that the GPU makes of a stored number, up to 64.
    fn step(self, stored: u32) -> u32 {
        let step = match (self.threes, self.bits) {
            (true, _) => {
                let spread = if stored & 2 == 2 { 0b100_0101 } else { 0 };
                let flip = if stored & 1 == 1 { 0x7f } else { 0 };
                flip & 0x20 | (((stored >> 2) * 23 + spread) ^ flip) >> 2
            }
            (_, 2) => stored * 0b01_0101,
            (_, 3) => stored * 0b00_1001,
            _ => stored << 2 | stored >> 2,
        };
        step + u32::from(step > 32)
    }

    /// Writes numbers. Five threes share eight bits, which go between the other bits.
    fn put(self, bits: &mut Bits, stored: &[u8]) {
        if !self.threes {
            return stored.iter().for_each(|number| bits.put((*number).into(), self.bits));
        }
        for group in stored.chunks(5) {
            let digits = group.iter().rev().fold(0, |all, number| all * 3 + usize::from(number >> self.bits));
            let mut packed = u32::from(TABLES.threes[digits]);
            for (number, share) in group.iter().zip([2, 2, 1, 2, 1]) {
                bits.put(u32::from(*number) & ((1 << self.bits) - 1), self.bits);
                bits.put(packed & ((1 << share) - 1), share);
                packed >>= share;
            }
        }
    }
}

/// A way to divide the bits of a block.
struct Layout {
    /// The first bits, which describe the rest.
    head: u32,
    colors: Range,
    /// The closest color that can be stored, and its number, for each color.
    closest: [(u8, u8); 256],
    steps: Range,
    /// How far each step is from the first end of a line to the second, out of 64.
    shares: [f32; STEPS],
    /// The number of each step.
    stored: Vec<u8>,
}

impl Layout {
    /// The GPU knows the range of the colors from the bits that are left. `apart` stores two
    /// steps for each pixel.
    fn new(ends: u32, colors: Range, steps: Range, apart: bool) -> Self {
        let (range, many) = match steps.last() {
            3 => (0b100, 0),
            7 => (0b111, 0),
            11 => (0b011, 1),
            _ => (0b100, 1),
        };
        // One step for each pixel of a 4x4 block.
        let mode = u32::from(apart) << 10 | many << 9 | 2 << 5 | (range & 1) << 4 | range >> 1;
        let known: Vec<(u32, u8)> = (0..=colors.last()).map(|n| (colors.color(n.into()), n)).collect();
        let closest = std::array::from_fn(|color| {
            let best = known.iter().min_by_key(|(value, _)| value.abs_diff(color as u32));
            best.map_or((0, 0), |(value, number)| (*value as u8, *number))
        });
        let mut sorted: Vec<(u32, u8)> = (0..=steps.last()).map(|n| (steps.step(n.into()), n)).collect();
        sorted.sort_unstable();
        let mut shares = [0.0; STEPS];
        shares.iter_mut().zip(&sorted).for_each(|(share, (step, _))| *share = *step as f32);
        let stored = sorted.into_iter().map(|(_, number)| number).collect();
        Self { head: mode | ends << 13, colors, closest, steps, shares, stored }
    }

    /// The closest color that can be stored.
    fn round(&self, color: Vec4) -> [u32; 4] {
        color.to_array().map(|c| self.closest[c.round().clamp(0.0, 255.0) as usize].0.into())
    }

    /// Writes a block. `line` has one step for each pixel, and `clear` those of the transparency.
    fn write(&self, mut line: Line, clear: Option<Line>) -> [u8; BLOCK] {
        // The second color must not be the darker one. That would mean something else.
        let sum = |end: [u32; 4]| end[..3].iter().sum::<u32>();
        if sum(line.ends[1]) < sum(line.ends[0]) {
            line.flip(self.steps.last());
        }
        let mut bits = Bits::default();
        bits.put(self.head, 17);
        let clear_ends = clear.as_ref().map_or(line.ends, |clear| clear.ends);
        let ends: [u8; 8] = std::array::from_fn(|i| {
            let ends = if i / 2 == 3 { clear_ends } else { line.ends };
            self.closest[ends[i % 2][i / 2] as usize].1
        });
        self.colors.put(&mut bits, &ends[..if self.head >> 13 == SOLID { 6 } else { 8 }]);

        // The steps start at the other end of the block, with their bits in reverse.
        let mut steps = Bits::default();
        match &clear {
            Some(clear) => {
                let both = std::array::from_fn::<u8, 32, _>(|i| [&line, clear][i % 2].steps[i / 2]);
                self.steps.put(&mut steps, &both.map(|step| self.stored[usize::from(step)]));
                // These say that only the transparency has its own steps.
                steps.put(0b11, 2);
            }
            None => self.steps.put(&mut steps, &line.steps.map(|step| self.stored[usize::from(step)])),
        }
        debug_assert!(bits.count + steps.count <= 128);
        (bits.all() | steps.all().reverse_bits()).to_le_bytes()
    }
}

struct Tables {
    /// Five numbers below three in eight bits.
    threes: [u8; 243],
    /// Each with many steps between rougher colors first, then the other way around.
    solid: [Layout; 2],
    clear: [Layout; 2],
    apart: Layout,
}

static TABLES: LazyLock<Tables> = LazyLock::new(|| {
    let mut packed = [0; 243];
    // Groups that are not full need the lowest of several ways to write them.
    (0..=255).rev().for_each(|byte| packed[unpack_threes(byte)] = byte);
    Tables {
        threes: packed,
        solid: [Layout::new(SOLID, threes(6), bits(4), false), Layout::new(SOLID, bits(8), threes(2), false)],
        clear: [
            Layout::new(CLEAR, threes(5), threes(2), false),
            Layout::new(CLEAR, threes(6), bits(3), false),
        ],
        apart: Layout::new(CLEAR, threes(4), bits(2), true),
    }
});

/// The five numbers in a byte, as the GPU reads them. The first one counts least.
fn unpack_threes(byte: u8) -> usize {
    let bit = |i: u32| usize::from(byte >> i & 1);
    let two = |i: u32| usize::from(byte >> i & 3);
    let (rest, d, e) = if byte >> 2 & 7 == 7 {
        (two(0) | usize::from(byte >> 5) << 2, 2, 2)
    } else if two(5) == 3 {
        (usize::from(byte & 31), bit(7), 2)
    } else {
        (usize::from(byte & 31), two(5), bit(7))
    };
    let bit = |i: u32| rest >> i & 1;
    let (a, b, c) = if rest & 3 == 3 {
        (bit(3) << 1 | bit(2) & !bit(3), bit(4), 2)
    } else if rest >> 2 & 3 == 3 {
        (rest & 3, 2, 2)
    } else {
        (bit(1) << 1 | bit(0) & !bit(1), rest >> 2 & 3, bit(4))
    };
    a + 3 * (b + 3 * (c + 3 * (d + 3 * e)))
}

/// The compressed block, and its squared error.
pub(crate) fn encode(block: &[[u8; 4]; 16]) -> ([u8; BLOCK], f32) {
    if block.iter().all(|p| p == &block[0]) {
        // One color for the whole block, with 16 bits for each channel.
        let color = block[0].iter().rev().fold(0, |all, c| (all << 16) | (u128::from(*c) * 257));
        return ((color << 64 | 0xffff_ffff_ffff_fdfc).to_le_bytes(), 0.0);
    }
    let pixels = channels(block);
    let fit = |layout: &'static Layout, pixels: &Channels| {
        let share =
            |steps: Vec4| Vec4::from_array(steps.to_array().map(|step| layout.shares[step as usize % STEPS]));
        Line::fit(pixels, layout.steps.last(), share, |color| layout.round(color))
    };
    let solid = block.iter().all(|p| p[3] == 255);
    let [fine, exact] = if solid { &TABLES.solid } else { &TABLES.clear };
    let (mut layout, mut line) = (exact, fit(exact, &pixels));
    // More steps only help where the colors differ enough.
    if line.error > CLOSE {
        let finer = fit(fine, &pixels);
        if finer.error < line.error {
            (layout, line) = (fine, finer);
        }
    }
    if block.iter().any(|p| p[3] != block[0][3]) {
        let layout = &TABLES.apart;
        let [red, green, blue, alpha] = pixels;
        let nothing = [Vec4::ZERO; 4];
        let colors = fit(layout, &[red, green, blue, nothing]);
        let clear = fit(layout, &[nothing, nothing, nothing, alpha]);
        let error = colors.error + clear.error;
        if error < line.error {
            return (layout.write(colors, Some(clear)), error);
        }
    }
    let error = line.error;
    (layout.write(line, None), error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::compress;

    fn show(pixels: &[[u8; 4]], width: usize) -> Vec<[u8; 4]> {
        let height = pixels.len() / width;
        let (blocks, _) = compress(pixels.as_flattened(), width as u32, height as u32, encode);
        let mut shown = vec![0; width * height];
        texture2ddecoder::decode_astc_4_4(&blocks, width, height, &mut shown).unwrap();
        // It returns blue, green, red and transparency.
        shown.into_iter().map(|p| p.to_le_bytes()).map(|[b, g, r, a]| [r, g, b, a]).collect()
    }

    fn largest_gap(pixels: &[[u8; 4]], width: usize) -> u8 {
        let shown = show(pixels, width);
        let gaps = pixels.iter().zip(&shown).flat_map(|(a, b)| (0..4).map(|c| a[c].abs_diff(b[c])));
        gaps.max().unwrap()
    }

    /// The error that the encoder expects is the real one, so every layout is written as the
    /// GPU reads it.
    #[test]
    fn blocks_show_what_was_meant() {
        let noise = |i: usize, k: usize| (i.wrapping_mul(2_654_435_761).wrapping_mul(k) >> 13) as u8;
        for spread in [2, 9, 40, 255] {
            for kind in 0..4 {
                for seed in 0..500 {
                    let block: [[u8; 4]; 16] = std::array::from_fn(|i| {
                        let n = |k| noise(seed * 16 + i + 1, k) % spread;
                        let shade = n(3);
                        let base = [noise(seed + 1, 5), noise(seed + 1, 11), noise(seed + 1, 17)];
                        let [r, g, b] = base.map(|c| c.saturating_add(shade).saturating_add(n(19) / 8));
                        [r, g, b, [255, 255 - shade, n(7), 100][kind]]
                    });
                    let shown = show(&block, 4);
                    let gap = |(a, b): (&[u8; 4], &[u8; 4])| -> f32 {
                        (0..4).map(|c| f32::from(a[c].abs_diff(b[c])).powi(2)).sum()
                    };
                    let (real, meant) = (block.iter().zip(&shown).map(gap).sum::<f32>(), encode(&block).1);
                    // Decoders may round differently by one.
                    assert!((real.sqrt() - meant.sqrt()).abs() <= 8.0, "{block:?}: {real}, not {meant}");
                }
            }
        }
    }

    #[test]
    fn single_colors_are_exact() {
        for c in 0..=255u8 {
            for color in [[c, 255 - c, 7, 255], [c, 8, 255 - c, c], [c, 3, 100, 0]] {
                assert_eq!(largest_gap(&[color; 16], 4), 0, "{color:?}");
            }
        }
    }

    #[test]
    fn smooth_shading_stays_close() {
        let shade = |i: usize| (i % 64 * 3 + i / 64) as u8;
        let pixels: Vec<_> = (0..64 * 64).map(|i| [shade(i), 200 - shade(i) / 2, 90, 255]).collect();
        assert!(largest_gap(&pixels, 64) <= 2, "{}", largest_gap(&pixels, 64));
        let faded: Vec<_> = (0..64 * 64).map(|i| [200, 100, 50, shade(i)]).collect();
        assert!(largest_gap(&faded, 64) <= 2, "{}", largest_gap(&faded, 64));
    }

    #[test]
    fn colors_survive_where_transparency_changes() {
        // White nothing around a dark lash, which one line through color space cannot follow.
        let lash = [[60, 20, 20, 255], [90, 40, 40, 255], [255, 255, 255, 0], [90, 40, 40, 128]];
        let pixels: Vec<_> = (0..16).map(|i| lash[(i + i / 4) % 4]).collect();
        assert!(largest_gap(&pixels, 4) <= 40, "{}", largest_gap(&pixels, 4));
    }
}
