//! A prop's meshes, textures and materials on the GPU.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use bytemuck::{Pod, Zeroable, bytes_of, cast_slice};
use glam::{Mat4, Vec3, Vec4};
use oxivrm::{Alpha, Gltf, Material, Prop, PropLightKind, TextureRef, gltf::Primitive};
use wgpu::BufferUsages;

use crate::{
    Error, Light, Renderer,
    avatar::pack_normal,
    memory::{Memory, Owned},
    posing::filled_buffer,
    texture::{ImageJob, Textures, Uploaded, UploadedImage},
};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    position: [f32; 3],
    normal: u32,
    color: [u8; 4],
    uv: [f32; 4],
}

/// The rows of a matrix, and the settings of a holdout.
type Place = [Vec4; 4];

/// Bytes per vertex, and per place that a mesh is drawn at.
pub(crate) const VERTEX_SIZE: u64 = size_of::<Vertex>() as u64;
pub(crate) const PLACE_SIZE: u64 = size_of::<Place>() as u64;

const TOON: u32 = 1;
const UNLIT: u32 = 2;
const MASK: u32 = 4;
const BLEND: u32 = 8;
const NORMAL_MAP: u32 = 16;
const DOUBLE_SIDED: u32 = 32;

pub(crate) const SLOTS: usize = 5;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
struct MaterialUniform {
    color: [f32; 4],
    emission: [f32; 4],
    shade: [f32; 4],
    surface: [f32; 4],
    numbers: [f32; 4],
    flags: [u32; 4],
    uv: [[f32; 4]; SLOTS * 2],
}

pub(crate) struct ModelMaterial {
    pub group: wgpu::BindGroup,
    pub double_sided: bool,
    pub cutout: bool,
    pub blend: bool,
    /// Index in the prop's list of materials.
    source: usize,
    uniform: MaterialUniform,
    buffer: wgpu::Buffer,
    _memory: Memory,
    _images: [Option<UploadedImage>; SLOTS],
}

pub(crate) struct ModelDraw {
    pub indices: std::ops::Range<u32>,
    pub material: usize,
    pub place: u32,
    /// Corners in the world, and in the mesh.
    pub bounds: (Vec3, Vec3),
    local: (Vec3, Vec3),
    round: Vec3,
    /// Where it stands, if it is small enough for a contact shadow.
    pub foot: Option<Foot>,
    node: usize,
    casts_shadow: bool,
    pub holdout: bool,
}

/// The outline of a small thing from above, which darkens what it stands on.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct Foot {
    /// The middle of the lowest side, and how far around it the ground gets darker.
    pub place: Vec4,
    /// The direction of one side in x and z, and half of both sizes.
    pub sides: Vec4,
    /// The radius of the corners.
    pub corner: Vec4,
}

/// Larger things get no contact shadow, in meters. Under a table it would be a dark slab.
const LARGEST_FOOT: f32 = 0.8;

impl Foot {
    fn new((low, high): Bounds, round: Vec3, matrix: Mat4) -> Option<Self> {
        if !low.is_finite() || !high.is_finite() {
            return None;
        }
        let axes = [matrix.x_axis, matrix.y_axis, matrix.z_axis].map(|a| a.truncate().normalize_or_zero());
        let up = (0..3).max_by(|a, b| axes[*a].y.abs().total_cmp(&axes[*b].y.abs()))?;
        let side = (axes[(up + 1) % 3] * Vec3::new(1.0, 0.0, 1.0)).normalize_or(Vec3::X);
        let across = Vec3::new(-side.z, 0.0, side.x);
        let (low, high) = corners((low, high)).into_iter().fold(EMPTY, |sum, corner| {
            let p = matrix.transform_point3(corner);
            let p = Vec3::new(p.dot(side), p.y, p.dot(across));
            union(sum, (p, p))
        });
        let (middle, size) = ((low + high) * 0.5, high - low);
        if !size.is_finite() || size.x.max(size.z) > LARGEST_FOOT {
            return None;
        }
        let reach = (0.5 * size.x.min(size.z).min(3.0 * size.y)).clamp(0.015, 0.12);
        let place = side * middle.x + across * middle.z + Vec3::Y * low.y;
        Some(Self {
            place: place.extend(reach),
            sides: Vec4::new(side.x, side.z, size.x * 0.5, size.z * 0.5),
            corner: Vec4::X * round[up] * size.x.min(size.z) * 0.5,
        })
    }

    /// The space that it darkens.
    pub fn bounds(&self) -> Bounds {
        let (middle, reach) = (self.place.truncate(), self.place.w * 2.5);
        let around = self.sides.z.hypot(self.sides.w) + reach;
        (middle - Vec3::new(around, reach, around), middle + Vec3::new(around, reach, around))
    }
}

