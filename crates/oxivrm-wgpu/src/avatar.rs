//! An avatar's meshes, textures and materials on the GPU.

use std::{
    collections::{HashMap, HashSet},
    hash::{Hash, Hasher},
    ops::Range,
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use bytemuck::{Pod, Zeroable, bytes_of, cast_slice};
use glam::{Mat4, Vec2, Vec3, Vec4};
use oxivrm::{
    Alpha, Bone, FirstPerson, Gltf, Material, MaterialState, OutlineWidth, TextureRef, Vrm, gltf::Primitive,
};
use wgpu::BufferUsages;

use crate::{
    Camera, Error, Quality, Renderer, crowd,
    images::ImagePipelines,
    memory::{Keeper, Memory, Owned},
    posing::{Data, Kind, Mesh, Posing, filled_buffer},
    texture::{ImageJob, ReadyImage, Textures, Uploaded, UploadedImage},
};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    position: [f32; 3],
    normal: u32,
    smooth_normal: u32,
    egg: u32,
    joints: [u16; 4],
    weights: [u16; 4],
}

#[cfg(feature = "webgl")]
impl Vertex {
    /// All that says where it is.
    fn place(&self) -> [u32; 7] {
        let [x, y, z] = self.position.map(f32::to_bits);
        let pairs =
            |[a, b, c, d]: [u16; 4]| [u32::from(a) | u32::from(b) << 16, u32::from(c) | u32::from(d) << 16];
        let ([j, k], [w, v]) = (pairs(self.joints), pairs(self.weights));
        [x, y, z, j, k, w, v]
    }

    fn normals(&self) -> [u32; 3] {
        [self.normal, self.smooth_normal, self.egg]
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Delta {
    target: u16,
    position: [i16; 3],
    normal: u32,
}

const TOON: u32 = 1;
const UNLIT: u32 = 2;
const BLEND: u32 = 8;
const NORMAL_MAP: u32 = 16;
const DOUBLE_SIDED: u32 = 32;
const OUTLINE_SCREEN: u32 = 64;
const SHADE_IS_COLOR: u32 = 128;
const NECK_APART: u32 = 256;

/// How much of a movement of its own may be lost when a vertex is moved onto another. The
/// loss is spread between both, and joints and morphs are rarely at their extremes.
#[cfg(feature = "crowds")]
const MOVES_APART: f32 = 0.3;
/// A painting that slides over the surface is less visible than an edge that moves.
#[cfg(feature = "crowds")]
const SLIDES: f32 = 0.5;

/// A vertex that follows the head by less than this is not a part of it. That is 1%.
const BARELY: u16 = 655;

const SLOTS: usize = 10;
// The slots that the code names, in the order of `slots`.
const COLOR: usize = 0;
const SHADE: usize = 1;
const NORMAL: usize = 2;
const SHADING_SHIFT: usize = 4;
const MATCAP: usize = 5;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct MaterialUniform {
    color: [f32; 4],
    shade: [f32; 4],
    emission: [f32; 4],
    matcap: [f32; 4],
    rim: [f32; 4],
    outline: [f32; 4],
    numbers: [f32; 4],
    surface: [f32; 4],
    uv_motion: [f32; 4],
    flags: [u32; 4],
    uv: [[f32; 4]; SLOTS * 2],
}

/// What decides which pipelines draw a material.
#[derive(Clone, Copy)]
pub(crate) struct Traits {
    pub double_sided: bool,
    pub cutout: bool,
    pub blend: bool,
    pub writes_depth: bool,
    pub outline: bool,
    /// Whether its avatar has a [`Loader::neck_shadow`]. The file doesn't say so.
    pub neck: bool,
}

impl Traits {
    pub fn of(material: &Material) -> Self {
        let blend = material.alpha == Alpha::Blend;
        let with_depth = material.mtoon.as_ref().is_some_and(|t| t.transparent_with_z_write);
        Self {
            double_sided: material.double_sided,
            cutout: matches!(material.alpha, Alpha::Mask(_)),
            blend,
            writes_depth: !blend || with_depth,
            outline: has_outline(material),
            neck: false,
        }
    }
}

impl std::ops::Deref for DrawMaterial {
    type Target = Traits;

    fn deref(&self) -> &Traits {
        &self.traits
    }
}

pub(crate) struct DrawMaterial {
    source: Material,
    uniform: MaterialUniform,
    buffer: wgpu::Buffer,
    pub group: wgpu::BindGroup,
    images: [(Option<UploadedImage>, wgpu::Sampler); SLOTS],
    _memory: Memory,
    traits: Traits,
    /// A shader of the app, and what the material has without it.
    #[cfg(feature = "shaders")]
    pub shader: Option<crate::Shader>,
    #[cfg(feature = "shaders")]
    usual: (wgpu::BindGroup, Traits),
    /// Scroll and rotation so far. Kept in f64, so that it stays smooth for days.
    motion: [f64; 3],
    /// What packing scales texture coordinates by. `None` if the textures are whole.
    packed: Option<Vec2>,
}

/// Tells whether an avatar still casts the same shadow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cast {
    pub id: u64,
    /// Changes with what is visible of it.
    pub look: u64,
    /// How far its fastest part has moved in all, in meters.
    pub way: f64,
}

impl Cast {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self { id: NEXT.fetch_add(1, Ordering::Relaxed), look: 0, way: 0.0 }
    }
}

/// Some triangles in the index buffer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Triangles {
    pub indices: Range<u32>,
    /// What to add to each index.
    pub base_vertex: i32,
}

pub(crate) struct Draw {
    pub indices: Range<u32>,
    /// What to add to each index, also in simpler meshes.
    base_vertex: i32,
    pub material: usize,
    node: usize,
    /// What the avatar itself sees of it.
    own: Range<u32>,
    /// Whether others don't see it.
    own_only: bool,
}

#[derive(Clone)]
struct Joint {
    node: usize,
    inverse_bind: Mat4,
    /// The middle and half the size of a box around everything that follows it, before it
    /// moves. The size is negative if nothing does.
    reach: (Vec3, Vec3),
}

/// What the posed vertices hold.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct Posed {
    /// How many are up to date.
    pub count: u32,
    pub soften: f32,
}

/// The vertices before they move.
enum Vertices {
    /// For the shader that moves them all.
    Stored(Data),
    /// For the passes that move what they draw. Those that need nothing but depth read only the first
    /// buffer.
    #[cfg(feature = "webgl")]
    Drawn { places: wgpu::Buffer, normals: wgpu::Buffer, morphed: Morphed },
}

/// The start of a search for the first and the last place.
#[cfg(feature = "webgl")]
const NOWHERE: Range<u32> = Range { start: u32::MAX, end: 0 };

/// Which vertices have a place for what morphs do.
#[cfg(feature = "webgl")]
struct Morphed {
    /// How many places there are.
    count: u32,
    /// The places that each target needs.
    targets: Vec<Range<u32>>,
    /// The bits of a joint number that say which joint it is.
    joint_mask: u32,
}

/// Bytes of a vertex in the two buffers of [`Vertices::Drawn`].
pub(crate) const PLACE_SIZE: u64 = 28;
pub(crate) const NORMAL_SIZE: u64 = 12;

struct Piece {
    indices: Range<u32>,
    first_vertex: u32,
}

/// Which vertex the vertex buffers of a pass begin with, once they are set.
#[derive(Default)]
pub(crate) struct Bound {
    places: Option<u32>,
    others: Option<u32>,
}

/// What a pipeline reads of each vertex.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Needs {
    Places,
    All,
}

/// What all copies of an avatar share.
struct Shared {
    _memory: Memory,
    /// The avatar is around these.
    nodes: Vec<usize>,
    joints: Vec<Joint>,
    /// Node, morph index and largest movement of each target that does something.
    targets: Vec<(usize, usize, f32)>,
    vertices: Vertices,
    first_delta: Data,
    deltas: Data,
    uvs: wgpu::Buffer,
    second_uvs: Option<wgpu::Buffer>,
    indices: wgpu::Buffer,
    index_format: wgpu::IndexFormat,
    /// Which indices count from which vertex, if indices of 16 bits can't reach all. Only on WebGL,
    /// where draws can't add a number to their indices.
    pieces: Vec<Piece>,
    vertex_count: u32,
    draws: Vec<Draw>,
    /// Simpler meshes for greater distances. Empty if the avatar was not loaded for crowds.
    levels: Vec<Level>,
}

/// A simpler mesh. It uses the first vertices of the avatar.
struct Level {
    /// How far off it is, in meters for an avatar at its normal size.
    error: f32,
    vertices: u32,
    /// By [`Draw`].
    indices: Vec<Range<u32>>,
    /// What the avatar itself sees of them.
    own: Vec<Range<u32>>,
}

/// An avatar that is ready to be drawn.
pub struct Avatar {
    /// Problems in the file that were worked around.
    pub warnings: Vec<String>,
    shared: Arc<Shared>,
    _memory: Memory,
    pub(crate) materials: Vec<DrawMaterial>,
    pub(crate) mesh: Mesh,
    pub(crate) uvs: wgpu::Buffer,
    /// The second set of texture coordinates, which few avatars have.
    pub(crate) second_uvs: Option<wgpu::Buffer>,
    pub(crate) indices: wgpu::Buffer,
    pub(crate) index_format: wgpu::IndexFormat,
    pub(crate) pose_params: wgpu::Buffer,
    /// Around the bones, with some room.
    pub(crate) bounds: (Vec3, Vec3),
    /// Around everything that can be drawn, for finding out what is in the picture.
    pub(crate) reach: (Vec3, Vec3),
    pub(crate) scale: f32,
    pub(crate) posed_state: Mutex<Posed>,
    /// Seconds since the last step that [`Avatar::due`] allowed.
    waited: f32,
    /// About how fast its fastest part moves, in meters per second.
    pub(crate) speed: f32,
    /// What its shadow depends on. No two avatars have the same number in front.
    pub(crate) cast: Cast,
    /// Makes the first step come sooner.
    head_start: f32,
    /// Points of the body. Rooms are darker around them, as far as `w` says.
    pub(crate) body: Vec<Vec4>,
    joints: Data,
    weights: Data,
    joint_data: Vec<Mat4>,
    weight_data: Vec<[f32; 2]>,
    hidden: HashSet<usize>,
    bytes: u64,
}

fn octahedral(n: Vec3) -> Vec2 {
    let n = n / (n.x.abs() + n.y.abs() + n.z.abs());
    if n.z >= 0.0 {
        return n.truncate();
    }
    let sign = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
    Vec2::new((1.0 - n.y.abs()) * sign(n.x), (1.0 - n.x.abs()) * sign(n.y))
}

fn snorm(value: f32, bits: u32) -> u32 {
    let max = ((1 << (bits - 1)) - 1) as f32;
    ((value.clamp(-1.0, 1.0) * max).round() as i32 as u32) & ((1 << bits) - 1)
}

pub(crate) fn pack_normal(n: Vec3) -> u32 {
    let e = octahedral(n.normalize_or(Vec3::Y));
    snorm(e.x, 16) | snorm(e.y, 16) << 16
}

/// A slightly coarser normal, and a share from 0 to 1 in the top 8 bits.
fn pack_normal_and(n: Vec3, share: f32) -> u32 {
    let e = octahedral(n);
    snorm(e.x, 12) | snorm(e.y, 12) << 12 | ((share.clamp(0.0, 1.0) * 255.0).round() as u32) << 24
}

/// Rounds weights that add up to 1, so that they still do. Otherwise vertices
/// move by a part of their distance from the origin.
fn pack_weights(weights: [f32; 4]) -> [u16; 4] {
    let mut packed = weights.map(|w| (w * 65535.0).round() as i32);
    let missing = 65535 - packed.iter().sum::<i32>();
    if let Some(largest) = packed.iter_mut().max() {
        *largest += missing;
    }
    packed.map(|w| w as u16)
}

/// Normals for a mesh that has none: the average of the faces around each vertex.
fn compute_normals(positions: &[Vec3], indices: &[u32]) -> Vec<Vec3> {
    let mut normals = vec![Vec3::ZERO; positions.len()];
    for t in indices.as_chunks::<3>().0 {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| i as usize);
        let face = (positions[b] - positions[a]).cross(positions[c] - positions[a]);
        for i in [a, b, c] {
            normals[i] += face;
        }
    }
    normals
}

/// Whether a node is the head or hangs from it.
fn on_head(vrm: &Vrm, node: usize) -> bool {
    vrm.humanoid.node(Bone::Head).is_some_and(|head| vrm.nodes.is_ancestor(head, node))
}

/// How much a vertex is shaded as a part of the body, by how much it follows the head. The upper
/// half of a neck mostly follows the head too, but should be as dark as the rest under the chin.
/// So only what follows nothing else is all head, and the change is soft. Away from the neck, long
/// hair follows the chest a little, and stays hair.
fn body_share(on_head: f32, near_neck: bool) -> f32 {
    if !near_neck {
        return (1.0 - 3.0 * on_head).max(0.0);
    }
    let share = (on_head * 5.0 - 4.0).clamp(0.0, 1.0);
    1.0 - share * share
}

/// Two shares of 4 bits each: `body`, and the same times how much shadow of the avatar itself falls on the
/// vertex, which is less on the neck. The chin belongs to the head already.
fn with_neck_shadow(body: u8, neck: f32, strength: f32) -> u8 {
    let body = f32::from(body) / 255.0;
    let shadow = body * (1.0 - (1.0 - strength) * neck.clamp(0.0, 1.0));
    let bits = |share: f32| (share * 15.0).round() as u8;
    bits(body) << 4 | bits(shadow)
}

