//! Makes simpler versions of a mesh for avatars that are far away.
//!
//! It moves one vertex after another onto a neighbor, the least visible first. No new
//! vertices appear, so all versions share one list, with its skin weights, morphs and UVs.

use std::{
    collections::HashMap,
    ops::Range,
    sync::atomic::{AtomicUsize, Ordering},
};

use glam::{DVec3, Vec3};

/// A simpler version of a mesh.
pub(crate) struct Level {
    /// About how far its surface is from the original.
    pub error: f32,
    /// What is left of each part.
    pub parts: Vec<Vec<u32>>,
}

/// Each version may be this many times as far off as the one before.
const STEP: f32 = 1.41;
const MOST_LEVELS: usize = 14;
/// A version must save at least this share of the triangles, or it is not worth its memory.
const WORTH: f32 = 0.2;

/// The summed squares of the distances to a set of planes.
#[derive(Clone, Copy, Default)]
struct Quadric {
    /// xx, xy, xz, yy, yz, zz
    square: [f64; 6],
    linear: DVec3,
    constant: f64,
    weight: f64,
}

impl Quadric {
    fn plane(normal: DVec3, point: DVec3, weight: f64) -> Self {
        let (n, d) = (normal, -normal.dot(point));
        Self {
            square: [n.x * n.x, n.x * n.y, n.x * n.z, n.y * n.y, n.y * n.z, n.z * n.z].map(|v| v * weight),
            linear: n * d * weight,
            constant: d * d * weight,
            weight,
        }
    }

    fn add(&mut self, other: &Self) {
        for (a, b) in self.square.iter_mut().zip(other.square) {
            *a += b;
        }
        self.linear += other.linear;
        self.constant += other.constant;
        self.weight += other.weight;
    }

    /// The usual distance of a point from the planes.
    fn distance(&self, p: DVec3) -> f64 {
        let [xx, xy, xz, yy, yz, zz] = self.square;
        let square = xx * p.x * p.x
            + yy * p.y * p.y
            + zz * p.z * p.z
            + 2.0 * (xy * p.x * p.y + xz * p.x * p.z + yz * p.y * p.z)
            + 2.0 * self.linear.dot(p)
            + self.constant;
        (square / self.weight.max(1e-30)).max(0.0).sqrt()
    }
}

/// A vertex that goes away, and the triangle that covers its place from then on.
#[derive(Clone, Copy)]
pub(crate) struct Removal {
    pub from: u32,
    pub corners: [u32; 3],
    /// How much each corner counts at the place of the vertex. They add up to 1.
    pub shares: [f32; 3],
}

/// Two layers, such as a collar on a neck, may come this much closer, as a share of the gap.
const GAP: f64 = 0.3;
/// How much worse it is if a layer comes closer than that, because the inner one could show.
const SHOWS_THROUGH: f64 = 6.0;

/// How much each corner counts at the place in a triangle that is about the closest to `p`.
fn shares(p: DVec3, [a, b, c]: [DVec3; 3]) -> [f64; 3] {
    let normal = (b - a).cross(c - a);
    let part = |from: DVec3, to: DVec3| (to - from).cross(p - from).dot(normal).max(0.0);
    let parts = [part(b, c), part(c, a), part(a, b)];
    let sum: f64 = parts.iter().sum();
    if sum > 0.0 { parts.map(|v| v / sum) } else { [1.0 / 3.0; 3] }
}

/// The point of a triangle that is the closest to `p`.
fn closest_in_triangle(p: DVec3, [a, b, c]: [DVec3; 3]) -> DVec3 {
    let normal = (b - a).cross(c - a);
    let inside = |from: DVec3, to: DVec3| (to - from).cross(p - from).dot(normal) >= 0.0;
    if normal != DVec3::ZERO && inside(a, b) && inside(b, c) && inside(c, a) {
        return p - normal * ((p - a).dot(normal) / normal.length_squared());
    }
    let on_line = |from: DVec3, to: DVec3| {
        let along = to - from;
        let share = ((p - from).dot(along) / along.length_squared().max(1e-30)).clamp(0.0, 1.0);
        from + along * share
    };
    let points = [on_line(a, b), on_line(b, c), on_line(c, a)];
    points.into_iter().min_by(|a, b| p.distance_squared(*a).total_cmp(&p.distance_squared(*b))).unwrap_or(a)
}