/// For each axis, how round a mesh looks along it: 0 for a box, 1 for a cylinder.
fn roundness(points: impl Iterator<Item = Vec3>, (low, high): Bounds) -> Vec3 {
    let (middle, half) = ((low + high) * 0.5, ((high - low) * 0.5).max(Vec3::splat(1e-6)));
    let farthest = points.fold(Vec3::ONE, |most, p| {
        let q = ((p - middle) / half).powf(2.0);
        most.max(Vec3::new(q.y + q.z, q.z + q.x, q.x + q.y))
    });
    (2.0 - farthest).clamp(Vec3::ZERO, Vec3::ONE)
}

/// How an invisible shape darkens the picture behind it. See [`Model::set_holdout`].
/// Both go from 0 to 1. 0 leaves the picture as it is, and 0.5 halves its sRGB values.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Holdout {
    /// Where something keeps the main light away. Painted rooms often look better
    /// without this, because the light in the picture has its own direction.
    pub shadow: f32,
    /// Where an avatar or a small prop touches or nearly touches the shape. Independent of
    /// [`crate::Style::contact_shadows`].
    pub contact: f32,
}

/// A room or a prop that is ready to be drawn.
///
/// Drawing the same file several times needs one `Model` per place.
pub struct Model {
    /// Problems in the file that were worked around.
    pub warnings: Vec<String>,
    pub(crate) draws: Vec<ModelDraw>,
    pub(crate) materials: Vec<ModelMaterial>,
    pub(crate) vertices: wgpu::Buffer,
    pub(crate) indices: wgpu::Buffer,
    pub(crate) places: wgpu::Buffer,
    /// Corners of everything.
    pub(crate) bounds: (Vec3, Vec3),
    /// Which model this is, and how often its shadow has changed.
    pub(crate) version: (u64, u64),
    /// The node of each place. `None` for skinned meshes, which follow the prop as a whole.
    place_nodes: Vec<Option<usize>>,
    place_data: Vec<Place>,
    living: Vec<Living>,
    /// By node.
    holdouts: HashMap<usize, Holdout>,
    hidden: HashSet<usize>,
    bytes: u64,
    _memory: Memory,
}

pub(crate) type Bounds = (Vec3, Vec3);
pub(crate) const EMPTY: Bounds = (Vec3::INFINITY, Vec3::NEG_INFINITY);

pub(crate) fn union(a: Bounds, b: Bounds) -> Bounds {
    (a.0.min(b.0), a.1.max(b.1))
}

pub(crate) fn corners((low, high): Bounds) -> [Vec3; 8] {
    std::array::from_fn(|i| Vec3::select(glam::BVec3::new(i & 1 != 0, i & 2 != 0, i & 4 != 0), high, low))
}

pub(crate) fn transformed(bounds: Bounds, matrix: Mat4) -> Bounds {
    if !bounds.0.is_finite() || !bounds.1.is_finite() {
        return EMPTY;
    }
    corners(bounds).into_iter().fold(EMPTY, |sum, corner| {
        let p = matrix.transform_point3(corner);
        union(sum, (p, p))
    })
}

/// Vertices that skins and morph targets can move.
struct Flesh {
    positions: Vec<Vec3>,
    normals: Option<Vec<Vec3>>,
    /// For each morph target, how far it moves positions and normals.
    targets: Vec<[Vec<Vec3>; 2]>,
    joints: Vec<[u16; 4]>,
    weights: Vec<[f32; 4]>,
}

impl Flesh {
    fn posed(&self, morphs: &[f32], skin: Option<&[Mat4]>) -> (Vec<Vec3>, Option<Vec<Vec3>>) {
        let (mut positions, mut normals) = (self.positions.clone(), self.normals.clone());
        for ([moves, turns], weight) in self.targets.iter().zip(morphs).filter(|(_, w)| **w != 0.0) {
            positions.iter_mut().zip(moves).for_each(|(p, d)| *p += d * *weight);
            normals.iter_mut().flatten().zip(turns).for_each(|(n, d)| *n += d * *weight);
        }
        for (i, (joints, weights)) in self.joints.iter().zip(&self.weights).enumerate() {
            let Some(matrices) = skin else { break };
            let mut sum = Mat4::ZERO;
            for (joint, weight) in joints.iter().zip(weights).filter(|(_, w)| **w != 0.0) {
                sum += matrices.get(*joint as usize).copied().unwrap_or(Mat4::IDENTITY) * *weight;
            }
            positions[i] = sum.transform_point3(positions[i]);
            if let Some(normals) = &mut normals {
                normals[i] = sum.transform_vector3(normals[i]);
            }
        }
        (positions, normals)
    }
}

/// The joints of a skin and their bind matrices.
struct Skin {
    joints: Vec<(usize, Mat4)>,
}

impl Skin {
    fn new(gltf: &Gltf, skin: usize) -> Self {
        let skin = &gltf.json.skins[skin];
        let bind = skin.inverse_bind_matrices.and_then(|a| gltf.read_f32(a).ok());
        let bind = |i: usize| bind.as_ref()?.get(i * 16..i * 16 + 16).map(Mat4::from_cols_slice);
        Self {
            joints: skin.joints.iter().enumerate().map(|(i, j)| (*j, bind(i).unwrap_or_default())).collect(),
        }
    }