/// The most bytes that a buffer of the meshes may take. Small files that use the same data again
/// and again could fill all memory otherwise.
pub(crate) fn most_bytes(gltf: &Gltf) -> usize {
    gltf.binary_size().saturating_mul(4).max(256 << 20)
}

/// The difference between a list of numbered values and the weighted sum of three others.
#[cfg(feature = "crowds")]
fn difference<T: Copy + std::ops::Mul<f32, Output = T> + std::ops::AddAssign>(
    first: impl Iterator<Item = (u16, T)>,
    others: [impl Iterator<Item = (u16, T)>; 3],
    shares: [f32; 3],
) -> Vec<(u16, T)> {
    let mut sums: Vec<(u16, T)> = first.collect();
    for (list, share) in others.into_iter().zip(shares).filter(|(_, share)| *share != 0.0) {
        // The lists mostly have the same numbers in the same order.
        let mut next = 0;
        for (key, value) in list {
            let (before, after) = sums.split_at(next);
            let place = after.iter().position(|s| s.0 == key).map(|i| next + i);
            match place.or_else(|| before.iter().position(|s| s.0 == key)) {
                Some(place) => {
                    sums[place].1 += value * -share;
                    next = place + 1;
                }
                None => sums.push((key, value * -share)),
            }
        }
    }
    sums
}

/// Hashes the places of vertices. Much faster than the standard one, which counts here.
#[derive(Default)]
struct PlaceHasher(u64);

impl Hasher for PlaceHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.write_u64(u64::from_le_bytes(word));
        }
    }

    fn write_u64(&mut self, word: u64) {
        let product = (self.0 ^ word).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        // The map uses both ends, and the high bits are the better mixed ones.
        self.0 = product ^ (product >> 32);
    }

    fn write_usize(&mut self, word: usize) {
        self.write_u64(word as u64);
    }
}

/// The meshes of the avatar, joined into one.
#[derive(Default)]
struct Builder {
    vertices: Vec<Vertex>,
    normals: Vec<Vec3>,
    /// Mesh node and how much each vertex belongs to a face.
    faces: Vec<(usize, f32)>,
    /// How much each vertex follows the head or something that hangs from it, such as hair.
    on_head: Vec<f32>,
    /// How much each vertex follows the neck. 1 for all if the avatar names no neck.
    on_neck: Vec<f32>,
    uvs: Vec<[f32; 4]>,
    indices: Vec<u32>,
    first_delta: Vec<u32>,
    deltas: Vec<Delta>,
    /// All that the skins name.
    nodes: Vec<usize>,
    joints: Vec<Joint>,
    targets: Vec<(usize, usize, f32)>,
    draws: Vec<Draw>,
    warnings: Vec<String>,
}

/// The smallest side of a cell when textures are packed, in pixels.
#[cfg(feature = "pack")]
const CELL: u32 = 4;
/// The same with mipmaps. The first ones stay as they are if islands move by whole cells.
#[cfg(feature = "pack")]
const MIPMAP_CELL: u32 = 16;
/// Room around the shown parts for texture filters, in pixels.
#[cfg(feature = "pack")]
const MARGIN: f32 = 8.0;
/// The least room in smaller images that share the layout, without mipmaps.
#[cfg(feature = "pack")]
const SMALL_MARGIN: f32 = 2.0;
/// The smallest mipmaps blend across islands, so they change a little when packed.
/// This is how many pixels packing has to save for that.
#[cfg(feature = "pack")]
const WORTH_IT: u32 = 512 * 1024;

type VertexKey =
    (usize, std::collections::BTreeMap<String, usize>, Vec<std::collections::BTreeMap<String, usize>>);

/// The meshes of an avatar, on their way to the GPU.
///
/// [`Loader::load`] needs none of this. It is for programs that must not stop for long, such as
/// web pages: they call [`Meshes::read_next`] until it returns false, with pauses in between.
pub struct Meshes {
    built: Builder,
    /// The first joint of each skin, or of each node that has a mesh but no skin.
    joints: HashMap<(bool, usize), Range<usize>>,
    next_node: usize,
    smoothed: bool,
    done: bool,
    too_large: Option<Error>,
}

impl Default for Meshes {
    fn default() -> Self {
        Self {
            built: Builder { first_delta: vec![0], ..Builder::default() },
            joints: HashMap::new(),
            next_node: 0,
            smoothed: false,
            done: false,
            too_large: None,
        }
    }
}

impl Meshes {
    /// Reads the mesh of one node, or finishes them all in the end. Returns whether there is
    /// more to do. Always pass the same file.
    pub fn read_next(&mut self, gltf: &Gltf, vrm: &Vrm) -> bool {
        let b = &mut self.built;
        let most = most_bytes(gltf);
        if self.next_node == 0 {
            b.reserve(gltf, vrm);
        }
        while self.next_node < vrm.nodes.len() {
            let index = self.next_node;
            let node = &vrm.nodes[index];
            self.next_node += 1;
            let Some(mesh) = node.mesh.and_then(|m| gltf.json.meshes.get(m)) else { continue };
            let skin = node.skin.filter(|s| *s < gltf.json.skins.len());
            let key = skin.map_or((false, index), |skin| (true, skin));
            let joints = self.joints.entry(key).or_insert_with(|| {
                let first = b.joints.len();
                b.add_joints(gltf, vrm, index, skin);
                first..b.joints.len()
            });
            let mut known: HashMap<VertexKey, u32> = HashMap::new();
            for (i, primitive) in mesh.primitives.iter().enumerate() {
                if let Err(error) = b.add(gltf, vrm, index, primitive, joints.clone(), &mut known) {
                    let name = mesh.name.as_deref().unwrap_or("unnamed");
                    b.warnings.push(format!("part {i} of mesh {name:?} is left out: {error}"));
                }
                let needed = b.largest();
                if needed > most {
                    self.too_large = Some(Error::TooLarge { needed: needed as u64, allowed: most as u64 });
                    (self.built, self.done) = (Builder::default(), true);
                    (self.next_node, self.smoothed) = (vrm.nodes.len(), true);
                    return false;
                }
            }
            return true;
        }
        if !self.smoothed {
            b.smooth_normals();
            self.smoothed = true;
            return true;
        }
        if !self.done {
            b.soften_faces(vrm);
            b.normals = Vec::new();
            b.join_joints();
            self.done = true;
        }
        false
    }
}

impl Vertices {
    fn buffers(&self) -> impl Iterator<Item = &wgpu::Buffer> {
        match self {
            Self::Stored(data) => [data.buffer(), None],
            #[cfg(feature = "webgl")]
            Self::Drawn { places, normals, .. } => [Some(places), Some(normals)],
        }
        .into_iter()
        .flatten()
    }

    fn bytes(&self) -> u64 {
        self.buffers().map(wgpu::Buffer::size).sum()
    }
}

/// A vertex buffer with a part of each vertex. It is sent bit by bit, because a browser never gives back
/// the memory for a second copy of everything.
#[cfg(feature = "webgl")]
fn split<const N: usize>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    vertices: &[Vertex],
    part: impl Fn(&Vertex) -> [u32; N],
) -> wgpu::Buffer {
    let size = (vertices.len().max(1) * size_of::<[u32; N]>()) as u64;
    let usage = BufferUsages::VERTEX | BufferUsages::COPY_DST;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: false,
    });
    let mut parts = Vec::new();
    let mut place = 0;
    for some in vertices.chunks(1 << 14) {
        parts.clear();
        parts.extend(some.iter().map(&part));
        queue.write_buffer(&buffer, place, cast_slice(&parts));
        place += size_of_val(&parts[..]) as u64;
    }
    buffer
}

/// The indices in half the memory, and which of them count from which vertex. `None` if a triangle
/// reaches too many vertices, or if there would be so many parts that drawing them takes long.
#[cfg(feature = "webgl")]
fn in_pieces(indices: &[u32], most: u32) -> Option<(Vec<u16>, Vec<Piece>)> {
    const PIECES: usize = 64;
    let mut pieces: Vec<Piece> = Vec::new();
    let mut last = 0;
    for (i, triangle) in indices.as_chunks::<3>().0.iter().enumerate() {
        let (low, high) = (*triangle.iter().min()?, *triangle.iter().max()?);
        let end = i as u32 * 3 + 3;
        let is_too_much = high - low >= most || pieces.len() == PIECES;
        // The largest number means something else in WebGL.
        match pieces.last_mut() {
            Some(piece) if last.max(high) - low.min(piece.first_vertex) < most => {
                piece.indices.end = end;
                piece.first_vertex = piece.first_vertex.min(low);
                last = last.max(high);
            }
            _ if is_too_much => return None,
            _ => {
                pieces.push(Piece { indices: end - 3..end, first_vertex: low });
                last = high;
            }
        }
    }
    if let [piece] = &mut pieces[..]
        && last < most
    {
        piece.first_vertex = 0;
    }
    let mut short = Vec::with_capacity(indices.len());
    for Piece { indices: range, first_vertex } in &pieces {
        let part = &indices[range.start as usize..range.end as usize];
        short.extend(part.iter().map(|i| (i - first_vertex) as u16));
    }
    Some((short, pieces))
}

impl Builder {
    /// Gives each vertex with morphs a number from 1, in place of its last weight, which follows from the
    /// others. If 16 bits are too few, the rest is in the upper bits of its joints. The morph ranges then
    /// go by these numbers. If there are too many joints for that, vertices keep their own numbers, and
    /// 65535 stands for that.
    #[cfg(feature = "webgl")]
    fn number_morphed(&mut self) -> Morphed {
        let has_any = |range: &[u32]| range[0] < range[1];
        let count = self.first_delta.windows(2).filter(|range| has_any(range)).count() as u32;
        let is_small = count < u16::MAX.into();
        let fits = is_small || self.joints.len() <= 1 << 12;
        let mut kept = vec![0];
        for (vertex, range) in self.vertices.iter_mut().zip(self.first_delta.windows(2)) {
            debug_assert_eq!(vertex.weights.iter().map(|w| u32::from(*w)).sum::<u32>(), 65535);
            vertex.weights[3] = match has_any(range) {
                false => 0,
                true if fits => {
                    // Vertices without morphs have no numbers between.
                    kept.push(range[1]);
                    let number = kept.len() - 1;
                    for (i, joint) in vertex.joints.iter_mut().enumerate() {
                        *joint |= ((number >> (16 + 4 * i) & 15) << 12) as u16;
                    }
                    number as u16
                }
                true => u16::MAX,
            };
        }
        if fits {
            self.first_delta = kept;
        }
        let mut targets = vec![NOWHERE; self.targets.len()];
        for (place, range) in (0..).zip(self.first_delta.windows(2)) {
            for delta in &self.deltas[range[0] as usize..range[1] as usize] {
                let target = &mut targets[delta.target as usize];
                *target = target.start.min(place)..place + 1;
            }
        }
        let count = self.first_delta.len() as u32 - 1;
        Morphed { count, targets, joint_mask: if is_small || !fits { 0xffff } else { 0xfff } }
    }

    /// Bytes of the largest buffer.
    fn largest(&self) -> usize {
        let sizes = [
            size_of_val(&self.vertices[..]),
            size_of_val(&self.deltas[..]),
            size_of_val(&self.uvs[..]),
            size_of_val(&self.indices[..]),
        ];
        sizes.into_iter().max().unwrap_or(0)
    }

    /// Makes room for the vertices and indices of all meshes. Lists that grow bit by bit take up to
    /// three times as much memory at times, and a browser never gives that back.
    fn reserve(&mut self, gltf: &Gltf, vrm: &Vrm) {
        let (mut vertices, mut indices) = (0, 0);
        for mesh in vrm.nodes.iter().filter_map(|node| gltf.json.meshes.get(node.mesh?)) {
            let mut known = HashSet::new();
            for primitive in &mesh.primitives {
                let position = primitive.attributes.get("POSITION").map_or(0, |p| gltf.stored(*p));
                if known.insert((&primitive.attributes, &primitive.targets)) {
                    vertices += position;
                }
                indices += primitive.indices.map_or(position, |i| gltf.stored(i));
            }
        }
        let most = most_bytes(gltf);
        let vertices = vertices.min(most / size_of::<Vertex>());
        self.vertices.reserve_exact(vertices);
        self.normals.reserve_exact(vertices);
        self.faces.reserve_exact(vertices);
        self.on_head.reserve_exact(vertices);
        self.on_neck.reserve_exact(vertices);
        self.uvs.reserve_exact(vertices);
        self.first_delta.reserve_exact(vertices);
        self.indices.reserve_exact(indices.min(most / size_of::<u32>()));
    }

    /// Meshes often have the same joints. Keeps each once, and only those that move something.
    fn join_joints(&mut self) {
        self.nodes = self.joints.iter().map(|j| j.node).collect();
        self.nodes.sort_unstable();
        self.nodes.dedup();
        let old = std::mem::take(&mut self.joints);
        let mut places: Vec<Option<u16>> = vec![None; old.len()];
        let mut known = HashMap::new();
        for vertex in &mut self.vertices {
            for (index, weight) in vertex.joints.iter_mut().zip(vertex.weights) {
                if weight == 0 {
                    *index = 0;
                    continue;
                }
                let place = *places[*index as usize].get_or_insert_with(|| {
                    let joint = &old[*index as usize];
                    let key = (joint.node, joint.inverse_bind.to_cols_array().map(f32::to_bits));
                    *known.entry(key).or_insert_with(|| {
                        self.joints.push(joint.clone());
                        self.joints.len() as u16 - 1
                    })
                });
                *index = place;
            }
        }
    }