/// A triangle in the search for other layers.
struct Face {
    points: [usize; 3],
    corners: [DVec3; 3],
    cross: DVec3,
}

/// A box around some triangles. The first half of them is in the box that comes next in the list.
struct FaceBox {
    low: DVec3,
    high: DVec3,
    /// The limits of their normals.
    crosses: (DVec3, DVec3),
    /// The layer, if all are in the same one.
    layer: Option<usize>,
    faces: Range<usize>,
    /// The box of the second half, or `None` if it is not divided further.
    right: Option<usize>,
}

impl FaceBox {
    /// Sorts the triangles into boxes. The first of them is `first` in the whole list.
    fn build(faces: &mut [Face], first: usize, layer: &[usize], boxes: &mut Vec<FaceBox>) {
        let none = (DVec3::INFINITY, DVec3::NEG_INFINITY);
        let grow = |(low, high): (DVec3, DVec3), p: DVec3| (low.min(p), high.max(p));
        let (low, high) = faces.iter().flat_map(|f| f.corners).fold(none, grow);
        let crosses = faces.iter().map(|f| f.cross).fold(none, grow);
        let layers = |f: &Face| layer[f.points[0]];
        let same = faces.first().map(layers).filter(|l| faces.iter().all(|f| layers(f) == *l));
        let index = boxes.len();
        let range = first..first + faces.len();
        boxes.push(FaceBox { low, high, crosses, layer: same, faces: range, right: None });
        if faces.len() > 4 {
            let axis = (high - low).max_position();
            let middle = |f: &Face| f.corners[0][axis] + f.corners[1][axis] + f.corners[2][axis];
            let half = faces.len() / 2;
            faces.select_nth_unstable_by(half, |a, b| middle(a).total_cmp(&middle(b)));
            let (left, right) = faces.split_at_mut(half);
            if half > 10_000 && cores() > 1 {
                // The second half can be sorted at the same time.
                let mut others = Vec::new();
                std::thread::scope(|scope| {
                    scope.spawn(|| Self::build(right, first + half, layer, &mut others));
                    Self::build(left, first, layer, boxes);
                });
                let start = boxes.len();
                boxes[index].right = Some(start);
                boxes.extend(others.into_iter().map(|b| Self { right: b.right.map(|r| r + start), ..b }));
            } else {
                Self::build(left, first, layer, boxes);
                boxes[index].right = Some(boxes.len());
                Self::build(right, first + half, layer, boxes);
            }
        }
    }

    fn distance_squared(&self, p: DVec3) -> f64 {
        p.clamp(self.low, self.high).distance_squared(p)
    }

    /// Whether all triangles face the same way as `normal`, more or less.
    fn all_along(&self, normal: DVec3) -> bool {
        (self.crosses.0 * normal).min(self.crosses.1 * normal).element_sum() >= 0.0
    }
}

/// The best way to remove a point.
#[derive(Clone, Copy)]
struct Move {
    /// How visible it is.
    cost: f64,
    target: usize,
    /// What [`Mesh::lost`] and [`Mesh::closer`] are afterwards.
    lost: f64,
    closer: f64,
}

fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}

/// What `work` gives for each number below `count`, on all processor cores.
fn in_parallel<T: Send>(count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    // Little work is done before other threads would have started.
    const PART: usize = 256;
    let threads = cores().min(count.div_ceil(PART));
    if threads < 2 {
        return (0..count).map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let run = || {
        let mut parts = Vec::new();
        loop {
            let part = next.fetch_add(1, Ordering::Relaxed);
            if part * PART >= count {
                return parts;
            }
            let range = part * PART..count.min((part + 1) * PART);
            parts.push((part, range.map(&work).collect::<Vec<T>>()));
        }
    };
    let mut parts: Vec<(usize, Vec<T>)> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..threads).map(|_| scope.spawn(run)).collect();
        threads.into_iter().flat_map(|t| t.join().expect("the work does not panic")).collect()
    });
    parts.sort_unstable_by_key(|p| p.0);
    parts.into_iter().flat_map(|p| p.1).collect()
}

