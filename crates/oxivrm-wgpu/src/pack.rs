//! Leaves out the parts of textures that no triangle shows, by moving the
//! other parts closer together. The pixels stay as they are.
//!
//! Textures are cut into cells. Triangles that hang together form an island,
//! and each island moves by whole cells.

use std::collections::{BTreeMap, HashMap};

use glam::{IVec2, Vec2};

/// Where the shown cells of a group of textures go.
#[derive(Debug, PartialEq)]
pub(crate) struct Layout {
    /// How many cells a whole texture has on each side.
    sides: IVec2,
    /// The packed size in cells.
    size: IVec2,
    /// Old and new place of each cell. The old one can lie outside of the
    /// texture, where it repeats.
    cells: Vec<(IVec2, IVec2)>,
    /// The same for cells that no triangle needs. They hold what used to be next
    /// to an island, as far as there is room, for filters that reach far.
    gaps: Vec<(IVec2, IVec2)>,
}

/// Packed sizes are multiples of this many cells, so that mipmaps stay in line.
const STEP: i32 = 4;

/// Sets that can be joined. Each number points to another one in its set, or to itself.
pub(crate) struct Groups(Vec<usize>);

impl Groups {
    pub fn new(count: usize) -> Self {
        Self((0..count).collect())
    }

    pub fn of(&mut self, mut index: usize) -> usize {
        while self.0[index] != index {
            self.0[index] = self.0[self.0[index]];
            index = self.0[index];
        }
        index
    }

    pub fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.of(a), self.of(b));
        self.0[a.max(b)] = a.min(b);
    }
}

struct Island {
    index: usize,
    low: IVec2,
    size: IVec2,
    cells: Vec<IVec2>,
}

/// How many cells packed textures can have. Saving less is not worth it.
fn most(sides: IVec2) -> i32 {
    sides.x * sides.y / 10 * 9
}

fn round_up(cells: i32) -> i32 {
    (cells + STEP - 1) / STEP * STEP
}

/// Calls `each` with the cells that a triangle touches or comes close to.
fn cells(corners: [Vec2; 3], margin: f32, mut each: impl FnMut(IVec2)) {
    let [a, b, c] = corners;
    let from = (a.min(b).min(c) - margin).floor().as_ivec2();
    let to = (a.max(b).max(c) + margin).floor().as_ivec2();
    let turn = (b - a).perp_dot(c - a).signum();
    let edges = [(a, b - a), (b, c - b), (c, a - c)];
    // A cell is outside if it lies entirely beyond one of the edges.
    let reach = edges.map(|(_, edge)| (0.5 + margin) * (edge.x.abs() + edge.y.abs()));
    for y in from.y..=to.y {
        for x in from.x..=to.x {
            let center = Vec2::new(x as f32, y as f32) + 0.5;
            let touches = |((start, edge), reach): (&(Vec2, Vec2), f32)| {
                edge.perp_dot(center - *start) * turn >= -reach
            };
            if edges.iter().zip(reach).all(touches) {
                each(IVec2::new(x, y));
            }
        }
    }
}