    fn add_joints(&mut self, gltf: &Gltf, vrm: &Vrm, node: usize, skin: Option<usize>) {
        let Some(skin) = skin.map(|s| &gltf.json.skins[s]) else {
            self.joints.push(Joint {
                node,
                inverse_bind: Mat4::IDENTITY,
                reach: (Vec3::ZERO, Vec3::NEG_ONE),
            });
            return;
        };
        let matrices = skin.inverse_bind_matrices.map(|a| gltf.read_f32(a));
        let matrices = matrices.and_then(|m| m.map_err(|e| self.warnings.push(e.to_string())).ok());
        for (i, &joint) in skin.joints.iter().enumerate() {
            let matrix = matrices.as_ref().and_then(|m| m.get(i * 16..i * 16 + 16));
            let inverse_bind = matrix.map_or(Mat4::IDENTITY, Mat4::from_cols_slice);
            let node = if joint < vrm.nodes.len() { joint } else { node };
            self.joints.push(Joint { node, inverse_bind, reach: (Vec3::ZERO, Vec3::NEG_ONE) });
        }
    }

    fn add(
        &mut self,
        gltf: &Gltf,
        vrm: &Vrm,
        node: usize,
        primitive: &Primitive,
        joints: Range<usize>,
        known: &mut HashMap<VertexKey, u32>,
    ) -> Result<(), String> {
        if !matches!(primitive.mode, None | Some(4)) {
            return Err("only triangle lists are supported".into());
        }
        if joints.is_empty() || joints.end > u16::MAX as usize {
            return Err("its skin has no joints, or the avatar has too many".into());
        }
        let text = |e: oxivrm::Error| e.to_string();
        let position = *primitive.attributes.get("POSITION").ok_or("it has no positions")?;
        let positions = gltf.read_f32(position).map_err(text)?;
        let positions: Vec<Vec3> = positions.as_chunks().0.iter().copied().map(Vec3::from_array).collect();
        let mut indices = match primitive.indices {
            Some(indices) => gltf.read_u32(indices).map_err(text)?,
            None => (0..positions.len() as u32).collect(),
        };
        indices.truncate(indices.len() / 3 * 3);
        if indices.iter().any(|i| *i as usize >= positions.len()) {
            return Err("an index points past its vertices".into());
        }
        // Many exporters give every part of a mesh the same vertices. Keep them once.
        let key = (node, primitive.attributes.clone(), primitive.targets.clone());
        let base = match known.get(&key) {
            Some(&base) => base,
            None => {
                let base = self.vertices.len() as u32;
                self.add_vertices(gltf, vrm, node, primitive, &positions, &indices, joints)?;
                known.insert(key, base);
                base
            }
        };
        let start = self.indices.len() as u32;
        self.indices.extend(indices.iter().map(|i| i + base));
        let indices = start..self.indices.len() as u32;
        let material = primitive.material.filter(|m| *m < vrm.materials.len());
        if !indices.is_empty() {
            self.draws.push(Draw {
                indices,
                base_vertex: 0,
                material: material.unwrap_or(vrm.materials.len()),
                node,
                own: 0..0,
                own_only: false,
            });
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn add_vertices(
        &mut self,
        gltf: &Gltf,
        vrm: &Vrm,
        node: usize,
        primitive: &Primitive,
        positions: &[Vec3],
        indices: &[u32],
        joints: Range<usize>,
    ) -> Result<(), String> {
        let count = positions.len();
        let mut optional = |name: &str, width: usize| -> Option<Vec<f32>> {
            let values = gltf.read_f32(*primitive.attributes.get(name)?);
            let values = values.map_err(|e| self.warnings.push(e.to_string())).ok()?;
            (values.len() == count * width).then_some(values)
        };
        let normals =
            optional("NORMAL", 3).map(|n| n.as_chunks().0.iter().copied().map(Vec3::from_array).collect());
        let normals: Vec<Vec3> = normals.unwrap_or_else(|| compute_normals(positions, indices));
        let uv = [optional("TEXCOORD_0", 2), optional("TEXCOORD_1", 2)];
        let (joint_values, weights) = (optional("JOINTS_0", 4), optional("WEIGHTS_0", 4));
        let head = vrm.humanoid.node(Bone::Head);
        let hanging: Vec<bool> =
            self.joints[joints.clone()].iter().map(|joint| on_head(vrm, joint.node)).collect();
        // Also what hangs from it, such as a second joint for twisting.
        let is_neck: Vec<bool> = match vrm.humanoid.node(Bone::Neck) {
            Some(neck) => (self.joints[joints.clone()].iter().zip(&hanging))
                .map(|(joint, on_head)| !on_head && vrm.nodes.is_ancestor(neck, joint.node))
                .collect(),
            None => vec![true; joints.len()],
        };

        // What each vertex does in each morph, and how many morphs move each vertex.
        let mut moved: Vec<Vec<(u32, Delta)>> = Vec::new();
        let mut moved_count = 0;
        let mut counts = vec![0; count];
        let mut has_morphs = false;
        let most = most_bytes(gltf) / size_of::<Delta>();
        for (index, target) in primitive.targets.iter().enumerate().take(u16::MAX as usize) {
            // Too many. The caller finds out and gives up.
            if self.deltas.len() + moved_count > most {
                break;
            }
            let mut read = |name: &str| -> Vec<f32> {
                let values = target.get(name).map(|a| gltf.read_f32(*a));
                let values = values.and_then(|v| v.map_err(|e| self.warnings.push(e.to_string())).ok());
                values.filter(|v| v.len() == count * 3).unwrap_or_default()
            };
            let (moves, turns) = (read("POSITION"), read("NORMAL"));
            let (moves, turns) = (moves.as_chunks().0, turns.as_chunks().0);
            let size = |d: &[f32; 3]| Vec3::from(*d).abs().max_element();
            let largest = moves.iter().map(size).fold(0.0, f32::max);
            let turned = turns.iter().any(|d| size(d) > 0.004);
            if !largest.is_finite() || largest <= 1e-6 && !turned || self.targets.len() >= u16::MAX as usize {
                continue;
            }
            has_morphs = true;
            let target = self.targets.len() as u16;
            self.targets.push((node, index, largest));
            let largest = largest.max(1e-6);
            let mut moved_by_this = Vec::new();
            for (i, count) in counts.iter_mut().enumerate() {
                let step = moves.get(i).copied().unwrap_or_default();
                let turn = turns.get(i).copied().unwrap_or_default();
                // Most vertices stay where they are.
                if step == [0.0; 3] && turn == [0.0; 3] {
                    continue;
                }
                let step = Vec3::from(step) / largest;
                let position = step.to_array().map(|v| (v.clamp(-1.0, 1.0) * 32767.0).round() as i16);
                let moves = position != [0; 3] && (step * largest).abs().max_element() > 1e-6;
                if moves || size(&turn) > 0.004 {
                    let [x, y, z] = turn.map(|v| snorm(v * 0.5, 10));
                    moved_by_this.push((i as u32, Delta { target, position, normal: x | y << 10 | z << 20 }));
                    *count += 1;
                }
            }
            moved_by_this.shrink_to_fit();
            moved_count += moved_by_this.len();
            moved.push(moved_by_this);
        }
        // Sorts them by vertex.
        let mut next = self.deltas.len();
        let mut places: Vec<usize> = Vec::with_capacity(count);
        for moves in counts {
            places.push(next);
            next += moves;
            self.first_delta.push(next as u32);
        }
        if next > self.deltas.capacity() {
            // The usual doubling would take much more than needed.
            let len = self.deltas.len();
            self.deltas.reserve_exact((next - len).max(len / 8));
        }
        self.deltas.resize(next, Delta::zeroed());
        for (i, delta) in moved.into_iter().flatten() {
            let place = &mut places[i as usize];
            self.deltas[*place] = delta;
            *place += 1;
        }
        for i in 0..count {
            let mut weight = [0.0; 4];
            let mut joint = [joints.start as u16; 4];
            if let (Some(joint_values), Some(weights)) = (&joint_values, &weights) {
                for k in 0..4 {
                    let local = joint_values[i * 4 + k] as usize;
                    if local < joints.len() {
                        joint[k] = (joints.start + local) as u16;
                        weight[k] = weights[i * 4 + k].max(0.0);
                    }
                }
            }
            let sum: f32 = weight.iter().sum();
            weight = if sum > 0.0 { weight.map(|w| w / sum) } else { [1.0, 0.0, 0.0, 0.0] };
            let on_head = |k: &usize| head.is_some() && Some(self.joints[joint[*k] as usize].node) == head;
            let face = match has_morphs {
                true => (0..4).filter(on_head).map(|k| weight[k]).sum(),
                false => 0.0,
            };
            self.faces.push((node, face));
            let hangs = |k: &usize| hanging[joint[*k] as usize - joints.start];
            self.on_head.push((0..4).filter(hangs).map(|k| weight[k]).sum());
            let follows_neck = |k: &usize| is_neck[joint[*k] as usize - joints.start];
            self.on_neck.push((0..4).filter(follows_neck).map(|k| weight[k]).sum());
            self.normals.push(normals[i].normalize_or_zero());
            self.vertices.push(Vertex {
                position: positions[i].to_array(),
                normal: pack_normal(normals[i]),
                smooth_normal: 0,
                egg: 0,
                joints: joint,
                weights: pack_weights(weight),
            });
            let uv_at = |set: usize, k: usize| uv[set].as_ref().map_or(0.0, |uv| uv[i * 2 + k]);
            self.uvs.push([uv_at(0, 0), uv_at(0, 1), uv_at(1, 0), uv_at(1, 1)]);
        }
        Ok(())
    }

    /// Puts the parts in drawing order, and joins solid parts that share a material.
    /// See-through parts keep the order of the file.
    fn merge_draws(&mut self, materials: &[Material]) {
        self.draws.sort_by_key(|d| {
            let m = &materials[d.material];
            let cutout = matches!(m.alpha, Alpha::Mask(_));
            (order(m), cutout, if m.alpha == Alpha::Blend { (0, 0) } else { (d.material, d.node) })
        });
        let old = std::mem::take(&mut self.indices);
        self.indices.reserve_exact(old.len());
        let mut merged: Vec<Draw> = Vec::new();
        for mut draw in std::mem::take(&mut self.draws) {
            let start = self.indices.len() as u32;
            self.indices.extend(&old[draw.indices.start as usize..draw.indices.end as usize]);
            draw.indices = start..self.indices.len() as u32;
            match merged.last_mut() {
                Some(last) if (last.material, last.node) == (draw.material, draw.node) => {
                    last.indices.end = draw.indices.end;
                }
                _ => merged.push(draw),
            }
        }
        self.draws = merged;
    }

    /// Leaves out the parts of textures that the meshes never show. Returns what
    /// to scale the texture coordinates of each material by.
    #[cfg(feature = "pack")]
    fn pack_textures(&mut self, vrm: &Vrm, textures: &mut Textures) -> Vec<Option<Vec2>> {
        let count = vrm.materials.len();
        let mut scales = vec![None; count];
        // Materials that share a vertex or an image have to move together.
        let mut groups = crate::pack::Groups::new(count);
        let mut owner = vec![usize::MAX; self.vertices.len()];
        let draws = || self.draws.iter().filter(|d| d.material < count);
        for draw in draws() {
            for &index in &self.indices[draw.indices.start as usize..draw.indices.end as usize] {
                match &mut owner[index as usize] {
                    first if *first == usize::MAX => *first = draw.material,
                    first => groups.join(*first, draw.material),
                }
            }
        }
        let shown: HashSet<usize> = draws().map(|d| d.material).collect();
        let mut sizes = HashMap::new();
        let mut images = HashMap::new();
        let mut matcaps = HashSet::new();
        for (index, material) in vrm.materials.iter().enumerate().filter(|(i, _)| shown.contains(i)) {
            for (slot, (texture, _)) in slots(material).iter().enumerate() {
                let Some(image) = texture.and_then(|t| textures.image(t.texture)) else { continue };
                // Exporters fill empty slots with one tiny image of a single color.
                if sizes.entry(image).or_insert_with(|| textures.size(image)).is_none() {
                    continue;
                }
                if slot == MATCAP {
                    matcaps.insert(image);
                    continue;
                }
                groups.join(*images.entry(image).or_insert(index), index);
            }
        }

        // Textures that move or turn can show any part of themselves.
        let mut fixed = HashSet::new();
        let binds = vrm.expressions.list().iter().flat_map(|e| &e.textures).map(|bind| bind.material);
        fixed.extend(binds.filter(|m| *m < count).map(|m| groups.of(m)));
        for (index, material) in vrm.materials.iter().enumerate() {
            let moves = |t: &oxivrm::MToon| t.uv_scroll_speed != Vec2::ZERO || t.uv_rotation_speed != 0.0;
            let placed = |(slot, texture): (usize, &(Option<TextureRef>, bool))| {
                let same = |t: TextureRef| {
                    (t.tex_coord, t.offset, t.scale, t.rotation) == (0, Vec2::ZERO, Vec2::ONE, 0.0)
                };
                slot != MATCAP && texture.0.is_some_and(|t| !same(t))
            };
            if material.mtoon.as_ref().is_some_and(moves) || slots(material).iter().enumerate().any(placed) {
                fixed.insert(groups.of(index));
            }
        }
        let mut of_group: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
        for (image, material) in images {
            let group = groups.of(material);
            of_group.entry(group).or_default().push(image);
            // Matcaps are not placed by texture coordinates, so they have to stay whole.
            if matcaps.contains(&image) {
                fixed.insert(group);
            }
        }

        for (group, images) in of_group.into_iter().filter(|(group, _)| !fixed.contains(group)) {
            let sizes: Vec<_> = images.iter().filter_map(|image| sizes[image]).collect();
            let mipmaps = images.iter().any(|image| textures.needs_mipmaps(*image));
            let (cell, small_margin) = match mipmaps {
                true => (MIPMAP_CELL, MARGIN),
                false => (CELL, SMALL_MARGIN),
            };
            let sides = |length: fn(&(u32, u32)) -> u32| {
                let fits = |n: &u32| sizes.iter().map(length).all(|l| l % n == 0 && l / n >= cell);
                [256, 128, 64, 32, 16, 8].into_iter().find(fits)
            };
            let (Some(x), Some(y)) = (sides(|s| s.0), sides(|s| s.1)) else { continue };
            let triangles: Vec<[u32; 3]> = (draws().filter(|d| groups.of(d.material) == group))
                .flat_map(|d| {
                    self.indices[d.indices.start as usize..d.indices.end as usize].as_chunks::<3>().0
                })
                .copied()
                .collect();
            let mut uvs: Vec<Vec2> = self.uvs.iter().map(|uv| Vec2::new(uv[0], uv[1])).collect();
            let cells = || sizes.iter().map(|s| (s.0 / x).min(s.1 / y) as f32);
            let (smallest, largest) = (cells().fold(f32::MAX, f32::min), cells().fold(1.0, f32::max));
            let margin = (MARGIN / largest).max(small_margin / smallest);
            let sides = glam::IVec2::new(x as i32, y as i32);
            let Some(layout) = crate::pack::pack(&triangles, &mut uvs, sides, margin) else { continue };
            let saved = |&(width, height): &(u32, u32)| {
                let (new_width, new_height) = layout.size(width, height);
                (width * height).saturating_sub(new_width * new_height)
            };
            if mipmaps && sizes.iter().map(saved).sum::<u32>() < WORTH_IT {
                continue;
            }
            for (old, new) in self.uvs.iter_mut().zip(uvs) {
                (old[0], old[1]) = (new.x, new.y);
            }
            for (_, scale) in scales.iter_mut().enumerate().filter(|(i, _)| groups.of(*i) == group) {
                *scale = Some(layout.scale());
            }
            textures.pack(images, layout);
        }
        scales
    }

    /// Finds how far from each joint its vertices are, with the two strongest morphs in effect.
    fn measure_joints(&mut self) {
        let mut boxes = vec![(Vec3::INFINITY, Vec3::NEG_INFINITY); self.joints.len()];
        for (i, vertex) in self.vertices.iter().enumerate() {
            let deltas = &self.deltas[self.first_delta[i] as usize..self.first_delta[i + 1] as usize];
            let (mut most, mut second) = (Vec3::ZERO, Vec3::ZERO);
            for d in deltas {
                let step = Vec3::from(d.position.map(|v| (v as f32 / 32767.0).abs()));
                let step = step * self.targets[d.target as usize].2;
                second = second.max(step.min(most));
                most = most.max(step);
            }
            let (p, moved) = (Vec3::from(vertex.position), most + second);
            if !p.is_finite() {
                continue;
            }
            for (joint, _) in vertex.joints.iter().zip(vertex.weights).filter(|(_, w)| *w > 0) {
                let (low, high) = &mut boxes[*joint as usize];
                (*low, *high) = (low.min(p - moved), high.max(p + moved));
            }
        }
        for (joint, (low, high)) in self.joints.iter_mut().zip(boxes) {
            if low.is_finite() && high.is_finite() {
                joint.reach = ((low + high) * 0.5, (high - low) * 0.5);
            }
        }
    }

    /// Makes simpler meshes, and puts the vertices that they need first.
    #[cfg(feature = "crowds")]
    fn simplify(&mut self, vrm: &Vrm) -> Vec<Level> {
        let to_origin = vrm.nodes.root().inverse();
        let joints: Vec<Mat4> =
            (self.joints.iter()).map(|j| to_origin * vrm.nodes[j.node].world() * j.inverse_bind).collect();
        let (mut positions, mut sizes) = (Vec::new(), Vec::new());
        for vertex in &self.vertices {
            let matrix = (vertex.joints.iter().zip(vertex.weights))
                .map(|(j, w)| joints[*j as usize] * (w as f32 / 65535.0))
                .fold(Mat4::ZERO, |a, b| a + b);
            positions.push(matrix.transform_point3(Vec3::from(vertex.position)));
            sizes.push(matrix.x_axis.truncate().length());
        }
        let deltas = |v: u32| {
            let range = self.first_delta[v as usize] as usize..self.first_delta[v as usize + 1] as usize;
            self.deltas[range].iter().map(|d| {
                let step = Vec3::from(d.position.map(|v| v as f32 / 32767.0));
                (d.target, step * self.targets[d.target as usize].2)
            })
        };
        let weights = |v: u32| {
            let vertex = &self.vertices[v as usize];
            vertex.joints.iter().copied().zip(vertex.weights.map(|w| w as f32 / 65535.0))
        };
        // How far the surface moves at a vertex that goes away, once joints and morphs move,
        // and how far its painting does.
        let apart = |r: crate::simplify::Removal| {
            let bends = difference(weights(r.from), r.corners.map(weights), r.shares);
            let bend = bends.iter().map(|(_, w)| w.abs()).sum::<f32>() * 0.5;
            let place = |v: u32| positions[v as usize];
            let far = r.corners.map(|v| place(v).distance(place(r.from)));
            let bend = bend * far.into_iter().fold(0.0, f32::max);
            let morphs = difference(deltas(r.from), r.corners.map(deltas), r.shares);
            let morph = morphs.iter().map(|(_, step)| step.length()).fold(0.0, f32::max);

            let uv = |v: u32| Vec2::new(self.uvs[v as usize][0], self.uvs[v as usize][1]);
            let covers: Vec2 = r.corners.iter().zip(r.shares).map(|(v, share)| uv(*v) * share).sum();
            let across: f32 = r.corners.iter().map(|v| uv(*v).distance(uv(r.from))).sum();
            let slide = uv(r.from).distance(covers) / across.max(1e-9) * far.iter().sum::<f32>();
            SLIDES * slide + MOVES_APART * bend.max(morph * sizes[r.from as usize])
        };
        let parts: Vec<&[u32]> = (self.draws.iter())
            .map(|d| &self.indices[d.indices.start as usize..d.indices.end as usize])
            .collect();
        let made = crate::simplify::simplify(&positions, |v| self.faces[v].0, &parts, apart);

        // How many of the simpler meshes use each vertex. Each uses only vertices of the one before.
        let mut uses = vec![0usize; self.vertices.len()];
        for (k, level) in made.iter().enumerate() {
            level.parts.iter().flatten().for_each(|v| uses[*v as usize] = k + 1);
        }
        let mut levels: Vec<Level> = Vec::new();
        for (k, level) in made.into_iter().enumerate() {
            let mut indices = Vec::new();
            for part in level.parts {
                let start = self.indices.len() as u32;
                self.indices.extend(part);
                indices.push(start..self.indices.len() as u32);
            }
            let vertices = uses.iter().filter(|u| **u > k).count() as u32;
            levels.push(Level { error: level.error, vertices, indices, own: Vec::new() });
        }
        let mut order: Vec<usize> = (0..self.vertices.len()).collect();
        order.sort_by_key(|v| std::cmp::Reverse(uses[*v]));
        self.reorder(&order);
        levels
    }

    /// Puts the vertices in a new order, given as their old places.
    #[cfg(feature = "crowds")]
    fn reorder(&mut self, order: &[usize]) {
        let mut new = vec![0; order.len()];
        for (place, old) in order.iter().enumerate() {
            new[*old] = place as u32;
        }
        self.indices.iter_mut().for_each(|i| *i = new[*i as usize]);
        self.vertices = order.iter().map(|v| self.vertices[*v]).collect();
        self.uvs = order.iter().map(|v| self.uvs[*v]).collect();
        let (old, first) = (std::mem::take(&mut self.deltas), std::mem::take(&mut self.first_delta));
        self.first_delta.push(0);
        for v in order {
            self.deltas.extend(&old[first[*v] as usize..first[*v + 1] as usize]);
            self.first_delta.push(self.deltas.len() as u32);
        }
    }

    /// Finds out what the avatar sees of itself: not its own head, nor what hangs from it.
    fn split_heads(&mut self, levels: &mut [Level], vrm: &Vrm, materials: &[Material]) {
        let hangs: Vec<bool> = self.joints.iter().map(|j| on_head(vrm, j.node)).collect();
        let head: Vec<bool> = (self.vertices.iter())
            .map(|v| (v.joints.iter().zip(v.weights)).any(|(j, w)| w > BARELY && hangs[*j as usize]))
            .collect();
        for (i, draw) in self.draws.iter_mut().enumerate() {
            let kind = vrm.first_person.iter().find(|(node, _)| *node == draw.node);
            let kind = kind.map_or(FirstPerson::Auto, |(_, kind)| *kind);
            // Which see-through triangle covers another depends on their order.
            let keeps_order = materials[draw.material].alpha == Alpha::Blend;
            draw.own_only = kind == FirstPerson::FirstPersonOnly;
            let mut own = |all: &Range<u32>| match kind {
                FirstPerson::Both | FirstPerson::FirstPersonOnly => all.clone(),
                FirstPerson::ThirdPersonOnly => all.start..all.start,
                FirstPerson::Auto => {
                    let place = all.start as usize..all.end as usize;
                    let (body, rest): (Vec<[u32; 3]>, Vec<[u32; 3]>) =
                        (self.indices[place.clone()].as_chunks::<3>().0)
                            .iter()
                            .copied()
                            .partition(|triangle| !triangle.iter().any(|v| head[*v as usize]));
                    if body.is_empty() || rest.is_empty() {
                        return if rest.is_empty() { all.clone() } else { all.start..all.start };
                    }
                    if !keeps_order {
                        let end = all.start + body.len() as u32 * 3;
                        let sorted = body.into_iter().chain(rest).flatten();
                        self.indices[place].iter_mut().zip(sorted).for_each(|(old, new)| *old = new);
                        return all.start..end;
                    }
                    let start = self.indices.len() as u32;
                    self.indices.extend(body.into_iter().flatten());
                    start..self.indices.len() as u32
                }
            };
            draw.own = own(&draw.indices);
            for level in &mut *levels {
                level.own.push(own(&level.indices[i]));
            }
        }
    }

    /// The indices in half the memory, counted from the base vertex that this gives each
    /// draw. `None`, with nothing changed, if a single draw reaches too many vertices.
    fn short_indices(&mut self, levels: &[Level]) -> Option<Vec<u16>> {
        // Draws in a row share a base if they can, so that they can still be joined.
        let mut runs: Vec<(u32, u32, usize)> = Vec::new();
        let ranges = |i: usize, draw: &Draw| {
            let simpler = levels.iter().flat_map(|level| [level.indices[i].clone(), level.own[i].clone()]);
            let mut all = vec![draw.indices.clone(), draw.own.clone()];
            all.extend(simpler);
            all.into_iter().map(|range| range.start as usize..range.end as usize)
        };
        for (i, draw) in self.draws.iter().enumerate() {
            let used = || ranges(i, draw).flat_map(|range| &self.indices[range]);
            let (low, high) = (*used().min()?, *used().max()?);
            if high - low > u16::MAX.into() {
                return None;
            }
            match runs.last_mut() {
                Some(run) if run.1.max(high) - run.0.min(low) <= u16::MAX.into() => {
                    *run = (run.0.min(low), run.1.max(high), run.2 + 1);
                }
                _ => runs.push((low, high, 1)),
            }
        }
        // A base of 0 is the simplest, and most avatars fit into it.
        if let [(low, high, _)] = &mut runs[..]
            && *high <= u16::MAX.into()
        {
            *low = 0;
        }
        let bases = runs.iter().flat_map(|(low, _, count)| std::iter::repeat_n(*low, *count));
        let mut short = vec![0; self.indices.len()];
        for (i, (draw, base)) in self.draws.iter_mut().zip(bases).enumerate() {
            draw.base_vertex = base as i32;
            for range in ranges(i, draw) {
                for (short, index) in short[range.clone()].iter_mut().zip(&self.indices[range]) {
                    *short = (index - base) as u16;
                }
            }
        }
        Some(short)
    }

    /// Averages the normals of vertices that share a place, so that outlines
    /// do not tear open along hard edges.
    fn smooth_normals(&mut self) {
        // Vertices in the same place share a sum. The table has the first vertex of each place, and
        // `place_of` the number of the place of each vertex. A `HashMap` would take five times as much.
        const FREE: u32 = u32::MAX;
        let key =
            |i: usize| (self.faces[i].0, self.vertices[i].position.map(|v| (v * 20000.0).round() as i32));
        let mut table = vec![FREE; (self.vertices.len() * 3 / 2 + 1).next_power_of_two()];
        let mut sums: Vec<Vec3> = Vec::with_capacity(self.vertices.len());
        let mut place_of: Vec<u32> = Vec::with_capacity(self.vertices.len());
        for (i, normal) in self.normals.iter().enumerate() {
            let own = key(i);
            let mut hasher = PlaceHasher::default();
            own.hash(&mut hasher);
            let mut slot = hasher.finish() as usize & (table.len() - 1);
            while table[slot] != FREE && key(table[slot] as usize) != own {
                slot = (slot + 1) & (table.len() - 1);
            }
            if table[slot] == FREE {
                table[slot] = i as u32;
                place_of.push(sums.len() as u32);
                sums.push(*normal);
            } else {
                let place = place_of[table[slot] as usize];
                place_of.push(place);
                sums[place as usize] += *normal;
            }
        }
        drop(table);
        // Single vertices of a neck may follow only the head and the chest. Their neighbors tell.
        let mut neck = vec![false; sums.len()];
        for (place, on_neck) in place_of.iter().zip(&self.on_neck) {
            neck[*place as usize] |= *on_neck > 0.0;
        }
        let mut near_neck = neck.clone();
        for triangle in self.indices.as_chunks::<3>().0 {
            let places = triangle.map(|i| place_of[i as usize] as usize);
            if places.iter().any(|place| neck[*place]) {
                places.iter().for_each(|place| near_neck[*place] = true);
            }
        }
        for (i, vertex) in self.vertices.iter_mut().enumerate() {
            let average = sums[place_of[i] as usize].normalize_or_zero();
            // The two sides of a thin sheet cancel out. Keep them apart.
            let normal = if average.dot(self.normals[i]) > 0.25 { average } else { self.normals[i] };
            vertex.smooth_normal = pack_normal_and(
                normal.normalize_or(Vec3::Y),
                body_share(self.on_head[i], near_neck[place_of[i] as usize]),
            );
        }
    }

    /// Changes how much shadow of the avatar itself falls on the neck. See [`Loader::neck_shadow`].
    ///
    /// The shadow of the chin often reaches the chest, and what is left of it there would look like
    /// a stain. So the change ends softly around the lower end of the neck, and not where the
    /// weights do. Arms are left alone, however close the shoulders are.
    fn set_neck_shadow(&mut self, vrm: &Vrm, strength: f32) {
        /// How far from its lower end the change begins to fade, and where it ends, in lengths of
        /// the neck.
        const FADE: (f32, f32) = (1.2, 2.2);
        // Avatars can also be loaded in the middle of a movement, with a hand at the chin.
        let mut vrm = vrm.clone();
        vrm.humanoid.reset_pose();
        vrm.update(0.0);
        let place = |bone| Some(vrm.humanoid.world(&vrm.nodes, bone)?.0);
        let ends = place(Bone::Neck).zip(place(Bone::Head));
        let joints: Vec<Mat4> =
            self.joints.iter().map(|j| vrm.nodes[j.node].world() * j.inverse_bind).collect();
        let arms = [Bone::LeftUpperArm, Bone::RightUpperArm].map(|bone| vrm.humanoid.node(bone));
        let on_arm = |j: &Joint| arms.iter().flatten().any(|arm| vrm.nodes.is_ancestor(*arm, j.node));
        let on_arm: Vec<bool> = self.joints.iter().map(on_arm).collect();
        for (i, vertex) in self.vertices.iter_mut().enumerate() {
            let mut neck = self.on_head[i];
            if let Some((low, high)) = ends {
                let weights = || vertex.joints.iter().zip(vertex.weights.map(|w| w as f32 / 65535.0));
                let matrix = weights().map(|(j, w)| joints[*j as usize] * w).fold(Mat4::ZERO, |a, b| a + b);
                let position = matrix.transform_point3(Vec3::from(vertex.position));
                let away = position.distance(low) / low.distance(high).max(1e-6);
                let near = ((FADE.1 - away) / (FADE.1 - FADE.0)).clamp(0.0, 1.0);
                let arm: f32 = weights().filter(|(j, _)| on_arm[**j as usize]).map(|(_, w)| w).sum();
                neck = (neck + self.on_neck[i] * 3.0).max(near * near * (3.0 - 2.0 * near) * (1.0 - arm));
            }
            let body = (vertex.smooth_normal >> 24) as u8;
            let shares = with_neck_shadow(body, neck, strength);
            vertex.smooth_normal = vertex.smooth_normal & 0xff_ffff | u32::from(shares) << 24;
        }
    }

    /// Gives each face an egg-shaped set of normals to lean on, which removes
    /// the blotches of noses and cheeks from its shading.
    fn soften_faces(&mut self, vrm: &Vrm) {
        let mut bounds: HashMap<usize, (Vec3, Vec3)> = HashMap::new();
        for (vertex, &(node, face)) in self.vertices.iter().zip(&self.faces) {
            if face > 0.9 {
                let p = Vec3::from(vertex.position);
                let (low, high) = bounds.entry(node).or_insert((p, p));
                (*low, *high) = (low.min(p), high.max(p));
            }
        }
        // Mesh data of VRM 0.x faces -Z.
        let front = if vrm.version == oxivrm::SpecVersion::V0 { -1.0 } else { 1.0 };
        for (vertex, &(node, face)) in self.vertices.iter_mut().zip(&self.faces) {
            let Some((low, high)) = bounds.get(&node).filter(|_| face > 0.0) else { continue };
            let center = (*low + *high) * 0.5 - Vec3::Z * front * (high.z - low.z) * 0.25;
            let egg = (Vec3::from(vertex.position) - center) * Vec3::new(1.0, 0.35, 1.0);
            vertex.egg = pack_normal_and(egg.normalize_or(Vec3::Z), face);
        }
    }
}

/// The parts of the body that can touch something: two bones, how far from the first
/// to the second, and how far around it a room gets darker, in meters for an avatar
/// whose head is 1.4 m up.
const BODY: [(Bone, Bone, f32, f32); 15] = [
    (Bone::LeftFoot, Bone::LeftToes, 0.0, 0.2),
    (Bone::RightFoot, Bone::RightToes, 0.0, 0.2),
    (Bone::LeftFoot, Bone::LeftToes, 1.0, 0.11),
    (Bone::RightFoot, Bone::RightToes, 1.0, 0.11),
    (Bone::LeftLowerLeg, Bone::LeftFoot, 0.0, 0.16),
    (Bone::RightLowerLeg, Bone::RightFoot, 0.0, 0.16),
    (Bone::LeftUpperLeg, Bone::LeftLowerLeg, 0.5, 0.16),
    (Bone::RightUpperLeg, Bone::RightLowerLeg, 0.5, 0.16),
    (Bone::Hips, Bone::Spine, 0.0, 0.28),
    (Bone::Chest, Bone::Spine, 0.0, 0.28),
    (Bone::Head, Bone::Neck, -0.8, 0.18),
    (Bone::LeftLowerArm, Bone::LeftHand, 0.0, 0.15),
    (Bone::RightLowerArm, Bone::RightHand, 0.0, 0.15),
    (Bone::LeftHand, Bone::LeftLowerArm, 0.0, 0.12),
    (Bone::RightHand, Bone::RightLowerArm, 0.0, 0.12),
];
pub(crate) const BODY_BALLS: usize = BODY.len();

fn body(vrm: &Vrm) -> Vec<Vec4> {
    let Some(head) = vrm.humanoid.rest_position(Bone::Head) else { return Vec::new() };
    let size = vrm.nodes.placement.scale * head.y / 1.4;
    let at = |bone| Some(vrm.nodes[vrm.humanoid.node(bone)?].world().w_axis.truncate());
    let ball = |&(from, to, share, radius): &(Bone, Bone, f32, f32)| {
        let from = at(from)?;
        // Toes and the neck are optional.
        Some((from + (at(to).unwrap_or(from) - from) * share).extend(radius * size))
    };
    BODY.iter().filter_map(ball).collect()
}

/// The textures of a material, in the order of the shader's slots, and whether they hold colors.
fn slots(material: &Material) -> [(Option<TextureRef>, bool); SLOTS] {
    let toon = material.mtoon.as_ref();
    let of_toon = |pick: fn(&oxivrm::MToon) -> Option<TextureRef>| toon.and_then(pick);
    [
        (material.color_texture, true),
        (of_toon(|m| m.shade_texture), true),
        (material.normal_texture, false),
        (material.emission_texture, true),
        (of_toon(|m| m.shading_shift_texture), false),
        (of_toon(|m| m.matcap_texture), true),
        (of_toon(|m| m.rim_texture), true),
        (of_toon(|m| m.outline_width_texture), false),
        (of_toon(|m| m.uv_animation_mask), false),
        (material.metallic_roughness_texture.filter(|_| toon.is_none() && !material.unlit), false),
    ]
}

/// When a material is drawn. Lower numbers come first.
fn order(material: &Material) -> i32 {
    let toon = material.mtoon.as_ref();
    let queue = toon.map_or(0, |t| t.render_queue_offset);
    match (material.alpha == Alpha::Blend, toon.is_some_and(|t| t.transparent_with_z_write)) {
        (false, _) => 0,
        (true, true) => 100 + queue,
        (true, false) => 200 + queue,
    }
}

/// Whether a material draws an outline.
fn has_outline(material: &Material) -> bool {
    let toon = material.mtoon.as_ref();
    toon.is_some_and(|t| t.outline_width_mode != OutlineWidth::None && t.outline_width > 0.0)
}

/// `loaded` is the material as it was in the file. It decides everything that
/// the bindings and the draw order depend on: which textures there are, the
/// alpha mode and the kind of shading. `state` holds the values that
/// expressions change. Without it the material is at rest. Packed textures
/// cannot move, because other parts lie next to the ones that are shown.
fn uniform(
    material: &Material,
    loaded: &Material,
    state: Option<&MaterialState>,
    motion: [f64; 3],
    scale: f32,
    packed: Option<Vec2>,
) -> MaterialUniform {
    let with = |c: [f32; 3], w: f32| [c[0], c[1], c[2], w];
    let toon = material.mtoon.clone().unwrap_or_default();
    let mut textures = slots(loaded);
    for ((texture, _), (now, _)) in textures.iter_mut().zip(slots(material)) {
        if now.map(|t| t.texture) == texture.map(|t| t.texture) {
            *texture = now;
        }
    }
    let exists = textures.map(|(texture, _)| texture.is_some());
    let mut flags = [0; 4];
    let mut set = |on: bool, flag: u32| flags[0] |= if on { flag } else { 0 };
    set(material.mtoon.is_some(), TOON);
    // MToon wins if a material has both.
    set(material.unlit && material.mtoon.is_none(), UNLIT);
    set(loaded.alpha == Alpha::Blend, BLEND);
    set(exists[NORMAL], NORMAL_MAP);
    set(material.double_sided, DOUBLE_SIDED);
    set(toon.outline_width_mode == OutlineWidth::Screen, OUTLINE_SCREEN);
    set(exists[SHADE] && textures[SHADE].0 == textures[COLOR].0, SHADE_IS_COLOR);
    let motion = if packed.is_some() { [0.0; 3] } else { motion };
    let mut uv = [[0.0; 4]; SLOTS * 2];
    for (slot, (texture, _)) in textures.iter().enumerate() {
        let (mut offset, mut scale, mut rotation) = (Vec2::ZERO, Vec2::ONE, 0.0f32);
        if let Some(t) = texture {
            (offset, scale, rotation) = (t.offset, t.scale, t.rotation);
            flags[1] |= ((t.tex_coord == 1) as u32) << slot;
            flags[2] |= 1 << slot;
        }
        if slot != MATCAP {
            (offset, scale) = state.map_or((offset, scale), |s| s.uv_transform(offset, scale));
        }
        let packed = packed.filter(|_| slot != MATCAP);
        if packed.is_some() {
            (offset, scale, rotation) = (Vec2::ZERO, Vec2::ONE, 0.0);
            flags[1] &= !(1 << slot);
        }
        let (sin, cos) = rotation.sin_cos();
        // The last number undoes the scale of packing.
        let Vec2 { x, y } = packed.unwrap_or(Vec2::ONE);
        uv[slot * 2] = [cos * scale.x * x, sin * scale.y * x, offset.x * x, 1.0 / x];
        uv[slot * 2 + 1] = [-sin * scale.x * y, cos * scale.y * y, offset.y * y, 1.0 / y];
    }
    let has = |slot: usize| if exists[slot] { 1.0 } else { 0.0 };
    let cutoff = match (loaded.alpha, material.alpha) {
        (Alpha::Mask(_), Alpha::Mask(cutoff)) | (Alpha::Mask(cutoff), _) => cutoff,
        _ => 0.0,
    };
    let color = |now: fn(&MaterialState) -> [f32; 3], rest: [f32; 3]| state.map_or(rest, now);
    let matcap = color(|s| s.matcap, toon.matcap_color).map(|c| c * has(MATCAP));
    MaterialUniform {
        color: state.map_or(material.color, |s| s.color),
        shade: with(color(|s| s.shade, toon.shade_color), toon.shading_shift),
        emission: with(color(|s| s.emission, material.emission), toon.shading_toony),
        // Without its texture the matcap is black, not white.
        matcap: with(matcap, toon.gi_equalization),
        rim: with(color(|s| s.rim, toon.rim_color), toon.rim_lighting_mix),
        outline: with(color(|s| s.outline, toon.outline_color), toon.outline_lighting_mix),
        numbers: [
            toon.rim_fresnel_power,
            toon.rim_lift,
            toon.shading_shift_texture_scale * has(SHADING_SHIFT),
            material.normal_scale,
        ],
        surface: [material.metallic, material.roughness, cutoff, toon.outline_width],
        uv_motion: [motion[0] as f32, motion[1] as f32, motion[2] as f32, scale],
        flags,
        uv,
    }
}

impl DrawMaterial {
    fn new(
        device: &wgpu::Device,
        loader: &Loader,
        textures: &mut Textures,
        source: Material,
        state: Option<&MaterialState>,
        packed: Option<Vec2>,
    ) -> Self {
        let slots = slots(&source);
        let images = slots.map(|(texture, srgb)| {
            let view = texture.and_then(|t| textures.view(t.texture, srgb));
            let sampler = textures.sampler(texture.map(|t| t.texture));
            (view, sampler)
        });
        let mut uniform = uniform(&source, &source, state, [0.0; 3], 1.0, packed);
        if loader.neck_shadow < 1.0 {
            uniform.flags[0] |= NECK_APART;
        }
        Self::with_images(device, loader, images, source, uniform, packed)
    }

    fn with_images(
        device: &wgpu::Device,
        loader: &Loader,
        images: [(Option<UploadedImage>, wgpu::Sampler); SLOTS],
        source: Material,
        uniform: MaterialUniform,
        packed: Option<Vec2>,
    ) -> Self {
        let usage = BufferUsages::UNIFORM | BufferUsages::COPY_DST;
        let buffer = filled_buffer(device, &loader.queue, "oxivrm material", bytes_of(&uniform), usage);
        let mut entries = vec![wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }];
        for (i, (view, sampler)) in images.iter().enumerate() {
            let i = i as u32 + 1;
            entries.push(wgpu::BindGroupEntry {
                binding: i,
                resource: wgpu::BindingResource::TextureView(
                    view.as_ref().map_or(&loader.white, |v| &v.view),
                ),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: i + SLOTS as u32,
                resource: wgpu::BindingResource::Sampler(sampler),
            });
        }
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oxivrm material"),
            layout: &loader.material_layout,
            entries: &entries,
        });
        let memory = loader.keeper.keep([Owned::from(&buffer)]);
        let traits = Traits { neck: uniform.flags[0] & NECK_APART != 0, ..Traits::of(&source) };
        Self {
            traits,
            #[cfg(feature = "shaders")]
            shader: None,
            #[cfg(feature = "shaders")]
            usual: (group.clone(), traits),
            motion: [0.0; 3],
            uniform,
            buffer,
            group,
            packed,
            images,
            source,
            _memory: memory,
        }
    }

    /// Whether also passes that draw only depth need a fragment shader for it.
    pub fn needs_pixels(&self) -> bool {
        #[cfg(feature = "shaders")]
        if self.shader.is_some() {
            return !self.blend;
        }
        self.cutout
    }

    /// What it has without a shader of the app.
    #[cfg(feature = "shaders")]
    pub fn usual(&self) -> Traits {
        let Traits { double_sided, outline, .. } = self.traits;
        Traits { double_sided, outline, ..self.usual.1 }
    }

    #[cfg(feature = "shaders")]
    fn set_shader(&mut self, device: &wgpu::Device, shader: Option<&crate::Shader>) {
        self.shader = shader.cloned();
        self.traits = shader.map_or(self.usual(), |shader| shader.traits(self.usual()));
        self.group = shader.map_or(self.usual.0.clone(), |shader| {
            let images =
                self.images.iter().map(|(image, sampler)| (image.as_ref().map(|i| &i.view), sampler));
            shader.bind(device, &self.buffer, images.collect(), self.source.mtoon.is_some())
        });
    }

    /// The same material with values of its own.
    fn copy(&self, loader: &Loader) -> Self {
        let (images, source) = (self.images.clone(), self.source.clone());
        #[cfg_attr(not(feature = "shaders"), allow(unused_mut))]
        let mut copy = Self::with_images(&loader.device, loader, images, source, self.uniform, self.packed);
        #[cfg(feature = "shaders")]
        copy.set_shader(&loader.device, self.shader.as_ref());
        Self { motion: self.motion, ..copy }
    }
}