/// Whether the surface ends at the line from a point to `other`, or folds back onto itself there.
/// `sides` is what lies around the point.
fn is_rim(sides: &[([usize; 3], DVec3)], other: usize) -> bool {
    let at_line = || sides.iter().enumerate().filter(|(_, side)| side.0.contains(&other));
    let goes_on = |(i, side): (usize, &([usize; 3], DVec3))| {
        at_line().any(|(j, next)| i != j && side.1.dot(next.1) > -0.5)
    };
    !at_line().all(goes_on)
}

struct Mesh<'a, F> {
    /// By point. Vertices at the same place, such as the two sides of a UV seam, are one point.
    places: Vec<DVec3>,
    point: Vec<u32>,
    quadrics: Vec<Quadric>,
    /// The planes that keep edges in place. Apart from the others, which could outweigh them.
    walls: Vec<Quadric>,
    /// How far the closest other layer is.
    gaps: Vec<f64>,
    /// The direction to it.
    toward: Vec<DVec3>,
    /// How much closer the surface already came to it.
    closer: Vec<f64>,
    /// How much was already lost at each point because vertices do not move alike.
    lost: Vec<f64>,
    /// The triangles at each point.
    around: Vec<Vec<u32>>,
    /// Their vertices, or `None` for those that are gone.
    triangles: Vec<Option<[u32; 3]>>,
    part: Vec<u32>,
    left: usize,
    apart: &'a F,
}

/// Makes simpler and simpler versions. `parts` holds the triangles of each part, `node` says
/// which vertices can be connected, and `apart` how much worse than its distance a removal
/// is, because the vertices do not move alike.
pub(crate) fn simplify(
    positions: &[Vec3],
    node: impl Fn(usize) -> usize,
    parts: &[&[u32]],
    apart: impl Fn(Removal) -> f32 + Sync,
) -> Vec<Level> {
    let (low, high) = (positions.iter())
        .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), p| (low.min(*p), high.max(*p)));
    let size = (high - low).max_element();
    if !size.is_finite() || size <= 0.0 {
        return Vec::new();
    }
    let mut mesh = Mesh::new(positions, node, size, parts, &apart);
    // The best move of each point. The costs of many are worked out at the same time.
    let mut best = in_parallel(mesh.places.len(), |point| mesh.best(point));
    // Whether something around a point has changed since then.
    let mut changed = vec![false; mesh.places.len()];
    let mut levels: Vec<Level> = Vec::new();
    let mut last = mesh.left;
    let mut error = size / 1600.0;
    for _ in 0..MOST_LEVELS {
        loop {
            let costs = best.iter().enumerate().filter_map(|(p, b)| Some((b.as_ref()?.cost, p)));
            let mut moves: Vec<(f64, usize)> = costs.filter(|c| c.0 <= error as f64).collect();
            if moves.is_empty() {
                break;
            }
            // Only the cheaper ones, because each changes the costs of others.
            let first = |a: &(f64, usize), b: &(f64, usize)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));
            let some = moves.len().div_ceil(2).max(256).min(moves.len());
            moves.select_nth_unstable_by(some - 1, first);
            moves.truncate(some);
            moves.sort_unstable_by(first);
            let mut again = Vec::new();
            for (_, point) in moves {
                let Some(best) = best[point].take_if(|b| !changed[point] && !changed[b.target]) else {
                    continue;
                };
                let target = best.target;
                mesh.collapse(point, best);
                for near in mesh.neighbors(target).into_iter().chain([target]) {
                    if !std::mem::replace(&mut changed[near], true) {
                        again.push(near);
                    }
                }
            }
            let new = in_parallel(again.len(), |i| mesh.best(again[i]));
            for (point, new) in again.iter().zip(new) {
                (best[*point], changed[*point]) = (new, false);
            }
        }
        if (mesh.left as f32) < last as f32 * (1.0 - WORTH) {
            last = mesh.left;
            levels.push(Level { error, parts: mesh.parts(parts.len()) });
        }
        error *= STEP;
    }
    levels
}

