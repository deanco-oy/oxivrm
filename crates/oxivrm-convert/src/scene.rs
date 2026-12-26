//! What every file format is read into.

use oxivrm::glam::{Mat4, Quat, Vec3};

use crate::names::Bones;

/// A local transform.
#[derive(Debug, Clone, Copy)]
pub struct Local {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Local {
    pub const IDENTITY: Self = Self { translation: Vec3::ZERO, rotation: Quat::IDENTITY, scale: Vec3::ONE };
}

#[derive(Debug, Clone)]
pub struct Node {
    pub name: String,
    pub parent: Option<usize>,
    pub rest: Local,
    /// World transform that the character's skin was attached in.
    pub bind: Option<Mat4>,
}

/// Gives the local transform of a node at a time in seconds.
pub type Sampler = Box<dyn Fn(usize, f64) -> Local>;

/// The weight of a VRM expression over time.
pub struct Face {
    pub expression: &'static str,
    /// Times in seconds and weights.
    pub keys: Vec<(f64, f32)>,
}

pub struct Clip {
    pub name: String,
    pub duration: f64,
    /// Frames per second worth sampling.
    pub rate: f64,
    /// For each node, whether the clip moves it.
    pub keyed: Vec<bool>,
    pub faces: Vec<Face>,
    pub sample: Sampler,
    pub warnings: Vec<String>,
}

impl Clip {
    /// Whether it moves the body, and not only the face.
    pub fn moves(&self, bones: &Bones) -> bool {
        bones.values().any(|i| self.keyed[*i])
    }
}

pub struct Scene {
    pub nodes: Vec<Node>,
    /// `None` if they have to be found by their names.
    pub bones: Option<Bones>,
    /// `None` if the format does not say which way is up.
    pub up: Option<Vec3>,
    pub clips: Vec<Clip>,
}

#[derive(Debug, Clone, Copy)]
pub struct World {
    pub position: Vec3,
    pub rotation: Quat,
}

/// Node indices, parents before children. Loops are cut open first, and so are
/// chains far longer than any skeleton, which would take forever to follow.
pub fn order(nodes: &mut [Node]) -> Vec<usize> {
    let mut children = vec![Vec::new(); nodes.len()];
    let mut roots = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        match node.parent {
            Some(parent) if parent < nodes.len() => children[parent].push(i),
            _ => roots.push(i),
        }
    }
    let mut seen = vec![false; nodes.len()];
    let mut order = Vec::with_capacity(nodes.len());
    // What no root leads to is part of a loop or hangs below one.
    for start in roots.into_iter().chain(0..children.len()) {
        if seen[start] {
            continue;
        }
        (nodes[start].parent, seen[start]) = (None, true);
        let mut open = vec![(start, 0)];
        while let Some((i, depth)) = open.pop() {
            order.push(i);
            for &child in &children[i] {
                if !seen[child] {
                    seen[child] = true;
                    if depth == 500 {
                        nodes[child].parent = None;
                    }
                    open.push((child, (depth + 1) % 501));
                }
            }
        }
    }
    order
}

/// World transforms of all nodes, from their local ones.
pub fn worlds(nodes: &[Node], order: &[usize], local: impl Fn(usize) -> Local) -> Vec<World> {
    let mut out = vec![World { position: Vec3::ZERO, rotation: Quat::IDENTITY }; nodes.len()];
    update(nodes, order, local, &mut vec![Mat4::IDENTITY; nodes.len()], &mut out);
    out
}

/// The same for some nodes, in lists that are used again. `order` has everything above them too.
pub fn update(
    nodes: &[Node],
    order: &[usize],
    local: impl Fn(usize) -> Local,
    matrices: &mut [Mat4],
    out: &mut [World],
) {
    for &i in order {
        let l = local(i);
        let matrix = Mat4::from_scale_rotation_translation(l.scale, l.rotation, l.translation);
        let (above, turn) =
            nodes[i].parent.map_or((Mat4::IDENTITY, Quat::IDENTITY), |p| (matrices[p], out[p].rotation));
        matrices[i] = above * matrix;
        let rotation = (turn * l.rotation).normalize();
        out[i] = World { position: matrices[i].w_axis.truncate(), rotation };
    }
}

/// Frames per second that keep what the most densely keyed track has.
pub fn rate<'a>(tracks: impl Iterator<Item = &'a [f64]>) -> f64 {
    let spacing = |times: &[f64]| (times[times.len() - 1] - times[0]) / (times.len() - 1) as f64;
    let dense =
        tracks.filter(|t| t.len() > 2).map(spacing).filter(|s| *s > 0.0).fold(f64::INFINITY, f64::min);
    let rate = 1.0 / dense;
    // Few keys mean smooth curves between them, which need sampling too.
    if rate < 23.0 { 30.0 } else { rate.min(60.0) }
}