/// The textures of the shown materials, and which of them hold colors.
fn textures_of(vrm: &Vrm, shown: &HashSet<usize>) -> impl Iterator<Item = (usize, bool)> {
    let used = vrm.materials.iter().enumerate().filter(|(i, _)| shown.contains(i));
    used.flat_map(|(_, m)| slots(m)).filter_map(|(texture, srgb)| Some((texture?.texture, srgb)))
}

/// Uploads avatars from any thread, while the renderer keeps drawing.
///
/// ```no_run
/// # fn example(renderer: &oxivrm_wgpu::Renderer, device: &wgpu::Device, queue: &wgpu::Queue)
/// # -> Result<(), Box<dyn std::error::Error>> {
/// # use oxivrm::{Gltf, Vrm};
/// let gltf = Gltf::from_vec(std::fs::read("avatar.vrm")?)?;
/// let loader = renderer.loader(device, queue);
/// let loading = std::thread::spawn(move || {
///     let vrm = Vrm::from_gltf(&gltf)?;
///     let avatar = loader.load(&gltf, &vrm)?;
///     Ok::<_, Box<dyn std::error::Error + Send + Sync>>((vrm, avatar))
/// });
/// // Every frame, until it is there:
/// if loading.is_finished() {
///     let (vrm, avatar) = loading.join().expect("loading does not panic").map_err(|e| e.to_string())?;
/// }
/// # Ok(()) }
/// ```
#[derive(Clone)]
pub struct Loader {
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    pub(crate) keeper: Keeper,
    quality: Quality,
    submits: bool,
    neck_shadow: f32,
    #[cfg(feature = "pack")]
    pack_textures: bool,
    #[cfg(feature = "crowds")]
    levels: bool,
    white: wgpu::TextureView,
    material_layout: wgpu::BindGroupLayout,
    pub(crate) images: Arc<OnceLock<ImagePipelines>>,
    posing: Posing,
}