impl<'a, F: Fn(Removal) -> f32 + Sync> Mesh<'a, F> {
    fn new(
        positions: &[Vec3],
        node: impl Fn(usize) -> usize,
        size: f32,
        parts: &[&[u32]],
        apart: &'a F,
    ) -> Self {
        let mut points: HashMap<_, u32> = HashMap::new();
        let mut places = Vec::new();
        let point: Vec<u32> = (positions.iter().enumerate())
            .map(|(i, p)| {
                let key = (node(i), p.to_array().map(|v| (v / size * 1e5).round() as i64));
                *points.entry(key).or_insert_with(|| {
                    places.push(p.as_dvec3());
                    places.len() as u32 - 1
                })
            })
            .collect();
        let mut mesh = Self {
            quadrics: Vec::new(),
            walls: Vec::new(),
            gaps: vec![f64::INFINITY; places.len()],
            toward: vec![DVec3::ZERO; places.len()],
            closer: vec![0.0; places.len()],
            lost: vec![0.0; places.len()],
            around: vec![Vec::new(); places.len()],
            places,
            point,
            triangles: Vec::new(),
            part: Vec::new(),
            left: 0,
            apart,
        };
        for (part, indices) in parts.iter().enumerate() {
            for triangle in indices.as_chunks::<3>().0 {
                let [a, b, c] = mesh.points(*triangle);
                let whole = a != b && b != c && c != a;
                if whole {
                    for p in [a, b, c] {
                        mesh.around[p].push(mesh.triangles.len() as u32);
                    }
                    mesh.left += 1;
                }
                mesh.triangles.push(whole.then_some(*triangle));
                mesh.part.push(part as u32);
            }
        }
        let planes = in_parallel(mesh.places.len(), |point| mesh.planes(point));
        (mesh.quadrics, mesh.walls) = planes.into_iter().unzip();
        mesh.measure_gaps(size as f64 / 150.0);
        mesh
    }

    /// The planes around a point, and the walls along the edges there.
    fn planes(&self, point: usize) -> (Quadric, Quadric) {
        let (mut planes, mut walls) = (Quadric::default(), Quadric::default());
        let (sides, place) = (self.sides(point), self.places[point]);
        for (points, normal) in sides.iter().filter(|side| side.1 != DVec3::ZERO) {
            planes.add(&Quadric::plane(*normal, place, self.cross(*points).length() * 0.5));
            for other in points.iter().filter(|p| **p != point && is_rim(&sides, **p)) {
                // Keeps the edges of cloth and hair where they are.
                let along = self.places[*other] - place;
                let wall = along.cross(*normal).normalize_or_zero();
                walls.add(&Quadric::plane(wall, place, along.length_squared()));
            }
        }
        (planes, walls)
    }

