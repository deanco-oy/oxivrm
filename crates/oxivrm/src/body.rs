//! Finds where on an avatar a click or a touch lands.

use std::collections::{BTreeMap, HashMap, HashSet};

use glam::{Mat4, Vec3};

use crate::{Alpha, Bone, FirstPerson, Gltf, Nodes, Vrm, gltf::Primitive};

/// Where a ray meets an avatar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// The point on the skin, clothes or hair, in the world.
    pub position: Vec3,
    /// The direction away from the surface, toward where the ray came from.
    pub normal: Vec3,
    /// Meters from the start of the ray.
    pub distance: f32,
    /// The bone that carries this part of the body. Hair counts as the head and
    /// a skirt as the hips. `None` for something that hangs from no bone.
    pub bone: Option<Bone>,
    /// The node that moves this part the most, such as a joint of the hair.
    pub node: usize,
    /// The node whose mesh was hit.
    pub mesh: usize,
}

/// The shape of an avatar, to find out where a click or a touch lands.
///
/// ```no_run
/// # use oxivrm::{*, glam::Vec3};
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let gltf = Gltf::from_vec(std::fs::read("avatar.vrm")?)?;
/// let mut avatar = Vrm::from_gltf(&gltf)?;
/// let body = Body::new(&gltf, &avatar);
/// drop(gltf);
/// // On a click, with the ray from the camera through the mouse:
/// let (eye, direction) = (Vec3::new(0.0, 1.4, 2.0), Vec3::NEG_Z);
/// if let Some(hit) = body.hit(&avatar.nodes, eye, direction) {
///     match hit.bone {
///         Some(Bone::Head) => drop(avatar.expressions.fade(Preset::Happy, 1.0, 0.3)),
///         bone => println!("touched {bone:?} at {}", hit.position),
///     }
/// }
/// # Ok(()) }
/// ```
///
/// It follows the real triangles in the current pose, and is as large or small as
/// the avatar. It is apart from [`Vrm`] because it needs memory for the meshes,
/// which only apps that use it should pay for.
///
/// [`Body::new`] takes 10 to 20 ms for a typical avatar and over 100 ms for a very
/// detailed one, so a program with a window should call it on another thread. A ray
/// usually takes far less than a millisecond.
///
/// Loose clothes count as the bone that carries them. A jacket that hangs in front
/// of an arm is part of the chest.
///
/// It leaves out three things: movements of the face, which are small, holes that
/// only a texture cuts out, and whether something else stands in front.
#[derive(Debug, Clone)]
pub struct Body {
    vertices: Vec<Vertex>,
    triangles: Vec<[u32; 3]>,
    parts: Vec<Part>,
    joints: Vec<Joint>,
    /// For each node, the bone it belongs to.
    bones: Vec<Option<Bone>>,
    hidden: HashSet<usize>,
}

#[derive(Debug, Clone, Copy)]
struct Vertex {
    position: Vec3,
    /// Indices in `joints`.
    joints: [u16; 4],
    weights: [f32; 4],
}

impl Vertex {
    fn influences(&self) -> impl Iterator<Item = (u16, f32)> {
        self.joints.into_iter().zip(self.weights).filter(|(_, w)| *w > 0.0)
    }
}

#[derive(Debug, Clone, Copy)]
struct Joint {
    node: usize,
    inverse_bind: Mat4,
}

/// Some triangles that lie close together.
#[derive(Debug, Clone)]
struct Part {
    triangles: std::ops::Range<usize>,
    mesh: usize,
    double_sided: bool,
    /// For each joint that moves any of it, a box around the vertices it moves.
    /// Every vertex is a mixture of points in these boxes once they are posed, so
    /// what surrounds the posed boxes also surrounds the triangles.
    boxes: Vec<(u16, Vec3, Vec3)>,
}

/// Triangles in a part. Fewer means less to test, but more boxes.
const PART: usize = 128;

type VertexKey = (BTreeMap<String, usize>, Vec<BTreeMap<String, usize>>);

fn vectors(values: &[f32]) -> impl Iterator<Item = Vec3> {
    values.chunks_exact(3).map(Vec3::from_slice)
}