impl Loader {
    /// Leaves out the parts of textures that the avatar does not show, which saves
    /// 15% of the memory of large avatars on average, and up to 40%.
    ///
    /// It is off by default because it can change a few pixels at the edges of the
    /// body. Packed textures also stay where they are if your program moves, scales
    /// or turns them through [`Vrm::materials`], or adds expressions that do.
    /// Textures that move in the file itself are never packed.
    #[cfg(feature = "pack")]
    pub fn pack_textures(mut self) -> Self {
        self.pack_textures = true;
        self
    }

    /// Never calls [`wgpu::Queue::submit`], so that uploads wait for the next one of your program.
    ///
    /// Only for wgpu 30, which fails to configure a surface if another thread submits at that
    /// moment. wgpu 31 doesn't. Your program has to keep submitting, because until then the
    /// images waiting for it take up memory.
    pub fn without_submits(self) -> Self {
        Self { submits: false, ..self }
    }

    /// How much shadow of the avatar itself, such as that of its head, falls on the neck, from 0
    /// for none to 1, the default. That goes for [`Style::shadows`](crate::Style::shadows) and
    /// [`Style::body_shadow`](crate::Style::body_shadow). Rooms and other avatars still shade it,
    /// apart from what is closer than its own hair, and the rest of the body keeps its shadows.
    ///
    /// For avatars that look better with a bright neck. Clones of a loader share everything
    /// else, so each avatar can have its own: `loader.clone().neck_shadow(0.0).load(&gltf, &vrm)`.
    pub fn neck_shadow(self, strength: f32) -> Self {
        let neck_shadow = if strength.is_nan() { 1.0 } else { strength.clamp(0.0, 1.0) };
        Self { neck_shadow, ..self }
    }