    /// Finds other layers up to `reach` away. Mostly, a layer is a part of the mesh that hangs
    /// together.
    fn measure_gaps(&mut self, reach: f64) {
        let mut layer = vec![usize::MAX; self.places.len()];
        for start in 0..layer.len() {
            let mut open = vec![start];
            while let Some(point) = open.pop() {
                if layer[point] == usize::MAX {
                    layer[point] = start;
                    open.extend(self.triangles_at(point).flat_map(|(_, t)| self.points(t)));
                }
            }
        }
        let mut faces: Vec<Face> = (self.triangles.iter().flatten())
            .map(|t| {
                let points = self.points(*t);
                Face { points, corners: points.map(|p| self.places[p]), cross: self.cross(points) }
            })
            .collect();
        let mut boxes = Vec::new();
        FaceBox::build(&mut faces, 0, &layer, &mut boxes);
        let ways = in_parallel(self.places.len(), |point| {
            let normal: DVec3 = self.triangles_at(point).map(|(_, t)| self.cross(self.points(t))).sum();
            let beside = self.neighbors(point);
            let (place, own) = (self.places[point], layer[point]);
            // The other side of a flat strand of hair is a layer too.
            let is_other = |face: &Face| {
                layer[face.points[0]] != own
                    || face.cross.dot(normal) < 0.0
                        && !face.points.iter().any(|p| *p == point || beside.binary_search(p).is_ok())
            };
            let mut found = None;
            let mut nearest = reach * reach;
            let mut open = vec![(0.0, 0)];
            while let Some((far, index)) = open.pop() {
                let node: &FaceBox = &boxes[index];
                if far >= nearest || node.layer == Some(own) && node.all_along(normal) {
                    continue;
                }
                let Some(right) = node.right else {
                    for face in faces[node.faces.clone()].iter().filter(|f| is_other(f)) {
                        let way = closest_in_triangle(place, face.corners) - place;
                        if way.length_squared() < nearest {
                            (nearest, found) = (way.length_squared(), Some(way));
                        }
                    }
                    continue;
                };
                let mut sides = [index + 1, right].map(|side| (boxes[side].distance_squared(place), side));
                // The closest one comes out first.
                sides.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
                open.extend(sides);
            }
            found
        });
        for (point, way) in ways.into_iter().enumerate() {
            if let Some(way) = way {
                self.gaps[point] = way.length();
                // Layers that touch have no direction between them, but one is in front.
                self.toward[point] = way.try_normalize().unwrap_or_default();
            }
        }
    }

    fn points(&self, triangle: [u32; 3]) -> [usize; 3] {
        triangle.map(|v| self.point[v as usize] as usize)
    }

    fn cross(&self, [a, b, c]: [usize; 3]) -> DVec3 {
        (self.places[b] - self.places[a]).cross(self.places[c] - self.places[a])
    }

    fn triangles_at(&self, point: usize) -> impl Iterator<Item = (usize, [u32; 3])> {
        self.around[point].iter().filter_map(|&t| Some((t as usize, self.triangles[t as usize]?)))
    }

    fn neighbors(&self, point: usize) -> Vec<usize> {
        // Reserved at once, because this runs hundreds of thousands of times.
        let mut found = Vec::with_capacity(self.around[point].len() * 2);
        for (_, triangle) in self.triangles_at(point) {
            found.extend(self.points(triangle).into_iter().filter(|p| *p != point));
        }
        found.sort_unstable();
        found.dedup();
        found
    }

    /// The points and the direction of each triangle at a point.
    fn sides(&self, point: usize) -> Vec<([usize; 3], DVec3)> {
        let points = self.triangles_at(point).map(|(_, t)| self.points(t));
        let mut sides = Vec::with_capacity(self.around[point].len());
        sides.extend(points.map(|t| (t, self.cross(t).normalize_or_zero())));
        sides
    }

    /// The best neighbor to move a point onto, and how visible that is.
    fn best(&self, point: usize) -> Option<Move> {
        let neighbors = self.neighbors(point);
        let sides = self.sides(point);
        let rims: Vec<usize> = neighbors.iter().copied().filter(|n| is_rim(&sides, *n)).collect();
        let targets = match rims.len() {
            0 => &neighbors,
            _ => &rims,
        };
        let distance = |to: usize| {
            let far = |all: &[Quadric]| {
                let mut planes = all[point];
                planes.add(&all[to]);
                planes.distance(self.places[to])
            };
            far(&self.quadrics).max(far(&self.walls))
        };
        let mut targets: Vec<_> = targets.iter().map(|&t| (distance(t), t)).collect();
        targets.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut best: Option<Move> = None;
        for (distance, target) in targets {
            // The rest of the cost takes longer to find, and only adds to the distance.
            if best.is_some_and(|b| b.cost <= distance) {
                break;
            }
            if let Some((lost, closer)) = self.other_cost(point, target, &neighbors) {
                let (lost, closer) = (lost + self.lost[point], closer + self.closer[point]);
                // One layer must not come through another.
                let shows = closer > GAP * self.gaps[point];
                let cost = if shows { distance.max(closer) * SHOWS_THROUGH } else { distance } + lost;
                best = best.filter(|b| b.cost <= cost).or(Some(Move { cost, target, lost, closer }));
            }
        }
        best
    }