    /// Joint matrices relative to the prop, as it is now.
    fn matrices(&self, prop: &Prop) -> Vec<Mat4> {
        let back = prop.nodes.root().inverse();
        let world =
            |joint: usize| if joint < prop.nodes.len() { prop.nodes[joint].world() } else { Mat4::IDENTITY };
        self.joints.iter().map(|(joint, bind)| back * world(*joint) * *bind).collect()
    }
}

/// A part of a mesh that changes its shape while an animation plays.
struct Living {
    flesh: Flesh,
    skin: Option<Arc<Skin>>,
    node: usize,
    /// The part's vertices in the buffer.
    first: usize,
    vertices: Vec<Vertex>,
    /// Which vertex of the mesh each comes from, if every triangle has its own.
    corners: Option<Vec<u32>>,
    mirrored: bool,
    /// Where its indices start, which tells its draw from the others.
    start: u32,
    /// What it shows now.
    morphs: Vec<f32>,
    matrices: Vec<Mat4>,
}

impl Living {
    /// Takes on the prop's current shape. Returns the new corners and roundness, or
    /// `None` if nothing changed.
    fn update(&mut self, queue: &wgpu::Queue, buffer: &wgpu::Buffer, prop: &Prop) -> Option<(Bounds, Vec3)> {
        let morphs = prop.morph_weights(self.node).unwrap_or(&self.morphs);
        let matrices = self.skin.as_ref().map_or(Vec::new(), |skin| skin.matrices(prop));
        // Moving the whole prop leaves rounding errors.
        let same = |(a, b): (&Mat4, &Mat4)| a.abs_diff_eq(*b, 1e-5);
        if morphs == self.morphs && matrices.iter().zip(&self.matrices).all(same) {
            return None;
        }
        self.morphs = morphs.to_vec();
        self.matrices = matrices;
        let skin = self.skin.as_ref().map(|_| &self.matrices[..]);
        let (positions, normals) = self.flesh.posed(&self.morphs, skin);
        let source = |i: usize| self.corners.as_ref().map_or(i, |c| c[i] as usize);
        for (i, vertex) in self.vertices.iter_mut().enumerate() {
            vertex.position = positions[source(i)].to_array();
            if let Some(normals) = &normals {
                vertex.normal = pack_normal(normals[source(i)]);
            }
        }
        if normals.is_none() {
            for triangle in self.vertices.as_chunks_mut::<3>().0 {
                let normal = pack_normal(flat_normal(triangle.map(|v| v.position.into()), self.mirrored));
                triangle.iter_mut().for_each(|v| v.normal = normal);
            }
        }
        queue.write_buffer(buffer, (self.first * size_of::<Vertex>()) as u64, cast_slice(&self.vertices));
        let used = self.vertices.iter().map(|v| Vec3::from(v.position)).filter(|p| p.is_finite());
        let bounds = used.clone().fold(EMPTY, |sum, p| union(sum, (p, p)));
        Some((bounds, roundness(used, bounds)))
    }
}

fn flat_normal([a, b, c]: [Vec3; 3], mirrored: bool) -> Vec3 {
    (b - a).cross(c - a) * if mirrored { -1.0 } else { 1.0 }
}

/// The parts of the meshes, before they are placed.
#[derive(Default)]
struct Builder {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    draws: Vec<ModelDraw>,
    place_nodes: Vec<Option<usize>>,
    living: Vec<Living>,
    /// Bytes of the morph targets in `living`.
    morphs: usize,
    warnings: Vec<String>,
}

/// The triangles of a primitive as a plain list.
fn triangles(mode: Option<u32>, indices: Vec<u32>) -> Result<Vec<u32>, String> {
    let mut list = match mode {
        None | Some(4) => indices,
        // Every other triangle of a strip is the other way around.
        Some(5) => (indices.windows(3).enumerate())
            .flat_map(|(i, t)| if i % 2 == 0 { [t[0], t[1], t[2]] } else { [t[1], t[0], t[2]] })
            .collect(),
        Some(6) => {
            let first = indices.first().copied().unwrap_or(0);
            indices.windows(2).skip(1).flat_map(|t| [first, t[0], t[1]]).collect()
        }
        Some(_) => return Err("points and lines are not supported".into()),
    };
    list.truncate(list.len() / 3 * 3);
    Ok(list)
}

struct Key<'a> {
    primitive: &'a Primitive,
    /// Morph weights that shape the mesh.
    weights: &'a [f32],
    skin: Option<(Arc<Skin>, Vec<Mat4>)>,
    mirrored: bool,
    /// The node, if an animation can change the mesh's shape.
    living: Option<usize>,
}