    /// What [`Loader::neck_shadow`] was set to.
    #[doc(hidden)]
    pub fn shadow_on_neck(&self) -> f32 {
        self.neck_shadow
    }

    /// Uploads an avatar for the renderer that this loader came from. The
    /// [`Gltf`] is not needed afterwards.
    pub fn load(&self, gltf: &Gltf, vrm: &Vrm) -> Result<Avatar, Error> {
        self.load_with(gltf, vrm, Meshes::default(), [])
    }

    /// The images that [`Loader::load`] is going to read, apart from those it packs. Where
    /// there are no threads, as in browsers, call [`ImageJob::prepare`] elsewhere, then
    /// [`Loader::upload`] for one image at a time, and in the end [`Loader::load_with`].
    pub fn images(&self, gltf: &Gltf, vrm: &Vrm) -> Vec<ImageJob> {
        #[cfg(feature = "pack")]
        if self.pack_textures {
            // Which ones it packs depends on the meshes.
            return Vec::new();
        }
        let meshes = vrm.nodes.iter().filter_map(|node| gltf.json.meshes.get(node.mesh?));
        let shown = meshes.flat_map(|mesh| mesh.primitives.iter().filter_map(|p| p.material)).collect();
        Textures::new(&self.device, &self.queue, gltf, self.quality).jobs(textures_of(vrm, &shown))
    }

    /// Sends an image to the GPU. Fails if its data does not fit its size.
    pub fn upload(&self, job: ImageJob, image: ReadyImage) -> Result<UploadedImage, String> {
        UploadedImage::new(&self.device, &self.queue, self.submits, job, image)
    }

    /// Like [`Loader::load`], with meshes and images that are partly or fully ready. Does what
    /// is missing. An error with an image becomes a warning, and the avatar does without that image.
    pub fn load_with(
        &self,
        gltf: &Gltf,
        vrm: &Vrm,
        meshes: Meshes,
        images: impl IntoIterator<Item = (ImageJob, Result<UploadedImage, String>)>,
    ) -> Result<Avatar, Error> {
        Avatar::build(self, gltf, vrm, meshes, &mut images.into_iter())
    }

    /// Also makes simpler meshes of each avatar, which the renderer uses when it is small in
    /// the picture, and for its shadow at any size. They make many avatars at once much
    /// cheaper. A single one gains little. Loading takes longer.
    #[cfg(feature = "crowds")]
    pub fn for_crowds(self) -> Self {
        Self { levels: true, ..self }
    }

    /// Another avatar from the same file, which needs little memory of its own. `vrm` can be a
    /// clone, and poses, expressions and colors are independent. The first avatar may be dropped.
    pub fn copy(&self, avatar: &Avatar, vrm: &Vrm) -> Avatar {
        let materials = avatar.materials.iter().map(|m| m.copy(self)).collect();
        let mut copy = Avatar::with_meshes(self, avatar.shared.clone(), materials);
        copy.warnings = avatar.warnings.clone();
        copy.hidden = avatar.hidden.clone();
        copy.update(&self.queue, vrm, 0.0);
        copy
    }
}

impl Renderer {
    /// Loads avatars on another thread.
    pub fn loader(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Loader {
        Loader {
            device: device.clone(),
            queue: queue.clone(),
            keeper: self.keeper.clone(),
            quality: self.quality(),
            submits: true,
            neck_shadow: 1.0,
            #[cfg(feature = "pack")]
            pack_textures: false,
            #[cfg(feature = "crowds")]
            levels: false,
            white: self.white.clone(),
            material_layout: self.material_layout.clone(),
            images: self.image_pipelines.clone(),
            posing: self.posing.clone(),
        }
    }
}

impl Avatar {
    /// Uploads an avatar. The [`Gltf`] is not needed afterwards. This can take a
    /// second or more, so programs with a window should use a [`Loader`].
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        renderer: &Renderer,
        gltf: &Gltf,
        vrm: &Vrm,
    ) -> Result<Self, Error> {
        renderer.loader(device, queue).load(gltf, vrm)
    }

    fn build(
        loader: &Loader,
        gltf: &Gltf,
        vrm: &Vrm,
        mut meshes: Meshes,
        images: &mut dyn Iterator<Item = Uploaded>,
    ) -> Result<Self, Error> {
        let (device, queue) = (&loader.device, &loader.queue);
        while meshes.read_next(gltf, vrm) {}
        if let Some(error) = meshes.too_large {
            return Err(error);
        }
        let mut built = meshes.built;
        if built.draws.is_empty() {
            return Err(Error::NothingToDraw);
        }
        if loader.neck_shadow < 1.0 {
            built.set_neck_shadow(vrm, loader.neck_shadow);
        }
        let mut textures = Textures::new(device, queue, gltf, loader.quality);
        textures.submits = loader.submits;
        #[allow(unused_mut)]
        let mut packed = vec![None; vrm.materials.len()];
        #[cfg(feature = "pack")]
        if loader.pack_textures {
            packed = built.pack_textures(vrm, &mut textures);
        }
        let mut sources = vrm.materials.clone();
        if built.draws.iter().any(|d| d.material == sources.len()) {
            // Parts without a material get glTF's default one: white and rough.
            sources.push(Material {
                color: [1.0; 4],
                normal_scale: 1.0,
                metallic: 0.0,
                roughness: 1.0,
                ..Material::default()
            });
        }
        built.merge_draws(&sources);
        built.measure_joints();
        #[allow(unused_mut)]
        let mut levels = Vec::new();
        #[cfg(feature = "crowds")]
        if loader.levels {
            levels = built.simplify(vrm);
        }
        (built.faces, built.on_head, built.on_neck) = Default::default();
        built.split_heads(&mut levels, vrm, &sources);

        let needed = built.largest() as u64;
        let allowed = loader.posing.most(device);
        if needed > allowed {
            return Err(Error::TooLarge { needed, allowed });
        }

        let mut bytes = 0;
        let mut buffer = |label, contents: &[u8], usage| {
            let contents = if contents.is_empty() { &[0u8; 16] } else { contents };
            bytes += contents.len() as u64;
            filled_buffer(device, queue, label, contents, usage)
        };
        let shown: HashSet<usize> = built.draws.iter().map(|d| d.material).collect();
        // These are sent before the images are read, so that not everything is in memory at once.
        let vertex_count = built.vertices.len() as u32;
        let data = |kind, contents: &[u8]| loader.posing.filled(device, queue, kind, contents);
        let has_buffers = loader.posing.has_buffers();
        #[cfg(feature = "webgl")]
        let morphed = (!has_buffers).then(|| built.number_morphed());
        let vertices = std::mem::take(&mut built.vertices);
        #[cfg(not(feature = "webgl"))]
        let morphed: Option<()> = None;
        let vertices = match morphed {
            #[cfg(feature = "webgl")]
            Some(morphed) => Vertices::Drawn {
                places: split(device, queue, "oxivrm places", &vertices, Vertex::place),
                normals: split(device, queue, "oxivrm normals", &vertices, Vertex::normals),
                morphed,
            },
            _ => Vertices::Stored(data(Kind::Vertices, cast_slice(&vertices))),
        };
        let first_delta = data(Kind::Ranges, cast_slice(&std::mem::take(&mut built.first_delta)));
        let deltas = data(Kind::Deltas, cast_slice(&std::mem::take(&mut built.deltas)));
        let uvs = std::mem::take(&mut built.uvs);
        let set = |k: usize| uvs.iter().map(|uv| [uv[k], uv[k + 1]]).collect::<Vec<[f32; 2]>>();
        let mut textures_used = vrm.materials.iter().flat_map(slots).filter_map(|(texture, _)| texture);
        let has_second = textures_used.any(|t| t.tex_coord == 1) || uvs.iter().any(|uv| uv[2..] != [0.0; 2]);
        let second_uvs =
            has_second.then(|| buffer("oxivrm second uvs", cast_slice(&set(2)), BufferUsages::VERTEX));
        let uvs = buffer("oxivrm uvs", cast_slice(&set(0)), BufferUsages::VERTEX);
        #[allow(unused_mut)]
        let mut pieces = Vec::new();
        #[allow(unused_mut)]
        let mut short = if has_buffers { built.short_indices(&levels) } else { None };
        let indices = std::mem::take(&mut built.indices);
        #[cfg(feature = "webgl")]
        if !has_buffers && let Some(found) = in_pieces(&indices, u16::MAX.into()) {
            pieces = found.1;
            short = Some(found.0);
        }
        let (indices, index_format) = match &short {
            Some(short) => (cast_slice(short), wgpu::IndexFormat::Uint16),
            None => (cast_slice(&indices), wgpu::IndexFormat::Uint32),
        };
        let indices = buffer("oxivrm indices", indices, BufferUsages::INDEX);
        if loader.submits {
            queue.submit([]);
        }

        textures.load(textures.jobs(textures_of(vrm, &shown)), images);
        let states = vrm.expressions.materials();
        let materials = (sources.into_iter().enumerate())
            .map(|(i, source)| {
                let packed = packed.get(i).copied().flatten();
                DrawMaterial::new(device, loader, &mut textures, source, states.get(i), packed)
            })
            .collect();
        built.warnings.append(&mut textures.warnings);
        let Builder { draws, nodes, joints, targets, warnings, .. } = built;
        let shared_bytes = vertices.bytes() + first_delta.bytes() + deltas.bytes();
        let buffers = [&uvs, &indices].into_iter().chain(&second_uvs).chain(vertices.buffers());
        let data = [&first_delta, &deltas].into_iter().filter_map(Data::buffer);
        let shared = Shared {
            _memory: loader.keeper.keep(buffers.chain(data).map(Owned::from)),
            nodes,
            joints,
            targets,
            vertices,
            first_delta,
            deltas,
            uvs,
            second_uvs,
            indices,
            index_format,
            pieces,
            vertex_count,
            draws,
            levels,
        };
        let mut avatar = Self::with_meshes(loader, Arc::new(shared), materials);
        avatar.bytes += bytes + shared_bytes + textures.bytes;
        avatar.warnings = warnings;
        avatar.update(queue, vrm, 0.0);
        Ok(avatar)
    }