impl Body {
    /// Reads the meshes. `gltf` is the avatar's file and is not needed afterwards.
    /// Meshes that cannot be read are left out, as are those that only the avatar
    /// itself sees in first person.
    pub fn new(gltf: &Gltf, vrm: &Vrm) -> Self {
        let nodes = &vrm.nodes;
        let mut bones = vec![None; nodes.len()];
        for bone in Bone::ALL {
            if let Some(node) = vrm.humanoid.node(bone) {
                bones[node] = Some(bone);
            }
        }
        let above = |node: usize| std::iter::successors(Some(node), |n| nodes[*n].parent());
        // Sleeves often hang from a helper beside the arm that a constraint turns
        // along with it. It sits where the arm begins, but belongs to the shoulder.
        for constraint in vrm.constraints.list() {
            let node = constraint.node;
            let Some(parent) = above(node).find_map(|n| bones[n]).filter(|_| bones[node].is_none()) else {
                continue;
            };
            let size = nodes.placement.scale.abs();
            let beside = |bone: &Bone| {
                let other = vrm.humanoid.node(*bone).map(|n| nodes.position(n));
                bone.parent() == Some(parent)
                    && other.is_some_and(|p| p.distance(nodes.position(node)) < 0.005 * size)
            };
            bones[node] = Bone::ALL.into_iter().find(beside);
        }
        let owners = nodes.closest_above(|n| bones[n].is_some());
        let bones = owners.into_iter().map(|owner| bones[owner?]).collect();
        let mut body = Self {
            vertices: Vec::new(),
            triangles: Vec::new(),
            parts: Vec::new(),
            joints: Vec::new(),
            bones,
            hidden: HashSet::new(),
        };
        let mut skins: HashMap<usize, std::ops::Range<usize>> = HashMap::new();
        // A small file could fill all memory by using the same mesh again and again.
        let most = gltf.binary_size().max(1 << 23);
        for (index, node) in nodes.iter().enumerate() {
            let Some(mesh) = node.mesh.and_then(|m| gltf.json.meshes.get(m)) else { continue };
            if vrm.first_person.contains(&(index, FirstPerson::FirstPersonOnly)) {
                continue;
            }
            let joints = match node.skin {
                Some(skin) => {
                    skins.entry(skin).or_insert_with(|| body.add_skin(gltf, nodes, skin, index)).clone()
                }
                None => {
                    body.joints.push(Joint { node: index, inverse_bind: Mat4::IDENTITY });
                    body.joints.len() - 1..body.joints.len()
                }
            };
            if joints.is_empty() || joints.end > u16::MAX as usize {
                continue;
            }
            // Many exporters give every part of a mesh the same vertices. Keep them once.
            let mut known: HashMap<VertexKey, Option<(u32, u32)>> = HashMap::new();
            for primitive in &mesh.primitives {
                if body.vertices.len().max(body.triangles.len()) > most {
                    break;
                }
                let material = primitive.material.and_then(|m| vrm.materials.get(m));
                let invisible = material.is_some_and(|m| m.alpha == Alpha::Blend && m.color[3] < 0.01);
                if !matches!(primitive.mode, None | Some(4)) || invisible {
                    continue;
                }
                let key = (primitive.attributes.clone(), primitive.targets.clone());
                let weights = vrm.expressions.morph_weights(index);
                let added = *known
                    .entry(key)
                    .or_insert_with(|| body.add_vertices(gltf, primitive, weights, joints.clone()));
                let Some((base, count)) = added else { continue };
                let indices = match primitive.indices {
                    Some(indices) => gltf.read_u32(indices).unwrap_or_default(),
                    None => (0..count).collect(),
                };
                let double_sided = material.is_some_and(|m| m.double_sided);
                body.add_parts(&indices, base, count, index, double_sided);
            }
        }
        body.vertices.shrink_to_fit();
        body.triangles.shrink_to_fit();
        body
    }

    fn add_skin(&mut self, gltf: &Gltf, nodes: &Nodes, skin: usize, mesh: usize) -> std::ops::Range<usize> {
        let start = self.joints.len();
        let Some(skin) = gltf.json.skins.get(skin) else { return start..start };
        let binds = skin.inverse_bind_matrices.and_then(|a| gltf.read_f32(a).ok()).unwrap_or_default();
        let mut binds = binds.chunks_exact(16).map(Mat4::from_cols_slice);
        for &node in &skin.joints {
            let inverse_bind = binds.next().unwrap_or(Mat4::IDENTITY);
            // Vertices count on the order, so a broken joint keeps its place.
            let node = if node < nodes.len() { node } else { mesh };
            self.joints.push(Joint { node, inverse_bind });
        }
        start..self.joints.len()
    }