impl Builder {
    fn new(gltf: &Gltf, prop: &Prop) -> Result<Self, Error> {
        let mut b = Self::default();
        let most = crate::avatar::most_bytes(gltf);
        // Rooms repeat chairs and windows. Keep each mesh once.
        let mut known: HashMap<(usize, bool), Vec<ModelDraw>> = HashMap::new();
        for (index, node) in prop.nodes.iter().enumerate() {
            let Some(mesh_index) = node.mesh.filter(|_| prop.is_shown(index)) else { continue };
            let Some(mesh) = gltf.json.meshes.get(mesh_index) else { continue };
            let skin = node.skin.filter(|s| *s < gltf.json.skins.len());
            let own_weights = gltf.json.nodes[index].weights.as_deref();
            let mirrored = skin.is_none() && node.world().determinant() < 0.0;
            let morphs = prop.morph_weights(index);
            let plain = skin.is_none() && own_weights.is_none() && morphs.is_none();
            let place = b.place_nodes.len() as u32;
            b.place_nodes.push(skin.is_none().then_some(index));
            if let Some(draws) = known.get(&(mesh_index, mirrored)).filter(|_| plain) {
                let again =
                    |d: &ModelDraw| ModelDraw { place, node: index, indices: d.indices.clone(), ..*d };
                b.draws.extend(draws.iter().map(again));
                continue;
            }
            let first = b.draws.len();
            let skin = skin.map(|skin| Arc::new(Skin::new(gltf, skin)));
            let bends = |s: &Arc<Skin>| s.joints.iter().any(|(joint, _)| prop.is_animated(*joint));
            let living = (morphs.is_some() || skin.as_ref().is_some_and(bends)).then_some(index);
            let skin = skin.map(|skin| (skin.clone(), skin.matrices(prop)));
            for (i, primitive) in mesh.primitives.iter().enumerate() {
                let weights = morphs.or(own_weights).or(mesh.weights.as_deref()).unwrap_or_default();
                let key = Key { primitive, weights, skin: skin.clone(), mirrored, living };
                match b.add(gltf, &key) {
                    Ok((indices, local, round)) if !indices.is_empty() => {
                        let material = primitive.material.filter(|m| *m < prop.materials.len());
                        let material = material.unwrap_or(prop.materials.len());
                        let (bounds, casts_shadow, holdout) = (EMPTY, true, false);
                        b.draws.push(ModelDraw {
                            indices,
                            material,
                            place,
                            bounds,
                            local,
                            round,
                            foot: None,
                            node: index,
                            casts_shadow,
                            holdout,
                        });
                    }
                    Ok(_) => {}
                    Err(error) => {
                        let name = mesh.name.as_deref().unwrap_or("unnamed");
                        b.warnings.push(format!("part {i} of mesh {name:?} is left out: {error}"));
                    }
                }
                let needed = b.largest();
                if needed > most {
                    return Err(Error::TooLarge { needed: needed as u64, allowed: most as u64 });
                }
            }
            if plain {
                let copy = |d: &ModelDraw| ModelDraw { indices: d.indices.clone(), ..*d };
                known.insert((mesh_index, mirrored), b.draws[first..].iter().map(copy).collect());
            }
        }
        Ok(b)
    }

    /// Bytes of the largest buffer.
    fn largest(&self) -> usize {
        size_of_val(&self.vertices[..]).max(size_of_val(&self.indices[..])).max(self.morphs)
    }