    /// Where each vertex at `from` goes if it moves onto `to`: to one that it shares a triangle
    /// with. So seams, and the borders between materials, stay closed and in place.
    fn moves(&self, from: usize, to: usize) -> Option<Vec<(u32, u32)>> {
        let corner = |t: [u32; 3], p: usize| t.into_iter().find(|v| self.point[*v as usize] as usize == p);
        let mut moves: Vec<(u32, u32, u32)> = Vec::new();
        for (i, t) in self.triangles_at(from) {
            if let (Some(a), Some(b)) = (corner(t, from), corner(t, to)) {
                moves.push((a, self.part[i], b));
            }
        }
        let known = |(i, t): (usize, [u32; 3])| {
            let vertex = corner(t, from);
            moves.iter().any(|m| Some(m.0) == vertex && m.1 == self.part[i])
        };
        if !self.triangles_at(from).all(known) {
            return None;
        }
        let mut moves: Vec<(u32, u32)> = moves.into_iter().map(|(a, _, b)| (a, b)).collect();
        moves.sort_unstable();
        moves.dedup();
        Some(moves)
    }

    fn removal(&self, from: u32, to: u32) -> Removal {
        let place = |v: u32| self.places[self.point[v as usize] as usize];
        let point = self.point[to as usize] as usize;
        let around = self.triangles_at(self.point[from as usize] as usize).map(|(_, t)| t);
        let around = around.filter(|t| t.contains(&from) && !self.points(*t).contains(&point));
        let covers = around.map(|t| {
            let corners = t.map(|v| if v == from { to } else { v });
            let shares = shares(place(from), corners.map(place));
            let there: DVec3 = corners.iter().zip(shares).map(|(v, share)| place(*v) * share).sum();
            (there.distance_squared(place(from)), corners, shares)
        });
        match covers.min_by(|a, b| a.0.total_cmp(&b.0)) {
            Some((_, corners, shares)) => Removal { from, corners, shares: shares.map(|s| s as f32) },
            None => Removal { from, corners: [to; 3], shares: [1.0, 0.0, 0.0] },
        }
    }

    /// What a removal costs apart from the distance, or `None` if it would break the mesh.
    fn other_cost(&self, from: usize, to: usize, neighbors: &[usize]) -> Option<(f64, f64)> {
        let mut shared = 0;
        for (_, triangle) in self.triangles_at(from) {
            let old = self.points(triangle);
            if old.contains(&to) {
                shared += 1;
                continue;
            }
            // Must not turn any triangle over.
            let new = old.map(|p| if p == from { to } else { p });
            let (before, after) = (self.cross(old), self.cross(new));
            if before.dot(after) <= 0.25 * before.length() * after.length() {
                return None;
            }
        }
        // Must not glue separate surfaces together.
        let others = self.neighbors(to);
        if neighbors.iter().filter(|n| others.binary_search(n).is_ok()).count() > shared {
            return None;
        }
        Some(self.loss(&self.moves(from, to)?))
    }

    /// How much worse than its distance a removal is, and how much closer the surface comes to
    /// the closest other layer.
    fn loss(&self, moves: &[(u32, u32)]) -> (f64, f64) {
        let of = |(a, b): &(u32, u32)| {
            let removal = self.removal(*a, *b);
            let place = |v: u32| self.places[self.point[v as usize] as usize];
            let there: DVec3 =
                (removal.corners.iter().zip(removal.shares)).map(|(v, share)| place(*v) * share as f64).sum();
            let from = self.point[*a as usize] as usize;
            let way = there - self.places[from];
            let toward = self.toward[from];
            let closer = if toward == DVec3::ZERO { way.length() } else { way.dot(toward) };
            ((self.apart)(removal) as f64, closer.max(0.0))
        };
        moves.iter().map(of).fold((0.0, 0.0), |a, b| (a.0.max(b.0), a.1.max(b.1)))
    }