    /// Returns the index of the first new vertex and their number.
    fn add_vertices(
        &mut self,
        gltf: &Gltf,
        primitive: &Primitive,
        morph_weights: &[f32],
        joints: std::ops::Range<usize>,
    ) -> Option<(u32, u32)> {
        let read = |from: &BTreeMap<String, usize>, name: &str| gltf.read_f32(*from.get(name)?).ok();
        let mut positions: Vec<Vec3> = vectors(&read(&primitive.attributes, "POSITION")?).collect();
        // Some avatars get their figure from morphs that are always on.
        for (target, weight) in primitive.targets.iter().zip(morph_weights).filter(|(_, w)| **w != 0.0) {
            let moves = read(target, "POSITION").unwrap_or_default();
            positions.iter_mut().zip(vectors(&moves)).for_each(|(p, by)| *p += by * *weight);
        }
        let count = positions.len();
        let four = |name| read(&primitive.attributes, name).filter(|v| v.len() == count * 4);
        let (own_joints, own_weights) = (four("JOINTS_0"), four("WEIGHTS_0"));
        let base = self.vertices.len();
        let (from, to) = (u32::try_from(base).ok()?, u32::try_from(base + count).ok()?);
        for (i, position) in positions.into_iter().enumerate() {
            let (mut joint, mut weight) = ([joints.start as u16; 4], [0.0; 4]);
            if let (Some(own_joints), Some(own_weights)) = (&own_joints, &own_weights) {
                for k in 0..4 {
                    let at = own_joints[i * 4 + k] as usize;
                    if at < joints.len() {
                        (joint[k], weight[k]) = ((joints.start + at) as u16, own_weights[i * 4 + k].max(0.0));
                    }
                }
            }
            let sum: f32 = weight.iter().sum();
            let sound = sum > 0.0 && sum.is_finite();
            let weights = if sound { weight.map(|w| w / sum) } else { [1.0, 0.0, 0.0, 0.0] };
            self.vertices.push(Vertex { position, joints: joint, weights });
        }
        Some((from, to - from))
    }

    fn add_parts(&mut self, indices: &[u32], base: u32, count: u32, mesh: usize, double_sided: bool) {
        let joint_of = |t: &[u32; 3]| {
            let influences = t.iter().flat_map(|i| self.vertices[*i as usize].influences());
            influences.max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |i| i.0)
        };
        let mut triangles: Vec<[u32; 3]> = indices
            .chunks_exact(3)
            .filter(|t| t.iter().all(|i| *i < count))
            .map(|t| [t[0] + base, t[1] + base, t[2] + base])
            // One broken vertex would make a box without end.
            .filter(|t| t.iter().all(|i| self.vertices[*i as usize].position.is_finite()))
            .collect();
        triangles.sort_by_cached_key(joint_of);
        for part in triangles.chunk_by(|a, b| joint_of(a) == joint_of(b)).flat_map(|p| p.chunks(PART)) {
            let mut boxes: Vec<(u16, Vec3, Vec3)> = Vec::new();
            for vertex in part.iter().flatten().map(|i| &self.vertices[*i as usize]) {
                let p = vertex.position;
                for (joint, _) in vertex.influences() {
                    match boxes.iter_mut().find(|b| b.0 == joint) {
                        Some((_, low, high)) => (*low, *high) = (low.min(p), high.max(p)),
                        None => boxes.push((joint, p, p)),
                    }
                }
            }
            let start = self.triangles.len();
            self.triangles.extend(part);
            self.parts.push(Part { triangles: start..self.triangles.len(), mesh, double_sided, boxes });
        }
    }

    /// Leaves out the mesh at a node, or counts it again. Use it for clothes that
    /// you hide.
    pub fn set_visible(&mut self, node: usize, visible: bool) {
        match visible {
            true => self.hidden.remove(&node),
            false => self.hidden.insert(node),
        };
    }

    /// The first point where a ray meets the avatar, as of its last update.
    /// `direction` can have any length. `nodes` are those of the avatar that this
    /// was made from.
    pub fn hit(&self, nodes: &Nodes, origin: Vec3, direction: Vec3) -> Option<Hit> {
        let direction = direction.try_normalize().filter(|_| origin.is_finite())?;
        if nodes.len() != self.bones.len() {
            return None;
        }
        let world = |joint: &Joint| nodes[joint.node].world() * joint.inverse_bind;
        let matrices: Vec<Mat4> = self.joints.iter().map(world).collect();
        let place = |vertex: &Vertex| -> Vec3 {
            let place = |(j, w): (u16, f32)| matrices[j as usize].transform_point3(vertex.position) * w;
            vertex.influences().map(place).sum()
        };
        let mut nearest = f32::INFINITY;
        let mut found = None;
        for part in self.parts.iter().filter(|p| !self.hidden.contains(&p.mesh)) {
            if !part.is_near(&matrices, origin, direction, nearest) {
                continue;
            }
            for triangle in &self.triangles[part.triangles.clone()] {
                let corners = triangle.map(|i| place(&self.vertices[i as usize]));
                if let Some((distance, shares)) = meet(corners, origin, direction, part.double_sided) {
                    if distance < nearest {
                        nearest = distance;
                        found = Some((part, triangle, corners, shares));
                    }
                }
            }
        }
        let (part, triangle, [a, b, c], shares) = found?;
        let mut pulls: Vec<(usize, f32)> = Vec::new();
        for (i, share) in triangle.iter().zip(shares) {
            for (joint, weight) in self.vertices[*i as usize].influences() {
                let (node, pull) = (self.joints[joint as usize].node, weight * share);
                match pulls.iter_mut().find(|p| p.0 == node) {
                    Some(known) => known.1 += pull,
                    None => pulls.push((node, pull)),
                }
            }
        }
        // Twist helpers and joints of clothes add up with the bone they belong to.
        let bone_of = |node: usize| self.bones[node];
        let of_bone = |bone| -> f32 { pulls.iter().filter(|p| bone_of(p.0) == bone).map(|p| p.1).sum() };
        let strongest = pulls.iter().max_by(|a, b| of_bone(bone_of(a.0)).total_cmp(&of_bone(bone_of(b.0))));
        let bone = strongest.and_then(|p| bone_of(p.0));
        let same_bone = pulls.iter().filter(|p| bone_of(p.0) == bone);
        let node = same_bone.max_by(|a, b| a.1.total_cmp(&b.1)).map_or(part.mesh, |p| p.0);
        let normal = (b - a).cross(c - a).normalize_or(-direction);
        let normal = if normal.dot(direction) > 0.0 { -normal } else { normal };
        let position = origin + direction * nearest;
        Some(Hit { position, normal, distance: nearest, bone, node, mesh: part.mesh })
    }
}