    fn add(&mut self, gltf: &Gltf, key: &Key) -> Result<(std::ops::Range<u32>, Bounds, Vec3), String> {
        let primitive = key.primitive;
        let text = |e: oxivrm::Error| e.to_string();
        let vectors = |values: Vec<f32>| -> Vec<Vec3> {
            values.as_chunks().0.iter().copied().map(Vec3::from_array).collect()
        };
        let position = *primitive.attributes.get("POSITION").ok_or("it has no positions")?;
        let positions = vectors(gltf.read_f32(position).map_err(text)?);
        let count = positions.len();
        let indices = match primitive.indices {
            Some(indices) => gltf.read_u32(indices).map_err(text)?,
            None => (0..count as u32).collect(),
        };
        if indices.iter().any(|i| *i as usize >= count) {
            return Err("an index points past its vertices".into());
        }
        let mut indices = triangles(primitive.mode, indices)?;
        if key.mirrored {
            indices.as_chunks_mut::<3>().0.iter_mut().for_each(|t| t.swap(1, 2));
        }
        let living = key.living.is_some();
        let shown = |i: usize| living || key.weights.get(i).is_some_and(|w| *w != 0.0);
        let targets = (0..primitive.targets.len()).filter(|i| shown(*i)).count();
        let morphs = targets.saturating_mul(count).saturating_mul(size_of::<[Vec3; 2]>());
        if living || morphs > crate::avatar::most_bytes(gltf) {
            self.morphs = self.morphs.saturating_add(morphs);
            if self.morphs > crate::avatar::most_bytes(gltf) {
                return Err("its shapes are too large".into());
            }
        }
        let warnings = &mut self.warnings;
        let mut read = |from: &BTreeMap<String, usize>, name: &str, width: usize| -> Option<Vec<f32>> {
            let values = gltf.read_f32(*from.get(name)?);
            let values = values.map_err(|e| warnings.push(e.to_string())).ok()?;
            (values.len() == count * width).then_some(values)
        };
        let attributes = &primitive.attributes;
        let normals = read(attributes, "NORMAL", 3).map(vectors);
        let mut target = |(i, target): (usize, &BTreeMap<String, usize>)| {
            ["POSITION", "NORMAL"].map(|name| {
                let moves = if shown(i) { read(target, name, 3) } else { None };
                moves.map(vectors).unwrap_or_default()
            })
        };
        let targets = primitive.targets.iter().enumerate().map(&mut target).collect();
        let (mut joints, mut weights) = (Vec::new(), Vec::new());
        if key.skin.is_some() {
            let all = read(attributes, "JOINTS_0", 4).ok_or("it has a skin but no joints")?;
            joints = all.as_chunks().0.iter().map(|j: &[f32; 4]| j.map(|j| j as u16)).collect();
            weights = read(attributes, "WEIGHTS_0", 4).ok_or("it has a skin but no weights")?;
        }
        let weights = weights.as_chunks().0.to_vec();
        let flesh = Flesh { positions, normals, targets, joints, weights };
        let (positions, normals) = flesh.posed(key.weights, key.skin.as_ref().map(|(_, m)| &m[..]));
        // The color can have three or four parts.
        let four = read(attributes, "COLOR_0", 4);
        let four = four.or_else(|| {
            let three = read(attributes, "COLOR_0", 3)?;
            Some(three.as_chunks::<3>().0.iter().flat_map(|[r, g, b]| [*r, *g, *b, 1.0]).collect())
        });
        let uv = ["TEXCOORD_0", "TEXCOORD_1"].map(|name| read(attributes, name, 2));
        let vertex = |i: usize, normal: Vec3| Vertex {
            position: positions[i].to_array(),
            normal: pack_normal(normal),
            color: four.as_ref().map_or([255; 4], |c| {
                std::array::from_fn(|k| (c[i * 4 + k].clamp(0.0, 1.0) * 255.0).round() as u8)
            }),
            uv: std::array::from_fn(|k| uv[k / 2].as_ref().map_or(0.0, |uv| uv[i * 2 + k % 2])),
        };
        let (base, start) = (self.vertices.len() as u32, self.indices.len() as u32);
        match &normals {
            Some(normals) => {
                self.vertices.extend((0..count).map(|i| vertex(i, normals[i])));
                self.indices.extend(indices.iter().map(|i| i + base));
            }
            // Without normals every triangle is flat, so its corners cannot be shared.
            None => {
                for t in indices.as_chunks::<3>().0 {
                    let [a, b, c] = t.map(|i| positions[i as usize]);
                    let normal = flat_normal([a, b, c], key.mirrored);
                    self.vertices.extend(t.iter().map(|i| vertex(*i as usize, normal)));
                }
                self.indices.extend((0..indices.len() as u32).map(|i| i + base));
            }
        }
        if let Some(node) = key.living {
            self.living.push(Living {
                corners: normals.is_none().then(|| indices.clone()),
                flesh,
                skin: key.skin.as_ref().map(|(skin, _)| skin.clone()),
                node,
                first: base as usize,
                vertices: self.vertices[base as usize..].to_vec(),
                mirrored: key.mirrored,
                start,
                morphs: key.weights.to_vec(),
                matrices: key.skin.as_ref().map_or(Vec::new(), |(_, matrices)| matrices.clone()),
            });
        }
        let used = indices.iter().map(|i| positions[*i as usize]).filter(|p| p.is_finite());
        let bounds = used.clone().fold(EMPTY, |sum, p| union(sum, (p, p)));
        Ok((start..self.indices.len() as u32, bounds, roundness(used, bounds)))
    }
}

/// The textures of a material, in the order of the shader's slots, and whether they hold colors.
fn slots(material: &Material) -> [(Option<TextureRef>, bool); SLOTS] {
    let surface = match &material.mtoon {
        Some(toon) => (toon.shade_texture, true),
        None => (material.metallic_roughness_texture, false),
    };
    [
        (material.color_texture, true),
        (material.normal_texture, false),
        (material.emission_texture, true),
        surface,
        (material.occlusion_texture, false),
    ]
}

/// The textures of some materials, and whether each holds colors.
fn textures_of<'a>(
    prop: &'a Prop,
    materials: impl Iterator<Item = &'a usize>,
) -> impl Iterator<Item = (usize, bool)> {
    let slots = materials.filter_map(|m| prop.materials.get(*m)).flat_map(slots);
    slots.filter_map(|(texture, srgb)| Some((texture?.texture, srgb)))
}