    fn collapse(&mut self, from: usize, Move { target: to, lost, closer, .. }: Move) {
        let Some(moves) = self.moves(from, to) else { return };
        self.lost[to] = self.lost[to].max(lost);
        self.closer[to] = self.closer[to].max(closer);
        for t in std::mem::take(&mut self.around[from]) {
            let Some(triangle) = self.triangles[t as usize] else { continue };
            if self.points(triangle).contains(&to) {
                self.triangles[t as usize] = None;
                self.left -= 1;
                continue;
            }
            let moved = |v: u32| moves.iter().find(|m| m.0 == v).map_or(v, |m| m.1);
            self.triangles[t as usize] = Some(triangle.map(moved));
            self.around[to].push(t);
        }
        for all in [&mut self.quadrics, &mut self.walls] {
            let planes = all[from];
            all[to].add(&planes);
        }
        if self.gaps[from] < self.gaps[to] {
            (self.gaps[to], self.toward[to]) = (self.gaps[from], self.toward[from]);
        }
        self.around[to].retain(|t| self.triangles[*t as usize].is_some());
    }

    fn parts(&self, count: usize) -> Vec<Vec<u32>> {
        let mut parts = vec![Vec::new(); count];
        for (triangle, part) in self.triangles.iter().zip(&self.part) {
            parts[*part as usize].extend(triangle.iter().flatten());
        }
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet of 20 x 20 squares, bent by `height`, with a seam in the middle.
    fn sheet(height: impl Fn(f32, f32) -> f32) -> (Vec<Vec3>, Vec<u32>, Vec<u32>) {
        let mut positions = Vec::new();
        let (mut left, mut right) = (Vec::new(), Vec::new());
        for (half, indices) in [&mut left, &mut right].into_iter().enumerate() {
            let base = positions.len() as u32;
            for i in 0..=10 {
                for j in 0..=20 {
                    let (x, y) = ((half * 10 + i) as f32 / 20.0, j as f32 / 20.0);
                    positions.push(Vec3::new(x, y, height(x, y)));
                }
            }
            for i in 0..10 {
                for j in 0..20 {
                    let a = base + i * 21 + j;
                    indices.extend([a, a + 21, a + 1, a + 1, a + 21, a + 22]);
                }
            }
        }
        (positions, left, right)
    }

    fn area(positions: &[Vec3], indices: &[u32]) -> f32 {
        let corner = |i: u32| positions[i as usize];
        let areas = indices.as_chunks::<3>().0.iter().map(|&[a, b, c]| {
            (corner(b) - corner(a)).cross(corner(c) - corner(a)).z * 0.5 // negative if turned over
        });
        areas.sum()
    }

    #[test]
    fn a_flat_sheet_needs_few_triangles_and_keeps_its_shape() {
        let (positions, left, right) = sheet(|_, _| 0.0);
        let levels = simplify(&positions, |_| 0, &[&left, &right], |_| 0.0);
        let last = levels.last().unwrap();
        assert!(last.parts.iter().all(|p| (6..40).contains(&p.len())), "{:?}", last.parts);
        for (part, original) in last.parts.iter().zip([&left, &right]) {
            assert!((area(&positions, part) - 0.5).abs() < 1e-4, "the seam stays where it was");
            assert!(part.iter().all(|i| original.contains(i)));
        }
    }

    #[test]
    fn curves_keep_more_triangles_the_closer_they_are_seen() {
        let (positions, left, right) = sheet(|x, y| 0.2 * ((x * 5.0).sin() + (y * 4.0).cos()));
        let levels = simplify(&positions, |_| 0, &[&left, &right], |_| 0.0);
        assert!(levels.len() >= 2);
        for pair in levels.windows(2) {
            let count = |l: &Level| l.parts.iter().map(Vec::len).sum::<usize>();
            assert!(pair[0].error < pair[1].error && count(&pair[0]) > count(&pair[1]));
        }
    }

    #[test]
    fn vertices_that_move_differently_stay() {
        let (positions, left, right) = sheet(|_, _| 0.0);
        // As if there were an elbow just above half the height.
        let bone = |v: u32| if positions[v as usize].y > 0.51 { 1.0 } else { 0.0 };
        let apart = |r: Removal| {
            let between: f32 = r.corners.iter().zip(r.shares).map(|(v, share)| bone(*v) * share).sum();
            (bone(r.from) - between).abs()
        };
        let levels = simplify(&positions, |_| 0, &[&left, &right], apart);
        let last = levels.last().unwrap();
        for triangle in last.parts.iter().flat_map(|p| p.as_chunks::<3>().0) {
            let rows = triangle.map(|i| positions[i as usize].y);
            let bends = rows.iter().any(|y| *y > 0.51) && rows.iter().any(|y| *y < 0.51);
            assert!(!bends || rows.iter().all(|y| (0.49..0.56).contains(y)), "{rows:?} bends too");
        }
        assert!(last.parts.iter().flatten().count() < 600);
    }

    #[test]
    fn a_layer_close_to_another_keeps_its_shape_longer() {
        let (positions, left, right) = sheet(|x, y| 0.004 * ((x * 9.0).sin() + (y * 9.0).cos()));
        let count = |gap: f32| {
            // The second sheet lies `gap` behind the first.
            let behind = positions.iter().map(|p| *p - Vec3::Z * gap);
            let all: Vec<Vec3> = positions.iter().copied().chain(behind).collect();
            let back: Vec<u32> = left.iter().chain(&right).map(|i| i + positions.len() as u32).collect();
            let levels = simplify(&all, |_| 0, &[&left, &right, &back], |_| 0.0);
            let level = levels.iter().rfind(|l| l.error < 0.002).unwrap();
            level.parts.iter().map(Vec::len).sum::<usize>()
        };
        assert!(count(0.0015) > count(0.5) * 3 / 2, "{} {}", count(0.0015), count(0.5));
    }

    #[test]
    fn broken_meshes_are_left_alone() {
        assert!(simplify(&[], |_| 0, &[], |_| 0.0).is_empty());
        let nan = [Vec3::NAN; 3];
        assert!(simplify(&nan, |_| 0, &[&[0, 1, 2]], |_| 0.0).is_empty());
        let line = [Vec3::ZERO, Vec3::X, Vec3::X];
        assert!(simplify(&line, |_| 0, &[&[0, 1, 2]], |_| 0.0).is_empty());
    }

    #[test]
    fn finds_the_closest_other_layer() {
        // Many bent sheets on top of each other, a little apart.
        let (mut positions, mut parts, mut layer) = (Vec::new(), Vec::new(), Vec::new());
        for k in 0..12 {
            let (sheet, left, right) = sheet(|x, y| {
                0.004 * k as f32 + 0.003 * ((x * 9.0 + k as f32).sin() + (y * 7.0 * k as f32).cos())
            });
            let base = positions.len() as u32;
            positions.extend(sheet);
            layer.resize(positions.len(), k);
            parts.push([left, right].concat().iter().map(|i| i + base).collect::<Vec<u32>>());
        }
        let parts: Vec<&[u32]> = parts.iter().map(Vec::as_slice).collect();
        let mesh = Mesh::new(&positions, |v| layer[v], 1.0, &parts, &|_| 0.0);
        let mut close = 0;
        for (v, point) in mesh.point.iter().map(|p| *p as usize).enumerate() {
            let others = mesh.triangles.iter().flatten().filter(|t| layer[t[0] as usize] != layer[v]);
            let gaps = others.map(|t| {
                let corners = mesh.points(*t).map(|p| mesh.places[p]);
                closest_in_triangle(mesh.places[point], corners).distance(mesh.places[point])
            });
            let gap = gaps.fold(f64::INFINITY, f64::min);
            let expected = if gap < 1.0 / 150.0 { gap } else { f64::INFINITY };
            assert!(mesh.gaps[point] == expected || (mesh.gaps[point] - expected).abs() < 1e-9);
            close += (gap < 1.0 / 150.0) as usize;
        }
        assert!(close > positions.len() / 4 && close < positions.len());
    }

    #[test]
    fn parallel_results_keep_their_order() {
        for count in [0, 1, 255, 256, 257, 5000] {
            assert!(in_parallel(count, |i| i * 3).into_iter().eq((0..count).map(|i| i * 3)));
        }
    }
}