    fn with_meshes(loader: &Loader, shared: Arc<Shared>, materials: Vec<DrawMaterial>) -> Self {
        let (device, posing) = (&loader.device, &loader.posing);
        let (stored, count) = match &shared.vertices {
            Vertices::Stored(data) => (Some(data), shared.vertex_count),
            #[cfg(feature = "webgl")]
            Vertices::Drawn { morphed, .. } => (None, morphed.count),
        };
        let joints = posing.joints(device, shared.joints.len(), count);
        let weights = posing.empty(device, Kind::Weights, shared.targets.len().max(1) * 8);
        let pose_params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("oxivrm pose settings"),
            size: 32,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let data = [&shared.first_delta, &shared.deltas, &weights];
        let mesh = posing.mesh(device, stored, &joints, data, &pose_params, count);
        let posed = mesh.buffer().map_or(0, wgpu::Buffer::size);
        let bytes = joints.bytes() + weights.bytes() + posed + pose_params.size();
        let buffers = [joints.buffer(), weights.buffer(), mesh.buffer(), Some(&pose_params)];
        Self {
            _memory: loader.keeper.keep(buffers.into_iter().flatten().map(Owned::from)),
            warnings: Vec::new(),
            uvs: shared.uvs.clone(),
            second_uvs: shared.second_uvs.clone(),
            indices: shared.indices.clone(),
            index_format: shared.index_format,
            shared,
            materials,
            mesh,
            pose_params,
            bounds: (Vec3::ZERO, Vec3::ZERO),
            reach: (Vec3::ZERO, Vec3::ZERO),
            scale: 1.0,
            posed_state: Mutex::default(),
            waited: 0.0,
            speed: crowd::SPEED,
            cast: Cast::new(),
            head_start: crowd::head_start(),
            body: Vec::new(),
            joints,
            weights,
            joint_data: Vec::new(),
            weight_data: Vec::new(),
            hidden: HashSet::new(),
            bytes,
        }
    }

    /// Sends the pose, morph weights and material values to the GPU. Call it
    /// once per frame, after [`Vrm::update`]. `dt` moves animated textures.
    ///
    /// Changes to [`Vrm::materials`] show at once, except for which textures
    /// they use, the alpha mode, the draw order, and whether they are MToon.
    /// Textures cannot be moved if they were packed by `Loader::pack_textures`.
    pub fn update(&mut self, queue: &wgpu::Queue, vrm: &Vrm, dt: f32) {
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        let (mut reach_low, mut reach_high) = (low, high);
        for &node in &self.shared.nodes {
            let at = vrm.nodes[node].world().w_axis.truncate();
            (low, high) = (low.min(at), high.max(at));
        }
        let mut moved = 0f32;
        self.joint_data.resize(self.shared.joints.len(), Mat4::ZERO);
        for (joint, place) in self.shared.joints.iter().zip(&mut self.joint_data) {
            let matrix = vrm.nodes[joint.node].world() * joint.inverse_bind;
            let old = std::mem::replace(place, matrix);
            let (middle, half) = joint.reach;
            if half.x >= 0.0 {
                let radius = half.length();
                let turned = matrix - old;
                let turn = turned.x_axis.length_squared().max(turned.y_axis.length_squared());
                let turn = turn.max(turned.z_axis.length_squared()).sqrt() * radius;
                moved = moved.max(turned.transform_point3(middle).length() + turn);
                let size = matrix.x_axis.length_squared().max(matrix.y_axis.length_squared());
                let size = size.max(matrix.z_axis.length_squared()).sqrt();
                let (middle, radius) = (matrix.transform_point3(middle), Vec3::splat(radius * size));
                (reach_low, reach_high) = (reach_low.min(middle - radius), reach_high.max(middle + radius));
            }
        }
        // Bones lie inside the body, so leave room for flesh, hair and clothes.
        let scale = vrm.nodes.placement.scale;
        let room = Vec3::splat(0.25 * scale);
        self.bounds = (low - room, high + room);
        self.scale = scale;
        self.body = body(vrm);
        self.joints.write_joints(queue, &self.joint_data);

        let old = std::mem::take(&mut self.weight_data);
        self.weight_data.extend(self.shared.targets.iter().map(|&(node, index, largest)| {
            let weight = vrm.expressions.morph_weights(node).get(index).copied().unwrap_or(0.0);
            [weight, weight * largest]
        }));
        for (old, new) in old.iter().zip(&self.weight_data) {
            moved = moved.max((old[1] - new[1]).abs() * vrm.nodes.placement.scale);
        }
        match moved.is_finite() {
            true => self.cast.way += f64::from(moved),
            false => self.cast.look += 1,
        }
        if dt > 0.0 {
            // Fast movements often pause for a moment.
            self.speed = (moved / dt).max(self.speed * (-dt).exp()).min(crowd::SPEED);
        }
        let morphs = old != self.weight_data;
        if morphs {
            self.weights.write(queue, cast_slice(&self.weight_data));
            #[cfg(feature = "webgl")]
            if let Vertices::Drawn { morphed, .. } = &self.shared.vertices {
                // Often only a few morphs do something now, and most of them only to the face.
                let now =
                    self.weight_data.iter().zip(&morphed.targets).filter(|(weight, _)| weight[0] != 0.0);
                let places = now
                    .fold(NOWHERE, |all, (_, target)| all.start.min(target.start)..all.end.max(target.end));
                self.mesh.morph_only(places, morphed.joint_mask);
            }
        }
        if morphs || self.mesh.follows_joints() {
            *self.posed_state.get_mut().unwrap_or_else(PoisonError::into_inner) = Posed::default();
        }

        let mut outline = 0f32;
        let now = vrm.materials.iter().zip(vrm.expressions.materials());
        for (material, (now, state)) in self.materials.iter_mut().zip(now) {
            // MToon shading can't be added or taken away while running.
            let same_kind = now.mtoon.is_some() == material.source.mtoon.is_some();
            let now = if same_kind { now } else { &material.source };
            material.traits.double_sided = now.double_sided;
            material.traits.outline = has_outline(now);
            if let Some(toon) = &now.mtoon {
                if toon.outline_width_mode == OutlineWidth::World {
                    outline = outline.max(toon.outline_width);
                }
                let speed = [toon.uv_scroll_speed.x, toon.uv_scroll_speed.y, toon.uv_rotation_speed];
                // Without a mask, whole turns make no difference. With one they would show as a jump.
                let turn = [1.0, 1.0, std::f64::consts::TAU];
                for k in 0..3 {
                    material.motion[k] += speed[k] as f64 * dt as f64;
                    if toon.uv_animation_mask.is_none() {
                        // Mirrored textures repeat every two units.
                        material.motion[k] %= 2.0 * turn[k];
                    }
                }
            }
            let mut uniform =
                uniform(now, &material.source, Some(state), material.motion, scale, material.packed);
            uniform.flags[0] |= material.uniform.flags[0] & NECK_APART;
            if uniform != material.uniform {
                queue.write_buffer(&material.buffer, 0, bytes_of(&uniform));
                material.uniform = uniform;
                // Only the holes in it can change a shadow.
                self.cast.look += u64::from(material.traits.cutout);
            }
        }
        #[cfg(feature = "shaders")]
        let outline = {
            let shaders = self.materials.iter().filter_map(|m| m.shader.as_ref());
            outline + shaders.map(crate::Shader::reach).fold(0.0, f32::max)
        };
        let outline = Vec3::splat(outline * scale);
        self.reach = (reach_low - outline, reach_high + outline);
    }

    /// Draws a material with a shader of your own, or as usual again with `None`. `material` is its place in
    /// [`Vrm::materials`]. Returns whether there is one. Outlines need the shader too, if the material has
    /// them.
    ///
    /// ```no_run
    /// # fn example(avatar: &mut oxivrm_wgpu::Avatar, shader: &oxivrm_wgpu::Shader, device: &wgpu::Device) {
    /// # use oxivrm_wgpu::wgpu;
    /// avatar.set_shader(device, 0, Some(shader));
    /// avatar.set_shader(device, 0, None);
    /// # }
    /// ```
    #[cfg(feature = "shaders")]
    pub fn set_shader(
        &mut self,
        device: &wgpu::Device,
        material: usize,
        shader: Option<&crate::Shader>,
    ) -> bool {
        let Some(material) = self.materials.get_mut(material) else { return false };
        if material.shader.as_ref() != shader {
            material.set_shader(device, shader);
            self.cast.look += 1;
        }
        true
    }

    /// Whether a shader of the app may change its shape at any time.
    pub(crate) fn is_reshaped(&self) -> bool {
        #[cfg(feature = "shaders")]
        return self.materials.iter().filter_map(|m| m.shader.as_ref()).any(crate::Shader::shapes);
        #[cfg(not(feature = "shaders"))]
        false
    }

    /// How far outlines go beyond [`Avatar::reach`] in a picture of this height, in pixels.
    pub(crate) fn outline_pixels(&self, style: &crate::Style, height: u32) -> f32 {
        let (least, most) = style.outline_pixels;
        let outlined = self.materials.iter().filter(|m| m.traits.outline);
        let width = outlined.map(|m| {
            let on_screen = m.uniform.flags[0] & OUTLINE_SCREEN != 0;
            let width = if on_screen { m.uniform.surface[3] * height as f32 } else { 0.0 };
            if style.extras { width.max(least).min(most.max(least)) } else { width }
        });
        width.fold(0.0, f32::max)
    }

    /// Spares the processor: tells whether to move this avatar in this frame, and by how many
    /// seconds. Avatars in the picture take fewer and longer steps if they are small there and
    /// move slowly, and those outside it about ten per second. Avatars that look large move in
    /// every frame.
    ///
    /// ```no_run
    /// # fn example(crowd: &mut [(oxivrm::Vrm, oxivrm_wgpu::Avatar)], queue: &wgpu::Queue,
    /// # camera: &oxivrm_wgpu::Camera, size: (u32, u32), dt: f32) {
    /// for (vrm, avatar) in crowd {
    ///     if let Some(dt) = avatar.due(dt, camera, size) {
    ///         vrm.update(dt);
    ///         avatar.update(queue, vrm, dt);
    ///     }
    /// }
    /// # }
    /// ```
    pub fn due(&mut self, dt: f32, camera: &Camera, size: (u32, u32)) -> Option<f32> {
        self.waited += dt;
        // Frames never take exactly the same time.
        if self.waited + self.head_start + dt * 0.5 < crowd::step(self, camera, size) {
            return None;
        }
        self.head_start = 0.0;
        Some(std::mem::take(&mut self.waited))
    }

    /// Shows or hides the mesh at a node, for everybody. For the view through the avatar's own
    /// eyes, see [`Scene::first_person`](crate::Scene::first_person).
    pub fn set_visible(&mut self, node: usize, visible: bool) {
        let changed = match visible {
            true => self.hidden.remove(&node),
            false => self.hidden.insert(node),
        };
        self.cast.look += u64::from(changed);
    }