fn uniform(source: &Material) -> MaterialUniform {
    let toon = source.mtoon.clone().unwrap_or_default();
    let mut flags = [0; 4];
    let mut set = |on: bool, flag: u32| flags[0] |= if on { flag } else { 0 };
    set(source.mtoon.is_some(), TOON);
    set(source.unlit && source.mtoon.is_none(), UNLIT);
    set(matches!(source.alpha, Alpha::Mask(_)), MASK);
    set(source.alpha == Alpha::Blend, BLEND);
    set(source.normal_texture.is_some(), NORMAL_MAP);
    set(source.double_sided, DOUBLE_SIDED);
    let slots = slots(source);
    let mut uv = [[0.0; 4]; SLOTS * 2];
    for (slot, (texture, _)) in slots.iter().enumerate() {
        let Some(t) = texture else { continue };
        flags[1] |= ((t.tex_coord == 1) as u32) << slot;
        let (sin, cos) = t.rotation.sin_cos();
        uv[slot * 2] = [cos * t.scale.x, sin * t.scale.y, t.offset.x, 0.0];
        uv[slot * 2 + 1] = [-sin * t.scale.x, cos * t.scale.y, t.offset.y, 0.0];
    }
    let with = |c: [f32; 3], w: f32| [c[0], c[1], c[2], w];
    let cutoff = if let Alpha::Mask(cutoff) = source.alpha { cutoff } else { 0.0 };
    let occlusion = if source.occlusion_texture.is_some() { source.occlusion_strength } else { 0.0 };
    MaterialUniform {
        color: source.color,
        emission: with(source.emission, source.normal_scale),
        shade: with(toon.shade_color, toon.shading_shift),
        surface: [source.metallic, source.roughness, cutoff, occlusion],
        numbers: [toon.shading_toony, 0.0, 0.0, 0.0],
        flags,
        uv,
    }
}

impl ModelMaterial {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        renderer: &Renderer,
        layout: &wgpu::BindGroupLayout,
        textures: &mut Textures,
        index: usize,
        source: &Material,
    ) -> Self {
        let slots = slots(source);
        let uniform = uniform(source);
        let usage = BufferUsages::UNIFORM | BufferUsages::COPY_DST;
        let buffer = filled_buffer(device, queue, "oxivrm prop material", bytes_of(&uniform), usage);
        let images = slots.map(|(texture, srgb)| texture.and_then(|t| textures.view(t.texture, srgb)));
        let samplers = slots.map(|(texture, _)| textures.sampler(texture.map(|t| t.texture)));
        let view = |image: &Option<UploadedImage>| image.as_ref().map(|image| image.view.clone());
        let views = images.each_ref().map(|image| view(image).unwrap_or_else(|| renderer.white.clone()));
        let views = views.iter().map(wgpu::BindingResource::TextureView);
        let samplers = samplers.iter().map(wgpu::BindingResource::Sampler);
        let resources = std::iter::once(buffer.as_entire_binding()).chain(views).chain(samplers);
        let entries =
            resources.enumerate().map(|(i, r)| wgpu::BindGroupEntry { binding: i as u32, resource: r });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oxivrm prop material"),
            layout,
            entries: &entries.collect::<Vec<_>>(),
        });
        Self {
            group,
            double_sided: source.double_sided,
            cutout: matches!(source.alpha, Alpha::Mask(_)),
            blend: source.alpha == Alpha::Blend,
            source: index,
            _memory: renderer.keeper.keep([Owned::from(&buffer)]),
            _images: images,
            uniform,
            buffer,
        }
    }
}

/// A room is at least this wide and deep, in meters.
const ROOM: f32 = 2.5;