/// Packs textures that `triangles` show, and moves `uvs` to match. Textures have
/// `sides` cells. `margin` is the room to leave around triangles, in cells.
/// `None`, with nothing moved, if that would save too little.
pub(crate) fn pack(triangles: &[[u32; 3]], uvs: &mut [Vec2], sides: IVec2, margin: f32) -> Option<Layout> {
    let to_cells = sides.as_vec2();
    let corners = |t: &[u32; 3], uvs: &[Vec2]| t.map(|i| uvs[i as usize] * to_cells);
    let all = || triangles.iter().flatten().map(|i| uvs[*i as usize]);
    let (low, high) = all().fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(l, h), uv| (l.min(uv), h.max(uv)));
    // Broken, or so far out or repeated so often that packing cannot help.
    if !all().all(|uv| uv.abs().max_element() < 1000.0) || (high - low).max_element() > 3.0 {
        return None;
    }

    // Triangles belong together if they share a corner or show the same cell.
    let mut points: HashMap<[u32; 2], usize> = HashMap::new();
    let mut point = |i: u32| {
        let next = points.len();
        *points.entry(uvs[i as usize].to_array().map(f32::to_bits)).or_insert(next)
    };
    let triangle_points: Vec<[usize; 3]> = triangles.iter().map(|t| t.map(&mut point)).collect();
    let mut groups = Groups::new(points.len());
    let from = (low * to_cells - margin).floor().as_ivec2() - 1;
    let grid = (high * to_cells + margin).floor().as_ivec2() + 2 - from;
    let index = |cell: IVec2| ((cell.y - from.y) * grid.x + cell.x - from.x) as usize;
    let mut first = vec![usize::MAX; (grid.x * grid.y) as usize];
    let mut shown = 0;
    for (triangle, &[a, b, c]) in triangles.iter().zip(&triangle_points) {
        groups.join(a, b);
        groups.join(a, c);
        cells(corners(triangle, uvs), 0.0, |cell| match &mut first[index(cell)] {
            other if *other == usize::MAX => (*other, shown) = (a, shown + 1),
            other => groups.join(a, *other),
        });
    }
    if shown > most(sides) {
        return None;
    }
    let mut found: BTreeMap<usize, Vec<IVec2>> = BTreeMap::new();
    let mut last = first;
    last.fill(usize::MAX);
    for (triangle, [a, ..]) in triangles.iter().zip(&triangle_points) {
        let group = groups.of(*a);
        let island = found.entry(group).or_default();
        cells(corners(triangle, uvs), margin, |cell| {
            // Most cells are touched many times in a row by the same island.
            if std::mem::replace(&mut last[index(cell)], group) != group {
                island.push(cell);
            }
        });
    }
    let mut islands: Vec<Island> = (found.into_iter())
        .map(|(index, mut cells)| {
            cells.sort_unstable_by_key(|cell| (cell.y, cell.x));
            cells.dedup();
            let low = cells.iter().copied().reduce(IVec2::min).unwrap_or_default();
            let high = cells.iter().copied().reduce(IVec2::max).unwrap_or_default();
            cells.iter_mut().for_each(|cell| *cell -= low);
            Island { index, low, size: high - low + 1, cells }
        })
        .collect();
    islands.sort_by_key(|island| std::cmp::Reverse((island.size.y, island.cells.len())));

    let (size, places) = arrange(&islands, sides)?;
    let mut moves = HashMap::new();
    let mut cells = Vec::new();
    for (island, place) in islands.iter().zip(places) {
        moves.insert(island.index, (place - island.low).as_vec2() / to_cells);
        cells.extend(island.cells.iter().map(|cell| (island.low + cell, place + cell)));
    }
    let mut moved = vec![false; uvs.len()];
    for (triangle, [a, ..]) in triangles.iter().zip(&triangle_points) {
        for i in triangle.map(|i| i as usize) {
            if !std::mem::replace(&mut moved[i], true) {
                uvs[i] += moves[&groups.of(*a)];
            }
        }
    }
    let gaps = fill(&cells, size);
    Some(Layout { sides, size, cells, gaps })
}

/// Lets the islands grow into the gaps, evenly on all sides.
fn fill(cells: &[(IVec2, IVec2)], size: IVec2) -> Vec<(IVec2, IVec2)> {
    let index = |cell: IVec2| (cell.y * size.x + cell.x) as usize;
    let mut taken = vec![false; (size.x * size.y) as usize];
    cells.iter().for_each(|(_, new)| taken[index(*new)] = true);
    let mut grown = cells.to_vec();
    let mut next = 0;
    while let Some(&(old, new)) = grown.get(next) {
        next += 1;
        for step in [IVec2::X, IVec2::Y, -IVec2::X, -IVec2::Y] {
            let to = new + step;
            let inside = to.cmpge(IVec2::ZERO).all() && to.cmplt(size).all();
            if inside && !std::mem::replace(&mut taken[index(to)], true) {
                grown.push((old + step, to));
            }
        }
    }
    grown.split_off(cells.len())
}

/// The smallest size that was found, and the place of each island.
fn arrange(islands: &[Island], sides: IVec2) -> Option<(IVec2, Vec<IVec2>)> {
    let worth = most(sides);
    let area = islands.iter().map(|island| island.cells.len() as i32).sum::<i32>();
    let widest = round_up(islands.iter().map(|island| island.size.x).max()?);
    let tallest = sides.y.max(islands.first()?.size.y);
    let mut best: Option<(IVec2, Vec<IVec2>)> = None;
    let mut width = widest;
    while width <= sides.x.max(widest) {
        let limit = best.as_ref().map_or(worth, |(size, _)| size.x * size.y - 1);
        let room = IVec2::new(width, (limit / width).min(tallest) / STEP * STEP);
        if room.x * room.y >= area
            && let Some((height, places)) = place(islands, room)
        {
            best = Some((IVec2::new(width, height), places));
        }
        width += round_up(sides.x / 8);
    }
    best
}