    /// The lowest and highest corner of a box around the avatar in its current pose, in the
    /// world, such as to aim a camera. Close in the pose of the file, and up to a little too
    /// large otherwise. Leaves room for morphs. `None` if no vertex has a place.
    pub fn bounds(&self, vrm: &Vrm) -> Option<(Vec3, Vec3)> {
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for joint in self.shared.joints.iter().filter(|joint| joint.reach.1.x >= 0.0) {
            let matrix = vrm.nodes[joint.node].world() * joint.inverse_bind;
            let (middle, half) = (matrix.transform_point3(joint.reach.0), joint.reach.1);
            let axes = [matrix.x_axis * half.x, matrix.y_axis * half.y, matrix.z_axis * half.z];
            let half: Vec3 = axes.into_iter().map(|axis| axis.truncate().abs()).sum();
            (low, high) = (low.min(middle - half), high.max(middle + half));
        }
        (low.is_finite() && high.is_finite()).then_some((low, high))
    }

    /// Bytes of GPU memory that this avatar uses.
    pub fn gpu_bytes(&self) -> u64 {
        self.bytes
    }

    /// Prepares a pass for [`Avatar::draw`].
    pub(crate) fn bind(&self, pass: &mut wgpu::RenderPass) -> Bound {
        self.mesh.bind(pass);
        pass.set_index_buffer(self.indices.slice(..), self.index_format);
        Bound::default()
    }

    /// `needs` says what the pipeline reads.
    fn bind_vertices(&self, pass: &mut wgpu::RenderPass, bound: &mut Bound, needs: Needs, first: u32) {
        let place = u64::from(first);
        if bound.places != Some(first) {
            bound.places = Some(first);
            #[cfg(feature = "webgl")]
            if let Vertices::Drawn { places, .. } = &self.shared.vertices {
                pass.set_vertex_buffer(0, places.slice(place * PLACE_SIZE..));
            }
        }
        if needs == Needs::All && bound.others != Some(first) {
            bound.others = Some(first);
            pass.set_vertex_buffer(1, self.uvs.slice(place * 8..));
            // Without a second set nothing reads this, but the pipelines expect a buffer.
            pass.set_vertex_buffer(2, self.second_uvs.as_ref().unwrap_or(&self.uvs).slice(place * 8..));
            #[cfg(feature = "webgl")]
            if let Vertices::Drawn { normals, .. } = &self.shared.vertices {
                pass.set_vertex_buffer(3, normals.slice(place * NORMAL_SIZE..));
            }
        }
    }

    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass,
        bound: &mut Bound,
        needs: Needs,
        part: &Triangles,
    ) {
        if self.shared.pieces.is_empty() {
            self.bind_vertices(pass, bound, needs, 0);
            return pass.draw_indexed(part.indices.clone(), part.base_vertex, 0..1);
        }
        let after = self.shared.pieces.partition_point(|piece| piece.indices.end <= part.indices.start);
        for Piece { indices, first_vertex } in &self.shared.pieces[after..] {
            if indices.start >= part.indices.end {
                break;
            }
            self.bind_vertices(pass, bound, needs, *first_vertex);
            let indices = indices.start.max(part.indices.start)..indices.end.min(part.indices.end);
            // The number of the instance tells the shader which vertex is the first.
            pass.draw_indexed(indices, 0, *first_vertex..first_vertex + 1);
        }
    }

    /// How many vertices a mesh level has. Level 0 is the avatar as it is.
    pub(crate) fn vertices(&self, level: usize) -> u32 {
        self.level(level).map_or(self.shared.vertex_count, |l| l.vertices)
    }

    fn level(&self, level: usize) -> Option<&Level> {
        self.shared.levels.get(level.checked_sub(1)?)
    }

    /// The simplest mesh that is at most `error` meters off.
    pub(crate) fn level_for(&self, error: f32) -> usize {
        self.shared.levels.partition_point(|l| l.error * self.scale <= error)
    }

    /// The visible solid parts, joined where they lie next to each other.
    /// `sided` picks the double-sided ones or the others.
    pub(crate) fn solid(&self, level: usize, own: bool, sided: Option<bool>) -> Vec<Triangles> {
        let wanted =
            |m: &DrawMaterial| !m.blend && !m.needs_pixels() && sided.is_none_or(|s| s == m.double_sided);
        let mut joined: Vec<Triangles> = Vec::new();
        for (next, _) in self.visible(level, own).filter(|(_, m)| wanted(m)) {
            match joined.last_mut() {
                Some(last)
                    if (last.indices.end, last.base_vertex) == (next.indices.start, next.base_vertex) =>
                {
                    last.indices.end = next.indices.end;
                }
                _ => joined.push(next),
            }
        }
        joined
    }

    /// `own` is for what the avatar sees of itself, instead of what others see.
    pub(crate) fn visible(
        &self,
        level: usize,
        own: bool,
    ) -> impl Iterator<Item = (Triangles, &DrawMaterial)> {
        let simpler = self.level(level);
        let draws = self.shared.draws.iter().enumerate().filter(|(_, d)| !self.hidden.contains(&d.node));
        draws
            .filter(move |(_, d)| own || !d.own_only)
            .map(move |(i, d)| {
                let indices = match own {
                    true => simpler.map_or(&d.own, |l| &l.own[i]).clone(),
                    false => simpler.map_or(&d.indices, |l| &l.indices[i]).clone(),
                };
                (Triangles { indices, base_vertex: d.base_vertex }, &self.materials[d.material])
            })
            .filter(|(triangles, _)| !triangles.indices.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn necks_belong_to_the_body_up_to_the_chin() {
        assert_eq!([0.0, 0.5, 0.8].map(|on_head| body_share(on_head, true)), [1.0; 3]);
        assert_eq!(body_share(1.0, true), 0.0);
        assert!((0.7..0.8).contains(&body_share(0.9, true)), "no edge below the chin");
        // Hair that ends on the chest gets no edge either.
        assert_eq!([1.0, 0.8, 0.4].map(|on_head| body_share(on_head, false)), [0.0; 3]);
        assert!((0.4..0.6).contains(&body_share(0.17, false)));
        assert_eq!(body_share(0.0, false), 1.0);
    }

    #[test]
    fn the_neck_can_have_less_shadow() {
        let shares = |body, neck, strength| {
            let both = with_neck_shadow(body, neck, strength);
            (both >> 4, both & 15)
        };
        assert_eq!(shares(255, 1.0, 0.0), (15, 0), "none on the neck, which still is no face");
        assert_eq!(shares(255, 0.0, 0.0), (15, 15), "all of it on the chest");
        assert_eq!(shares(255, 1.0, 0.6), (15, 9));
        assert_eq!(shares(255, 0.4, 0.0), (15, 9), "soft at the collar");
        assert_eq!(shares(0, 1.0, 0.5), (0, 0), "never any on the face");
    }

    #[test]
    fn packed_weights_add_up() {
        let third = 1.0 / 3.0;
        for weights in [
            [1.0, 0.0, 0.0, 0.0],
            [0.25; 4],
            [third, third, third, 0.0],
            [0.7, 0.1, 0.1, 0.1],
            [0.5, 0.49999, 0.00001, 0.0],
        ] {
            let packed = pack_weights(weights);
            assert_eq!(packed.iter().map(|w| *w as u32).sum::<u32>(), 65535, "{weights:?}");
            for (packed, weight) in packed.iter().zip(weights) {
                assert!((*packed as f32 - weight * 65535.0).abs() <= 2.0, "{weights:?}");
                assert!(weight > 0.0 || *packed == 0, "{weights:?} moves with a bone it is not on");
            }
        }
    }

    #[cfg(feature = "webgl")]
    #[test]
    fn indices_come_in_pieces_that_16_bits_can_reach() {
        let pieces = |indices: &[u32]| {
            let (short, pieces) = in_pieces(indices, 100)?;
            for Piece { indices: range, first_vertex } in &pieces {
                for i in range.start as usize..range.end as usize {
                    assert_eq!(short[i] as u32 + first_vertex, indices[i]);
                    assert!(short[i] < 100);
                }
            }
            Some(pieces.iter().map(|p| (p.indices.clone(), p.first_vertex)).collect::<Vec<_>>())
        };
        assert_eq!(pieces(&[5, 6, 7, 99, 9, 8]), Some(vec![(0..6, 0)]));
        assert_eq!(pieces(&[5, 6, 7, 100, 9, 8]), Some(vec![(0..6, 5)]));
        assert_eq!(
            pieces(&[50, 60, 70, 160, 90, 80, 0, 1, 2]),
            Some(vec![(0..3, 50), (3..6, 80), (6..9, 0)])
        );
        assert_eq!(pieces(&[0, 1, 100]), None);
        // Too many parts would take longer than larger indices.
        let far_apart: Vec<u32> =
            (0..100).flat_map(|i| [i % 2 * 1000, i % 2 * 1000 + 1, 2 + i % 2 * 1000]).collect();
        assert_eq!(pieces(&far_apart), None);
    }

    #[cfg(feature = "webgl")]
    #[test]
    fn vertices_with_morphs_get_numbers() {
        let vertex = Vertex { weights: [65535, 0, 0, 0], joints: [7, 0, 0, 0], ..Vertex::zeroed() };
        let delta = |target| Delta { target, position: [0; 3], normal: 0 };
        let target = (0, 0, 1.0);
        let joint = Joint { node: 0, inverse_bind: Mat4::IDENTITY, reach: (Vec3::ZERO, Vec3::ZERO) };
        let mut built = Builder {
            vertices: vec![vertex; 5],
            first_delta: vec![0, 0, 3, 3, 3, 4],
            deltas: [0, 1, 2, 1].map(delta).to_vec(),
            targets: vec![target; 4],
            ..Default::default()
        };
        let morphed = built.number_morphed();
        assert_eq!((morphed.count, morphed.joint_mask), (2, 0xffff));
        assert_eq!(morphed.targets, [0..1, 0..2, 0..1, NOWHERE]);
        assert_eq!(built.vertices.iter().map(|v| v.weights[3]).collect::<Vec<_>>(), [0, 1, 0, 0, 2]);
        assert_eq!(built.first_delta, [0, 3, 4]);
        // Too many for 16 bits, with few or many joints.
        let count = 70000;
        for joints in [100, 5000] {
            let mut built = Builder {
                vertices: vec![vertex; count],
                first_delta: (0..=count as u32).collect(),
                deltas: vec![delta(0); count],
                targets: vec![target],
                joints: (0..joints).map(|_| joint.clone()).collect(),
                ..Default::default()
            };
            let morphed = built.number_morphed();
            assert_eq!((morphed.count, &morphed.targets[0]), (count as u32, &(0..count as u32)));
            let last = built.vertices[count - 1];
            if joints == 100 {
                assert_eq!(morphed.joint_mask, 0xfff);
                assert_eq!((last.joints, last.weights[3]), ([0x1007, 0, 0, 0], 4464));
            } else {
                assert_eq!(morphed.joint_mask, 0xffff);
                assert_eq!((last.joints, last.weights[3]), ([7, 0, 0, 0], 65535));
            }
        }
    }

    fn short(draws: &[&[u32]]) -> Option<(Vec<u16>, Vec<i32>)> {
        let mut built = Builder::default();
        for indices in draws {
            let start = built.indices.len() as u32;
            built.indices.extend(*indices);
            let indices = start..built.indices.len() as u32;
            built.draws.push(Draw {
                indices,
                base_vertex: 0,
                material: 0,
                node: 0,
                own: 0..0,
                own_only: false,
            });
        }
        let old = built.indices.clone();
        let short = built.short_indices(&[])?;
        for draw in &built.draws {
            for i in draw.indices.start as usize..draw.indices.end as usize {
                assert_eq!(i64::from(short[i]) + i64::from(draw.base_vertex), i64::from(old[i]));
            }
        }
        Some((short, built.draws.iter().map(|d| d.base_vertex).collect()))
    }

    #[test]
    fn indices_take_16_bits_where_draws_allow() {
        // Small avatars keep their indices.
        assert_eq!(short(&[&[5, 6, 7], &[65535, 9, 8]]), Some((vec![5, 6, 7, 65535, 9, 8], vec![0, 0])));
        // Neighbors share a base while they fit, and the order never changes.
        let far = [&[0, 1, 2][..], &[65536, 65537, 65538], &[70000, 70001, 131071], &[3, 4, 5]];
        assert_eq!(short(&far).unwrap().1, [0, 65536, 65536, 3]);
        assert_eq!(short(&[&[0, 1, 2], &[7, 8, 65542]]).unwrap().1, [0, 7]);
        assert_eq!(short(&[&[0, 1, 2], &[7, 8, 65543]]), None);
    }

    #[test]
    fn simpler_meshes_share_the_base_of_their_draw() {
        let draw = |indices, base_vertex| Draw {
            indices,
            base_vertex,
            material: 0,
            node: 0,
            own: 0..0,
            own_only: false,
        };
        let mut built = Builder {
            indices: vec![0, 1, 2, 80000, 80001, 80002, 0, 1, 1, 79000, 80001, 80002],
            draws: vec![draw(0..3, 0), draw(3..6, 0)],
            ..Builder::default()
        };
        let level = Level { error: 0.1, vertices: 0, indices: vec![6..9, 9..12], own: vec![0..0; 2] };
        let short = built.short_indices(&[level]).unwrap();
        assert_eq!(built.draws[1].base_vertex, 79000);
        assert_eq!(short, [0, 1, 2, 1000, 1001, 1002, 0, 1, 1, 0, 1001, 1002]);
    }
}