impl Model {
    /// Uploads a prop. The [`Gltf`] is not needed afterwards. Meshes with a skin or
    /// morph targets keep the shape that they have now, unless an animation in the
    /// file changes it.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        renderer: &Renderer,
        gltf: &Gltf,
        prop: &Prop,
    ) -> Result<Self, Error> {
        Self::build(device, queue, renderer, gltf, prop, &mut std::iter::empty())
    }

    /// The images that [`Model::new`] is going to read. Where there are no threads, as in
    /// browsers, call [`ImageJob::prepare`] elsewhere, then [`crate::Loader::upload`] for one
    /// image at a time, and in the end [`Model::with_images`].
    pub fn images(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        renderer: &Renderer,
        gltf: &Gltf,
        prop: &Prop,
    ) -> Vec<ImageJob> {
        let shown = prop.nodes.iter().enumerate().filter(|(i, _)| prop.is_shown(*i));
        let meshes = shown.filter_map(|(_, node)| gltf.json.meshes.get(node.mesh?));
        let used: HashSet<usize> =
            meshes.flat_map(|m| m.primitives.iter().filter_map(|p| p.material)).collect();
        Textures::new(device, queue, gltf, renderer.quality()).jobs(textures_of(prop, used.iter()))
    }

    /// Like [`Model::new`], with images that are uploaded already. Reads those that are
    /// missing. An error with an image becomes a warning, and the prop does without that image.
    pub fn with_images(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        renderer: &Renderer,
        gltf: &Gltf,
        prop: &Prop,
        images: impl IntoIterator<Item = (ImageJob, Result<UploadedImage, String>)>,
    ) -> Result<Self, Error> {
        Self::build(device, queue, renderer, gltf, prop, &mut images.into_iter())
    }

    fn build(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        renderer: &Renderer,
        gltf: &Gltf,
        prop: &Prop,
        images: &mut dyn Iterator<Item = Uploaded>,
    ) -> Result<Self, Error> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut built = Builder::new(gltf, prop)?;
        if built.draws.is_empty() {
            return Err(Error::NothingToDraw);
        }
        let needed = built.largest() as u64;
        let allowed = device.limits().max_buffer_size;
        if needed > allowed {
            return Err(Error::TooLarge { needed, allowed });
        }
        let layout = &renderer.props(device).material_layout;
        let mut textures = Textures::new(device, queue, gltf, renderer.quality());
        // Files often carry materials that nothing uses.
        let mut used: Vec<usize> = built.draws.iter().map(|d| d.material).collect();
        used.sort_unstable();
        used.dedup();
        let plain = Material { color: [1.0; 4], normal_scale: 1.0, roughness: 1.0, ..Material::default() };
        textures.load(textures.jobs(textures_of(prop, used.iter())), images);
        let materials: Vec<_> = (used.iter())
            .map(|m| (*m, prop.materials.get(*m).unwrap_or(&plain)))
            .map(|(m, source)| ModelMaterial::new(device, queue, renderer, layout, &mut textures, m, source))
            .collect();
        for draw in &mut built.draws {
            draw.material = used.binary_search(&draw.material).unwrap_or(0);
        }
        built.draws.sort_by_key(|d| (d.material, d.place));

        let bytes = textures.bytes
            + size_of_val(&built.vertices[..]) as u64
            + size_of_val(&built.indices[..]) as u64
            + built.place_nodes.len() as u64 * PLACE_SIZE;
        let buffer = |label, contents: &[u8], usage| filled_buffer(device, queue, label, contents, usage);
        built.warnings.append(&mut textures.warnings);
        let vertex_usage = match built.living.is_empty() {
            true => BufferUsages::VERTEX,
            false => BufferUsages::VERTEX | BufferUsages::COPY_DST,
        };
        let mut model = Self {
            warnings: built.warnings,
            draws: built.draws,
            materials,
            vertices: buffer("oxivrm prop vertices", cast_slice(&built.vertices), vertex_usage),
            indices: buffer("oxivrm prop indices", cast_slice(&built.indices), BufferUsages::INDEX),
            places: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("oxivrm prop places"),
                size: built.place_nodes.len() as u64 * PLACE_SIZE,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            bounds: EMPTY,
            version: (NEXT.fetch_add(1, Ordering::Relaxed), 0),
            place_nodes: built.place_nodes,
            place_data: Vec::new(),
            living: built.living,
            holdouts: HashMap::new(),
            hidden: HashSet::new(),
            bytes,
            _memory: renderer.keeper.keep([]),
        };
        model._memory.add([&model.vertices, &model.indices, &model.places].map(Owned::from));
        model.update(queue, prop);
        model.open_room();
        Ok(model)
    }

    /// Walls and ceilings would leave a closed room without any main light. Let it
    /// through whatever spans a room in two directions.
    fn open_room(&mut self) {
        let size = self.bounds.1 - self.bounds.0;
        if size.x.min(size.z) < ROOM {
            return;
        }
        for draw in &mut self.draws {
            let part = (draw.bounds.1 - draw.bounds.0) / size.max(Vec3::splat(1e-6));
            draw.casts_shadow = part.cmpgt(Vec3::splat(0.6)).bitmask().count_ones() < 2;
        }
    }

    /// Sends the places of the prop's nodes and the numbers and colors of its
    /// materials to the GPU. Call it after [`Prop::update`] or [`Prop::follow`]. If
    /// nothing has changed, it sends nothing. Textures, and whether a material is
    /// see-through, stay as they were.
    pub fn update(&mut self, queue: &wgpu::Queue, prop: &Prop) {
        for material in &mut self.materials {
            let Some(uniform) = prop.materials.get(material.source).map(uniform) else { continue };
            if uniform != material.uniform {
                queue.write_buffer(&material.buffer, 0, bytes_of(&uniform));
                material.uniform = uniform;
            }
        }
        let mut reshaped = Vec::new();
        for living in &mut self.living {
            if let Some((local, round)) = living.update(queue, &self.vertices, prop) {
                for draw in self.draws.iter_mut().filter(|d| d.indices.start == living.start) {
                    (draw.local, draw.round) = (local, round);
                    reshaped.push(draw.place);
                }
            }
        }
        let root = prop.nodes.root();
        let place = |node: &Option<usize>| node.map_or(root, |node| prop.nodes[node].world());
        let first_time = self.place_data.is_empty();
        self.place_data.resize(self.place_nodes.len(), [Vec4::NAN; 4]);
        // The places that changed, from the first to the last.
        let mut changed: Option<std::ops::Range<usize>> = None;
        let mut moved = vec![false; self.place_nodes.len()];
        for (i, (node, data)) in self.place_nodes.iter().zip(&mut self.place_data).enumerate() {
            let rows = place(node).transpose();
            let holdout = node.and_then(|n| self.holdouts.get(&n)).copied().unwrap_or_default();
            let new =
                [rows.x_axis, rows.y_axis, rows.z_axis, Vec4::new(holdout.shadow, holdout.contact, 0.0, 0.0)];
            if *data != new {
                *data = new;
                moved[i] = true;
                changed = Some(changed.map_or(i, |c| c.start)..i + 1);
            }
        }
        if let Some(changed) = changed {
            let offset = changed.start as u64 * PLACE_SIZE;
            queue.write_buffer(&self.places, offset, cast_slice(&self.place_data[changed]));
        } else if reshaped.is_empty() {
            return;
        }
        reshaped.iter().for_each(|place| moved[*place as usize] = true);
        self.bounds = EMPTY;
        let mut shadow_moved = first_time;
        for draw in &mut self.draws {
            if moved[draw.place as usize] {
                let matrix = place(&self.place_nodes[draw.place as usize]);
                draw.bounds = transformed(draw.local, matrix);
                draw.foot = Foot::new(draw.local, draw.round, matrix);
                shadow_moved |= draw.casts_shadow && !draw.holdout && !self.materials[draw.material].blend;
            }
            self.bounds = union(self.bounds, draw.bounds);
        }
        // Without this, the room's shadows would be redrawn for things that have none.
        self.version.1 += shadow_moved as u64;
    }

    /// Shows or hides the mesh at a node.
    pub fn set_visible(&mut self, node: usize, visible: bool) {
        let changed = match visible {
            true => self.hidden.remove(&node),
            false => self.hidden.insert(node),
        };
        self.version.1 += changed as u64;
    }

    /// Turns the mesh at a node into an invisible shape that hides what is behind
    /// it, or back. Let such shapes match the furniture in a picture, and the
    /// furniture hides parts of the avatar. They cast no shadows. Takes effect with the
    /// next [`Model::update`].
    pub fn set_holdout(&mut self, node: usize, holdout: Option<Holdout>) {
        for draw in self.draws.iter_mut().filter(|d| d.node == node) {
            draw.holdout = holdout.is_some();
        }
        match holdout {
            Some(holdout) => self.holdouts.insert(node, holdout),
            None => self.holdouts.remove(&node),
        };
        self.version.1 += 1;
    }

    /// Whether the mesh at a node casts a shadow, contact shadows included. Everything does at first, except
    /// the walls, floor and ceiling of a room, which would keep out the main light.
    pub fn set_casts_shadow(&mut self, node: usize, casts: bool) {
        for draw in self.draws.iter_mut().filter(|d| d.node == node) {
            draw.casts_shadow = casts;
        }
        self.version.1 += 1;
    }

    /// Bytes of GPU memory that this prop uses.
    pub fn gpu_bytes(&self) -> u64 {
        self.bytes
    }

    pub(crate) fn visible(&self) -> impl Iterator<Item = (&ModelDraw, &ModelMaterial)> {
        let draws = self.draws.iter().filter(|d| !self.hidden.contains(&d.node));
        draws.map(|d| (d, &self.materials[d.material]))
    }

    pub(crate) fn casters(&self) -> impl Iterator<Item = (&ModelDraw, &ModelMaterial)> {
        self.visible().filter(|(d, m)| d.casts_shadow && !d.holdout && !m.blend)
    }
}

