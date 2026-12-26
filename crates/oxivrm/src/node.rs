//! The avatar's node hierarchy.

use glam::{EulerRot, Mat4, Quat, Vec3};

use crate::gltf::Gltf;

/// One node of the avatar. Change `translation`, `rotation` or `scale` freely;
/// [`crate::Vrm::update`] then brings the world transforms up to date.
#[derive(Debug, Clone)]
pub struct Node {
    /// The node's name in the file.
    pub name: Option<String>,
    /// Local translation.
    pub translation: Vec3,
    /// Local rotation.
    pub rotation: Quat,
    /// Local scale.
    pub scale: Vec3,
    /// Index of the glTF mesh drawn at this node.
    pub mesh: Option<usize>,
    /// Index of the glTF skin used by that mesh.
    pub skin: Option<usize>,
    pub(crate) parent: Option<usize>,
    pub(crate) children: Vec<usize>,
    pub(crate) world: Mat4,
    pub(crate) world_rotation: Quat,
}

impl Node {
    /// Index of the parent node.
    pub fn parent(&self) -> Option<usize> {
        self.parent
    }

    /// Indices of the child nodes.
    pub fn children(&self) -> &[usize] {
        &self.children
    }

    /// The local-to-world matrix as of the last update.
    pub fn world(&self) -> Mat4 {
        self.world
    }

    /// The world rotation as of the last update, without scale.
    pub fn world_rotation(&self) -> Quat {
        self.world_rotation
    }

    /// The local transform as a matrix.
    pub fn local(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
}

/// Where the whole avatar stands in your world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// Position of the avatar's origin, between the feet.
    pub translation: Vec3,
    /// Rotation. With the identity, every avatar faces +Z.
    pub rotation: Quat,
    /// Uniform scale. Spring bones adapt to it.
    pub scale: f32,
}

impl Default for Placement {
    fn default() -> Self {
        Self { translation: Vec3::ZERO, rotation: Quat::IDENTITY, scale: 1.0 }
    }
}

/// All nodes of the avatar. Indices equal the glTF node indices.
#[derive(Debug, Clone)]
pub struct Nodes {
    list: Vec<Node>,
    order: Vec<usize>,
    /// For each node, its place among all nodes when children directly follow their parents, and
    /// the place after its last descendant.
    spans: Vec<(usize, usize)>,
    /// Where the avatar stands.
    pub placement: Placement,
    /// Half turn that makes VRM 0.x avatars face +Z like VRM 1.0 ones.
    facing: Quat,
}

impl std::ops::Index<usize> for Nodes {
    type Output = Node;
    fn index(&self, index: usize) -> &Node {
        &self.list[index]
    }
}

impl std::ops::IndexMut<usize> for Nodes {
    fn index_mut(&mut self, index: usize) -> &mut Node {
        &mut self.list[index]
    }
}

impl Nodes {
    pub(crate) fn new(gltf: &Gltf, turn_around: bool) -> Self {
        let mut list: Vec<Node> = Vec::with_capacity(gltf.json.nodes.len());
        for node in &gltf.json.nodes {
            let (mut scale, mut rotation, mut translation) = (Vec3::ONE, Quat::IDENTITY, Vec3::ZERO);
            if let Some(matrix) = node.matrix {
                let parts = Mat4::from_cols_array(&matrix).to_scale_rotation_translation();
                if parts.0.is_finite() && parts.1.is_finite() && parts.2.is_finite() {
                    (scale, rotation, translation) = parts;
                }
            }
            list.push(Node {
                name: node.name.clone(),
                translation: node.translation.map_or(translation, Vec3::from),
                rotation: normalized(node.rotation.map_or(rotation, Quat::from_array)),
                scale: node.scale.map_or(scale, Vec3::from),
                mesh: node.mesh.filter(|m| *m < gltf.json.meshes.len()),
                skin: node.skin.filter(|s| *s < gltf.json.skins.len()),
                parent: None,
                children: Vec::new(),
                world: Mat4::IDENTITY,
                world_rotation: Quat::IDENTITY,
            });
        }
        // The topmost node above each node, or one on the way to it. Walking up again and again
        // would take forever in a file with a very long chain.
        let mut tops: Vec<usize> = (0..list.len()).collect();
        let mut top_of = |mut node: usize, above: Option<usize>| {
            if let Some(above) = above {
                tops[node] = above;
            }
            while tops[node] != node {
                tops[node] = tops[tops[node]];
                node = tops[node];
            }
            node
        };
        for (parent, node) in gltf.json.nodes.iter().enumerate() {
            for &child in &node.children {
                // First parent wins, and a link that would close a loop is dropped.
                if child < list.len() && list[child].parent.is_none() && top_of(parent, None) != child {
                    list[child].parent = Some(parent);
                    list[parent].children.push(child);
                    top_of(child, Some(parent));
                }
            }
        }
        let (order, _) = dependency_order(list.len(), |i, deps| deps.extend(list[i].parent));
        let facing = match turn_around {
            true => Quat::from_euler(EulerRot::YXZ, std::f32::consts::PI, 0.0, 0.0),
            false => Quat::IDENTITY,
        };
        let spans = spans(&list, &order);
        let mut nodes = Self { list, order, spans, placement: Placement::default(), facing };
        nodes.update_all();
        nodes
    }