impl Part {
    /// Whether a ray may meet it closer than `nearest`.
    fn is_near(&self, matrices: &[Mat4], origin: Vec3, direction: Vec3, nearest: f32) -> bool {
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for &(joint, from, to) in &self.boxes {
            let m = &matrices[joint as usize];
            let (center, half) = (m.transform_point3((from + to) * 0.5), (to - from) * 0.5);
            let reach = m.x_axis.truncate().abs() * half.x
                + m.y_axis.truncate().abs() * half.y
                + m.z_axis.truncate().abs() * half.z;
            (low, high) = (low.min(center - reach), high.max(center + reach));
        }
        // Rounding must not cut off a flat part.
        let room = Vec3::splat((high - low).max_element() * 1e-4);
        let (low, high) = (low - room, high + room);
        // Along an axis that the ray does not move on, it is either always inside or never.
        let (mut enter, mut leave) = (0.0f32, nearest);
        for axis in 0..3 {
            let (from, to) = (low[axis] - origin[axis], high[axis] - origin[axis]);
            if direction[axis].abs() < 1e-9 {
                if from > 0.0 || to < 0.0 {
                    return false;
                }
                continue;
            }
            let (a, b) = (from / direction[axis], to / direction[axis]);
            (enter, leave) = (enter.max(a.min(b)), leave.min(a.max(b)));
        }
        enter <= leave
    }
}

/// How far along the ray it meets a triangle, and how much each corner counts there.
/// Single-sided triangles are only there from their front, as in a picture.
fn meet([a, b, c]: [Vec3; 3], origin: Vec3, direction: Vec3, double_sided: bool) -> Option<(f32, [f32; 3])> {
    let (ab, ac) = (b - a, c - a);
    let across = direction.cross(ac);
    // Positive if the front faces the ray.
    let facing = ab.dot(across);
    if facing == 0.0 || !double_sided && facing < 0.0 {
        return None;
    }
    let way = origin - a;
    let v = way.dot(across) / facing;
    let up = way.cross(ab);
    let w = direction.dot(up) / facing;
    let distance = ac.dot(up) / facing;
    // Slightly too large, so that nothing slips through between two triangles.
    const EDGE: f32 = 1e-5;
    let inside = v >= -EDGE && w >= -EDGE && v + w <= 1.0 + EDGE;
    (inside && distance >= 0.0 && distance.is_finite()).then_some((distance, [1.0 - v - w, v, w]))
}