impl Light {
    /// The lights in a prop's file, brightest first, for [`crate::Lighting::lights`].
    ///
    /// Files measure light in units that many programs export wrongly, so this scales
    /// all of them. The brightest gets `brightness`, where 1 is as bright as the main
    /// light, at one meter for lamps.
    pub fn from_prop(prop: &Prop, brightness: f32) -> Vec<Self> {
        let mut lights: Vec<_> = prop.lights.iter().filter(|l| l.intensity > 0.0).collect();
        lights.sort_by(|a, b| b.intensity.total_cmp(&a.intensity));
        // Lux and candela cannot be compared.
        let is_sun = |l: &oxivrm::PropLight| l.kind == PropLightKind::Directional;
        let brightest = |sun: bool| lights.iter().find(|l| is_sun(l) == sun).map_or(1.0, |l| l.intensity);
        let (sun, lamp) = (brightest(true), brightest(false));
        let light = |l: &&oxivrm::PropLight| {
            let world = prop.nodes[l.node].world();
            let most = if is_sun(l) { sun } else { lamp };
            let color = l.color.map(|c| c * l.intensity / most * brightness);
            let (position, back) = (world.w_axis.truncate(), world.transform_vector3(Vec3::Z));
            let back = back.normalize_or(Vec3::Y);
            match l.kind {
                PropLightKind::Directional => Self::Directional { direction: back, color },
                PropLightKind::Point => Self::Point { position, color },
                PropLightKind::Spot { inner, outer } => {
                    Self::Spot { position, direction: -back, color, inner, outer }
                }
            }
        };
        lights.iter().map(light).collect()
    }
}