    /// Number of nodes.
    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// Whether there are no nodes.
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Iterates over the nodes in glTF index order.
    pub fn iter(&self) -> std::slice::Iter<'_, Node> {
        self.list.iter()
    }

    /// The matrix above the top-level nodes: the placement, plus the half turn
    /// that makes VRM 0.x avatars face +Z. An engine that keeps its own scene
    /// graph must put this on the avatar's root.
    pub fn root(&self) -> Mat4 {
        let Placement { translation, scale, .. } = self.placement;
        Mat4::from_scale_rotation_translation(Vec3::splat(scale), self.root_rotation(), translation)
    }

    fn root_rotation(&self) -> Quat {
        self.placement.rotation * self.facing
    }

    /// Recomputes every world transform from the local ones.
    pub fn update_all(&mut self) {
        for i in 0..self.order.len() {
            self.update_one(self.order[i]);
        }
    }

    /// Recomputes one world transform, trusting that of the parent.
    pub(crate) fn update_one(&mut self, index: usize) {
        let (world, rotation) = self.parent_world(index);
        let node = &mut self.list[index];
        node.world = world * node.local();
        node.world_rotation = normalized(rotation * node.rotation);
    }

    /// These nodes and everything below them, parents first.
    pub(crate) fn below(&self, nodes: impl Iterator<Item = usize>) -> Vec<usize> {
        let mut inside = vec![false; self.list.len()];
        nodes.for_each(|node| inside[node] = true);
        for &i in &self.order {
            inside[i] |= self.list[i].parent.is_some_and(|parent| inside[parent]);
        }
        self.order.iter().copied().filter(|i| inside[*i]).collect()
    }

    pub(crate) fn parent_world(&self, index: usize) -> (Mat4, Quat) {
        match self.list[index].parent {
            Some(parent) => (self.list[parent].world, self.list[parent].world_rotation),
            None => (self.root(), self.root_rotation()),
        }
    }

    pub(crate) fn position(&self, index: usize) -> Vec3 {
        self.list[index].world.w_axis.truncate()
    }

    /// Whether `ancestor` is above `node`, or is `node` itself.
    pub fn is_ancestor(&self, ancestor: usize, node: usize) -> bool {
        let (first, end) = self.spans[ancestor];
        (first..end).contains(&self.spans[node].0)
    }

    /// For each node, the closest one at or above it that passes.
    pub(crate) fn closest_above(&self, passes: impl Fn(usize) -> bool) -> Vec<Option<usize>> {
        let mut found = vec![None; self.list.len()];
        for &i in &self.order {
            let above = self.list[i].parent.and_then(|parent| found[parent]);
            found[i] = if passes(i) { Some(i) } else { above };
        }
        found
    }
}

/// `order` has parents first.
fn spans(list: &[Node], order: &[usize]) -> Vec<(usize, usize)> {
    let mut sizes = vec![1; list.len()];
    for &i in order.iter().rev() {
        if let Some(parent) = list[i].parent {
            sizes[parent] += sizes[i];
        }
    }
    let mut spans = vec![(0, 0); list.len()];
    // Where the next child of each node goes, and the next node without a parent.
    let (mut free, mut next) = (vec![0; list.len()], 0);
    for &i in order {
        let place = list[i].parent.map_or(&mut next, |parent| &mut free[parent]);
        let first = *place;
        *place += sizes[i];
        free[i] = first + 1;
        spans[i] = (first, first + sizes[i]);
    }
    spans
}

pub(crate) fn normalized(q: Quat) -> Quat {
    match q.length_squared() {
        l if l.is_finite() && l > 1e-12 => q.normalize(),
        _ => Quat::IDENTITY,
    }
}

/// Orders `0..count` so that everything comes after what it depends on. Links
/// that close a loop are ignored; the flag says whether there was one.
pub(crate) fn dependency_order(
    count: usize,
    mut dependencies: impl FnMut(usize, &mut Vec<usize>),
) -> (Vec<usize>, bool) {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        New,
        Open,
        Done,
    }
    let mut state = vec![State::New; count];
    let (mut order, mut looped) = (Vec::with_capacity(count), false);
    let (mut stack, mut found) = (Vec::new(), Vec::new());
    for start in 0..count {
        stack.push((start, false));
        while let Some((i, leaving)) = stack.pop() {
            if leaving {
                state[i] = State::Done;
                order.push(i);
            } else if state[i] == State::New {
                state[i] = State::Open;
                stack.push((i, true));
                dependencies(i, &mut found);
                for d in found.drain(..).rev() {
                    match state[d] {
                        State::New => stack.push((d, false)),
                        State::Open => looped = true,
                        State::Done => {}
                    }
                }
            } else if state[i] == State::Open {
                looped = true;
            }
        }
    }
    (order, looped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dependencies_come_first_and_loops_end() {
        let links = [vec![2], vec![0], vec![], vec![4], vec![3]];
        let (order, looped) = dependency_order(5, |i, d| d.extend(&links[i]));
        let at = |n| order.iter().position(|x| *x == n).unwrap();
        assert!(at(2) < at(0) && at(0) < at(1));
        assert_eq!(order.len(), 5);
        assert!(looped);
        assert!(!dependency_order(3, |i, d| d.extend(&links[i])).1);
    }
}