/// Puts each island at the first free place, row by row. Returns the height and the places.
fn place(islands: &[Island], room: IVec2) -> Option<(i32, Vec<IVec2>)> {
    let mut taken = vec![false; (room.x * room.y) as usize];
    let index = |cell: IVec2| (cell.y * room.x + cell.x) as usize;
    let mut height = 0;
    let mut places = Vec::with_capacity(islands.len());
    for island in islands {
        // Its cells as rows without holes. The longest ones are the most likely to be in the way.
        let mut rows: Vec<(IVec2, i32)> = Vec::new();
        for cell in &island.cells {
            match rows.last_mut() {
                Some((start, length)) if *start + IVec2::X * *length == *cell => *length += 1,
                _ => rows.push((*cell, 1)),
            }
        }
        rows.sort_by_key(|(_, length)| std::cmp::Reverse(*length));
        let last = room - island.size;
        let find = |y: i32| {
            let mut spot = IVec2::new(0, y);
            // Whatever is in the way of a row is also in the way of the spots up to right after it.
            let step = |spot: IVec2| {
                rows.iter().find_map(|(start, length)| {
                    let at = index(spot + *start);
                    let hit = taken[at..at + *length as usize].iter().rposition(|taken| *taken)?;
                    Some(hit as i32 + 1)
                })
            };
            while spot.x <= last.x {
                match step(spot) {
                    Some(step) => spot.x += step,
                    None => return Some(spot),
                }
            }
            None
        };
        let spot = (0..=last.y).find_map(find)?;
        for cell in &island.cells {
            taken[index(spot + *cell)] = true;
        }
        height = height.max(spot.y + island.size.y);
        places.push(spot);
    }
    Some((round_up(height), places))
}

impl Layout {
    /// From old texture coordinates, moved by [`pack`], to those of the packed texture.
    pub fn scale(&self) -> Vec2 {
        self.sides.as_vec2() / self.size.as_vec2()
    }

    /// The packed size of a texture.
    pub fn size(&self, width: u32, height: u32) -> (u32, u32) {
        let packed = |length: u32, sides: i32, size: i32| length / sides as u32 * size as u32;
        (packed(width, self.sides.x, self.size.x), packed(height, self.sides.y, self.size.y))
    }

    /// Packs the pixels of a texture whose sides are multiples of the cells.
    pub fn arrange(&self, pixels: &[u8], width: u32, height: u32) -> Vec<u8> {
        let (new_width, new_height) = self.size(width, height);
        let cell = IVec2::new(width as i32, height as i32) / self.sides;
        let start = |at: IVec2, width: u32| ((at.y * width as i32 + at.x) * 4) as usize;
        let from = |old: IVec2| old.rem_euclid(self.sides) * cell;
        let row = cell.x as usize * 4;
        let rows = |old: IVec2| (0..cell.y).map(move |y| start(from(old) + IVec2::Y * y, width));
        // Often only the unused parts have details.
        let color = self.cells.first().map(|(old, _)| &pixels[start(from(*old), width)..][..4]);
        let mut shown = self.cells.iter().flat_map(|(old, _)| rows(*old));
        if let Some(color) = color
            && shown.all(|at| pixels[at..at + row].as_chunks::<4>().0.iter().all(|pixel| pixel == color))
        {
            return color.repeat((new_width * new_height) as usize);
        }
        let mut out = vec![0; (new_width * new_height * 4) as usize];
        for (old, new) in self.cells.iter().chain(&self.gaps) {
            for (y, read) in (0..).zip(rows(*old)) {
                let write = start(*new * cell + IVec2::Y * y, new_width);
                out[write..write + row].copy_from_slice(&pixels[read..read + row]);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packing_keeps_what_each_corner_shows() {
        // Two islands in opposite corners, one of them past the edge.
        let old = [[0.05, 0.05], [0.2, 0.05], [0.05, 0.3], [0.8, 0.9], [1.1, 0.9], [0.95, 0.75]];
        let old = old.map(Vec2::from);
        let mut new = old;
        let layout = pack(&[[0, 1, 2], [3, 4, 5]], &mut new, IVec2::splat(32), 0.5).unwrap();
        let (width, height) = (256, 128);
        let pixels: Vec<u8> =
            (0..width * height).flat_map(|i| [(i % width) as u8, (i / width) as u8, 7, 255]).collect();
        let packed = layout.arrange(&pixels, width, height);
        let (new_width, new_height) = layout.size(width, height);
        assert_eq!(packed.len() as u32, new_width * new_height * 4);
        assert!(new_width * new_height * 2 < width * height, "{new_width}x{new_height}");
        let read = |pixels: &[u8], uv: Vec2, size: (u32, u32)| {
            let at = (uv.rem_euclid(Vec2::ONE) * Vec2::new(size.0 as f32, size.1 as f32)).as_uvec2();
            let at = ((at.y * size.0 + at.x) * 4) as usize;
            [pixels[at], pixels[at + 1]]
        };
        for (old, new) in old.iter().zip(new) {
            let packed = read(&packed, new * layout.scale() + 1e-5, (new_width, new_height));
            assert_eq!(read(&pixels, old + 1e-5, (width, height)), packed);
        }
    }

    #[test]
    fn full_and_broken_textures_stay() {
        let sides = IVec2::splat(32);
        let square = [Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y];
        let mut uvs = square;
        assert_eq!(pack(&[[0, 1, 2], [0, 2, 3]], &mut uvs, sides, 0.5), None);
        assert_eq!(uvs, square);
        assert_eq!(pack(&[[0, 1, 2]], &mut [Vec2::ZERO, Vec2::splat(f32::NAN), Vec2::X], sides, 0.5), None);
    }
}
