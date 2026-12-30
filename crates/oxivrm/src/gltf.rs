//! A small, forgiving glTF 2.0 reader.
//!
//! It reads only what an avatar needs. Unknown extensions are kept as JSON, and
//! an index that points nowhere becomes an error or a `None`, never a panic.

use std::{
    borrow::Cow,
    collections::HashMap,
    fmt,
    ops::Range,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use base64::Engine;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::Error;

/// JSON extensions keyed by extension name.
pub type Extensions = Map<String, Value>;

/// A parsed glTF file and its binary buffers.
#[derive(Debug, Clone, Default)]
pub struct Gltf {
    /// The JSON part of the file.
    pub json: Root,
    /// Damage in the file that was worked around.
    pub warnings: Vec<String>,
    buffers: Vec<Vec<u8>>,
    /// Images that are files of their own.
    images: HashMap<usize, Vec<u8>>,
    /// The first buffer, if it is not in memory.
    outside: Option<Outside>,
}

/// Binary data that stays where it is until it is needed.
#[derive(Clone)]
struct Outside {
    place: Range<usize>,
    read: Arc<Read>,
}

/// Gets a position in the file, and fills the slice with what is there.
type Read = dyn Fn(usize, &mut [u8]) + Send + Sync;

impl fmt::Debug for Outside {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.place.fmt(f)
    }
}

/// The glTF JSON root.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Root {
    #[allow(missing_docs)]
    pub nodes: Vec<Node>,
    #[allow(missing_docs)]
    pub meshes: Vec<Mesh>,
    #[allow(missing_docs)]
    pub skins: Vec<Skin>,
    #[allow(missing_docs)]
    pub materials: Vec<Material>,
    #[allow(missing_docs)]
    pub textures: Vec<Texture>,
    #[allow(missing_docs)]
    pub images: Vec<Image>,
    #[allow(missing_docs)]
    pub samplers: Vec<Sampler>,
    #[allow(missing_docs)]
    pub accessors: Vec<Accessor>,
    #[allow(missing_docs)]
    pub buffer_views: Vec<BufferView>,
    #[allow(missing_docs)]
    pub animations: Vec<Animation>,
    /// Index of the scene to show.
    pub scene: Option<usize>,
    #[allow(missing_docs)]
    pub scenes: Vec<Scene>,
    #[allow(missing_docs)]
    pub extensions: Extensions,
    #[allow(missing_docs)]
    pub asset: Asset,
    /// Data that an app added to the file.
    pub extras: Value,
    /// Extensions without which the file cannot be read correctly.
    pub extensions_required: Vec<String>,
    buffers: Vec<Buffer>,
}

/// Facts about the file itself.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
#[allow(missing_docs)]
pub struct Asset {
    pub extras: Value,
}

/// The top-level nodes that are shown together.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
#[allow(missing_docs)]
pub struct Scene {
    pub nodes: Vec<usize>,
    pub extras: Value,
}

/// A glTF node.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
#[allow(missing_docs)]
pub struct Node {
    pub name: Option<String>,
    pub children: Vec<usize>,
    pub mesh: Option<usize>,
    pub skin: Option<usize>,
    pub translation: Option<[f32; 3]>,
    pub rotation: Option<[f32; 4]>,
    pub scale: Option<[f32; 3]>,
    pub matrix: Option<[f32; 16]>,
    pub weights: Option<Vec<f32>>,
    pub extensions: Extensions,
}

/// A glTF mesh.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
#[allow(missing_docs)]
pub struct Mesh {
    pub name: Option<String>,
    pub primitives: Vec<Primitive>,
    pub weights: Option<Vec<f32>>,
    pub extras: Value,
}

/// One drawable part of a mesh. Attribute values are accessor indices.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
#[allow(missing_docs)]
pub struct Primitive {
    pub attributes: std::collections::BTreeMap<String, usize>,
    pub indices: Option<usize>,
    pub material: Option<usize>,
    pub mode: Option<u32>,
    pub targets: Vec<std::collections::BTreeMap<String, usize>>,
    pub extensions: Extensions,
    pub extras: Value,
}

/// A glTF skin.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct Skin {
    /// Node indices. In a damaged file, one may be out of range.
    pub joints: Vec<usize>,
    pub inverse_bind_matrices: Option<usize>,
    pub skeleton: Option<usize>,
}

/// A glTF material, before VRM data is applied. See [`crate::Material`].
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct Material {
    pub name: Option<String>,
    pub pbr_metallic_roughness: Pbr,
    pub normal_texture: Option<TextureInfo>,
    pub occlusion_texture: Option<TextureInfo>,
    pub emissive_texture: Option<TextureInfo>,
    pub emissive_factor: Option<[f32; 3]>,
    pub alpha_mode: Option<String>,
    pub alpha_cutoff: Option<f32>,
    pub double_sided: bool,
    pub extensions: Extensions,
}

/// Metallic-roughness parameters.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct Pbr {
    pub base_color_factor: Option<[f32; 4]>,
    pub base_color_texture: Option<TextureInfo>,
    pub metallic_factor: Option<f32>,
    pub roughness_factor: Option<f32>,
    pub metallic_roughness_texture: Option<TextureInfo>,
}

/// A reference to a texture.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct TextureInfo {
    pub index: usize,
    pub tex_coord: u32,
    /// `scale` of normal textures and of MToon's shading shift texture.
    pub scale: Option<f32>,
    /// `strength` of occlusion textures.
    pub strength: Option<f32>,
    pub extensions: Extensions,
}

/// A glTF texture.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
#[allow(missing_docs)]
pub struct Texture {
    pub source: Option<usize>,
    pub sampler: Option<usize>,
    pub extensions: Extensions,
}

/// A glTF image.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct Image {
    pub name: Option<String>,
    pub uri: Option<String>,
    pub mime_type: Option<String>,
    pub buffer_view: Option<usize>,
}

/// A glTF texture sampler. Values are the OpenGL constants glTF uses.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct Sampler {
    pub mag_filter: Option<u32>,
    pub min_filter: Option<u32>,
    pub wrap_s: Option<u32>,
    pub wrap_t: Option<u32>,
}

/// A typed view into a buffer.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct Accessor {
    pub buffer_view: Option<usize>,
    pub byte_offset: usize,
    pub component_type: u32,
    pub count: usize,
    #[serde(rename = "type")]
    pub kind: String,
    pub normalized: bool,
    pub sparse: Option<Sparse>,
}

/// Sparse accessor data.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
#[allow(missing_docs)]
pub struct Sparse {
    pub count: usize,
    pub indices: SparsePart,
    pub values: SparsePart,
}

/// One half of a sparse accessor.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct SparsePart {
    pub buffer_view: usize,
    pub byte_offset: usize,
    pub component_type: u32,
}

/// A byte range of a buffer.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct BufferView {
    pub buffer: usize,
    pub byte_offset: usize,
    pub byte_length: usize,
    pub byte_stride: Option<usize>,
    pub extensions: Extensions,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Buffer {
    uri: Option<String>,
}

/// A glTF animation.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
#[allow(missing_docs)]
pub struct Animation {
    pub name: Option<String>,
    pub channels: Vec<Channel>,
    pub samplers: Vec<AnimationSampler>,
    pub extras: Value,
}

/// Connects an animation sampler to a node property.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
#[allow(missing_docs)]
pub struct Channel {
    pub sampler: usize,
    pub target: ChannelTarget,
}

/// The node property a channel animates.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
#[allow(missing_docs)]
pub struct ChannelTarget {
    pub node: Option<usize>,
    pub path: String,
}

/// Keyframe times and values, as accessor indices.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
#[allow(missing_docs)]
pub struct AnimationSampler {
    pub input: usize,
    pub output: usize,
    pub interpolation: Option<String>,
}

pub(crate) fn component_size(component_type: u32) -> Option<usize> {
    match component_type {
        5120 | 5121 => Some(1),
        5122 | 5123 => Some(2),
        5125 | 5126 => Some(4),
        _ => None,
    }
}

pub(crate) fn component_count(kind: &str) -> Option<usize> {
    Some(match kind {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" | "MAT2" => 4,
        "MAT3" => 9,
        "MAT4" => 16,
        _ => return None,
    })
}

fn malformed(what: impl Into<String>) -> Error {
    Error::Malformed(what.into())
}

impl Gltf {
    /// Parses a binary glTF (`.vrm`, `.vrma`, `.glb`) or a self-contained JSON glTF.
    /// This copies the binary data out of `bytes`. [`Gltf::from_vec`] does not.
    pub fn from_slice(bytes: &[u8]) -> Result<Self, Error> {
        let chunks = Chunks::of(bytes)?;
        let (json, warnings) = chunks.parse(&bytes[chunks.json.clone()])?;
        Ok(Self::new(json, warnings, bytes[chunks.bin].to_vec(), &mut |_| None)?.unpack())
    }

    /// Reads a file, and the files next to it that it refers to. A `.gltf` usually
    /// keeps its meshes and images in such files.
    ///
    /// Only files in the same folder or below it are read, so that a file from the
    /// internet cannot reach the rest of the disk.
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self, Error> {
        let path = path.as_ref();
        let read = |path: &Path| {
            std::fs::read(path).map_err(|e| Error::File(path.display().to_string(), e.to_string()))
        };
        let folder = path.parent().unwrap_or(Path::new(""));
        Self::from_vec_with(read(path)?, |name| {
            let name = Path::new(name);
            let inside = name.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
            let file = folder.join(name);
            // A link could still lead out of the folder.
            let inside = inside && file.canonicalize().ok()?.starts_with(folder_or_here(folder).ok()?);
            inside.then(|| std::fs::read(file).ok()).flatten()
        })
    }

    /// Like [`Gltf::from_vec`], for files that refer to other files. `read` gets the
    /// name of each, relative to this file, and returns what is in it.
    pub fn from_vec_with(
        mut bytes: Vec<u8>,
        mut read: impl FnMut(&str) -> Option<Vec<u8>>,
    ) -> Result<Self, Error> {
        let chunks = Chunks::of(&bytes)?;
        let (json, warnings) = chunks.parse(&bytes[chunks.json.clone()])?;
        bytes.truncate(chunks.bin.end);
        bytes.drain(..chunks.bin.start);
        Ok(Self::new(json, warnings, bytes, &mut read)?.unpack())
    }

    /// Like [`Gltf::from_slice`], but keeps your buffer instead of copying it,
    /// so that a large file is in memory only once.
    pub fn from_vec(bytes: Vec<u8>) -> Result<Self, Error> {
        Self::from_vec_with(bytes, |_| None)
    }

    /// Reads a file that is somewhere else and leaves its meshes and images there. Whatever needs
    /// them later gets just that part, so little of a large file is in memory at any time. It takes
    /// longer than [`Gltf::from_vec`] if reading is slow, as some parts are read more than once.
    ///
    /// `size` is that of the file. `read` gets a position in the file, and fills the slice with what
    /// is there.
    pub fn from_parts(
        size: usize,
        read: impl Fn(usize, &mut [u8]) + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        let four_at = |at| {
            let mut bytes = [0; 4];
            read(at, &mut bytes);
            bytes
        };
        let chunks = Chunks::find(size, four_at)?;
        let mut json = vec![0; chunks.json.len()];
        read(chunks.json.start, &mut json);
        let (json, warnings) = chunks.parse(&json)?;
        let is_outside = json.buffers.first().is_some_and(|buffer| buffer.uri.is_none());
        let outside = is_outside.then(|| Outside { place: chunks.bin, read: Arc::new(read) });
        Ok(Self { outside, ..Self::new(json, warnings, Vec::new(), &mut |_| None)? }.unpack())
    }

    fn new(
        mut json: Root,
        mut warnings: Vec<String>,
        bin: Vec<u8>,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> Result<Self, Error> {
        let mut read = |uri: &str| read(&percent_decode(uri));
        let mut bin = Some(bin);
        let mut buffers = Vec::with_capacity(json.buffers.len());
        for (i, buffer) in json.buffers.iter().enumerate() {
            buffers.push(match &buffer.uri {
                None if i == 0 => bin.take().unwrap_or_default(),
                None => Vec::new(),
                Some(uri) if uri.starts_with("data:") => decode_data_uri(uri)?,
                Some(uri) => read(uri).ok_or_else(|| external(uri))?,
            });
        }
        for texture in &mut json.textures {
            // Files list WebP and KTX2 images apart, so that old programs can use another one.
            for name in ["EXT_texture_webp", "KHR_texture_basisu"] {
                let other = texture.extensions.get(name).and_then(|e| e["source"].as_u64());
                texture.source = texture.source.or(other.and_then(|i| usize::try_from(i).ok()));
            }
        }
        let mut images = HashMap::new();
        for (i, image) in json.images.iter().enumerate().filter(|(_, image)| image.buffer_view.is_none()) {
            let Some(uri) = image.uri.as_deref().filter(|uri| !uri.starts_with("data:")) else { continue };
            match read(uri) {
                Some(bytes) => drop(images.insert(i, bytes)),
                None => warnings.push(external(uri).to_string()),
            }
        }
        Ok(Self { json, warnings, buffers, images, outside: None })
    }

    /// Unpacks the meshes, if this build can.
    #[cfg_attr(not(any(feature = "draco", feature = "meshopt")), allow(unused_mut))]
    fn unpack(mut self) -> Self {
        #[cfg(any(feature = "draco", feature = "meshopt"))]
        crate::packed::unpack_in(&mut self);
        self
    }

    /// Adds a buffer and returns its number.
    #[cfg(any(feature = "draco", feature = "meshopt"))]
    pub(crate) fn add_buffer(&mut self, bytes: Vec<u8>) -> usize {
        self.buffers.push(bytes);
        self.buffers.len() - 1
    }

    /// The JSON as it is in the file, except for damage that would stop [`Gltf`] from reading it.
    #[cfg(any(feature = "draco", feature = "meshopt"))]
    pub(crate) fn raw_json(file: &[u8]) -> Result<Value, Error> {
        let json = &file[Chunks::of(file)?.json];
        let json = json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json);
        let mut json: Value = serde_json::from_str(&String::from_utf8_lossy(json))?;
        if Root::deserialize(&json).is_err() {
            repair(&mut json);
        }
        Ok(json)
    }

    /// The bytes of a buffer view.
    pub fn buffer_view(&self, index: usize) -> Result<Cow<'_, [u8]>, Error> {
        let (buffer, range) = self.view(index)?;
        Ok(self.bytes(buffer, range))
    }

    /// The buffer of a buffer view, and which part of it exists.
    fn view(&self, index: usize) -> Result<(usize, Range<usize>), Error> {
        let view = self.json.buffer_views.get(index);
        let view = view.ok_or_else(|| malformed(format!("buffer view {index} does not exist")))?;
        self.range(view.buffer, view.byte_offset, view.byte_length)
            .map(|range| (view.buffer, range))
            .ok_or_else(|| malformed(format!("buffer view {index} is out of range")))
    }

    /// A part of a buffer, if all of it exists.
    fn range(&self, buffer: usize, start: usize, length: usize) -> Option<Range<usize>> {
        let size = match &self.outside {
            Some(outside) if buffer == 0 => outside.place.len(),
            _ => self.buffers.get(buffer)?.len(),
        };
        start.checked_add(length).filter(|end| *end <= size).map(|end| start..end)
    }

    /// The bytes of a part of a buffer.
    #[cfg(feature = "meshopt")]
    pub(crate) fn part(&self, buffer: usize, start: usize, length: usize) -> Option<Cow<'_, [u8]>> {
        Some(self.bytes(buffer, self.range(buffer, start, length)?))
    }

    /// A part of a buffer that exists.
    fn bytes(&self, buffer: usize, range: Range<usize>) -> Cow<'_, [u8]> {
        match &self.outside {
            Some(outside) if buffer == 0 => {
                let mut bytes = vec![0; range.len()];
                (outside.read)(outside.place.start + range.start, &mut bytes);
                bytes.into()
            }
            _ => self.buffers[buffer][range].into(),
        }
    }

    /// Where the bytes of an image are in the file, if [`Gltf::from_parts`] left them there.
    pub fn image_place(&self, index: usize) -> Option<Range<usize>> {
        let outside = self.outside.as_ref()?;
        let (buffer, range) = self.view(self.json.images.get(index)?.buffer_view?).ok()?;
        (buffer == 0).then(|| outside.place.start + range.start..outside.place.start + range.end)
    }

    /// The size of an image file in bytes, without reading it.
    pub fn image_size(&self, index: usize) -> Option<usize> {
        match self.json.images.get(index)?.buffer_view {
            Some(view) => Some(self.view(view).ok()?.1.len()),
            None => Some(self.image_bytes(index).ok()?.len()),
        }
    }

    /// The encoded bytes (usually PNG or JPEG) of an image.
    pub fn image_bytes(&self, index: usize) -> Result<Cow<'_, [u8]>, Error> {
        let image = self.json.images.get(index);
        let image = image.ok_or_else(|| malformed(format!("image {index} does not exist")))?;
        match (image.buffer_view, &image.uri) {
            (Some(view), _) => self.buffer_view(view),
            (None, Some(uri)) => match self.images.get(&index) {
                Some(bytes) => Ok(bytes.into()),
                None => Ok(decode_data_uri(uri)?.into()),
            },
            (None, None) => Err(malformed(format!("image {index} has no data"))),
        }
    }

    /// Reads an accessor as floats, applying normalization and sparse data.
    /// The result is flat: a `VEC3` accessor gives three floats per element.
    pub fn read_f32(&self, index: usize) -> Result<Vec<f32>, Error> {
        self.read(index, |bytes, component_type, normalized| {
            let int = |value: f32, max: f32| match normalized {
                true => (value / max).max(-1.0),
                false => value,
            };
            match component_type {
                5120 => int(bytes[0] as i8 as f32, 127.0),
                5121 => int(bytes[0] as f32, 255.0),
                5122 => int(i16::from_le_bytes([bytes[0], bytes[1]]) as f32, 32767.0),
                5123 => int(u16::from_le_bytes([bytes[0], bytes[1]]) as f32, 65535.0),
                5125 => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f32,
                _ => f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            }
        })
    }

    /// How many animation keys the file may hold. Files in which each key is stored have fewer.
    /// Without this, a small file could fill all memory by using the same keys again and again.
    pub(crate) fn most_keys(&self) -> usize {
        self.binary_size().max(1 << 22)
    }

    /// Bytes of binary data in the file. A mesh that needs far more memory than this uses the same
    /// data again and again.
    pub fn binary_size(&self) -> usize {
        let outside = self.outside.as_ref().map_or(0, |outside| outside.place.len());
        self.buffers.iter().map(Vec::len).sum::<usize>() + outside
    }

    /// How many elements of an accessor are in the file. Damaged files may promise more.
    pub fn stored(&self, accessor: usize) -> usize {
        let stored = |accessor: &Accessor| {
            let view = accessor.buffer_view?;
            let packed = component_size(accessor.component_type)? * component_count(&accessor.kind)?;
            let stride = self.json.buffer_views.get(view)?.byte_stride.filter(|s| *s > 0).unwrap_or(packed);
            Some(accessor.count.min(self.view(view).ok()?.1.len() / stride + 1))
        };
        self.json.accessors.get(accessor).and_then(stored).unwrap_or(0)
    }

    /// What this build lacks to unpack the meshes, if anything.
    pub(crate) fn packing(&self) -> Option<String> {
        const PACKED: [(&str, &str, &str, bool); 3] = [
            ("KHR_draco_mesh_compression", "Draco mesh compression", "draco", cfg!(feature = "draco")),
            ("KHR_meshopt_compression", "meshopt compression", "meshopt", cfg!(feature = "meshopt")),
            ("EXT_meshopt_compression", "meshopt compression", "meshopt", cfg!(feature = "meshopt")),
        ];
        // Some files also hold the meshes as usual, for programs like this one.
        let is_there = |accessor: &usize| {
            self.json.accessors.get(*accessor).is_some_and(|accessor| accessor.buffer_view.is_some())
        };
        let used = |name: &str| {
            let mut primitives = self.json.meshes.iter().flat_map(|m| &m.primitives);
            primitives.any(|p| p.extensions.contains_key(name) && !p.attributes.values().any(is_there))
                || (0..self.json.buffer_views.len())
                    .any(|i| self.json.buffer_views[i].extensions.contains_key(name) && self.view(i).is_err())
        };
        let (_, name, feature, _) =
            PACKED.into_iter().find(|(extension, .., known)| !known && used(extension))?;
        Some(format!("{name} (the feature `{feature}` of oxivrm)"))
    }

    /// Reads an unsigned integer accessor, such as mesh or joint indices.
    pub fn read_u32(&self, index: usize) -> Result<Vec<u32>, Error> {
        self.read(index, |bytes, component_type, _| match component_type {
            5120 | 5121 => bytes[0] as u32,
            5122 | 5123 => u16::from_le_bytes([bytes[0], bytes[1]]) as u32,
            5125 => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            _ => f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as u32,
        })
    }

    fn read<T: Copy + Default>(
        &self,
        index: usize,
        decode: impl Fn(&[u8], u32, bool) -> T,
    ) -> Result<Vec<T>, Error> {
        let bad = |what: &str| malformed(format!("accessor {index}: {what}"));
        let accessor = self.json.accessors.get(index).ok_or_else(|| bad("does not exist"))?;
        let ty = accessor.component_type;
        let size = component_size(ty).ok_or_else(|| bad("unknown component type"))?;
        let width = component_count(&accessor.kind).ok_or_else(|| bad("unknown type"))?;
        // An accessor without data is all zeros. Cap it, so a tiny file cannot ask for terabytes.
        if accessor.buffer_view.is_none() && accessor.count > (1 << 24) / width.max(1) {
            return Err(bad("too many elements without data"));
        }
        let mut out = Vec::new();
        let parts = |element: &[u8]| -> [T; 16] {
            let mut parts = [T::default(); 16];
            for (part, bytes) in parts.iter_mut().zip(element.chunks_exact(size).take(width)) {
                *part = decode(bytes, ty, accessor.normalized);
            }
            parts
        };
        if let Some(view) = accessor.buffer_view {
            let (buffer, range) = self.view(view)?;
            let stride = self.json.buffer_views[view].byte_stride.filter(|s| *s > 0);
            let stride = stride.unwrap_or(size * width);
            // Not the whole view, as many accessors may share it.
            let start = accessor.byte_offset.min(range.len());
            let last = accessor.count.saturating_sub(1).saturating_mul(stride);
            let needed = last.saturating_add(size * width).min(range.len() - start);
            let data = self.bytes(buffer, range.start + start..range.start + start + needed);
            // Reserve only what the data can hold, whatever `count` claims.
            out.reserve_exact(accessor.count.min(data.len() / stride + 1) * width);
            let packed = accessor.count.checked_mul(stride).filter(|_| stride == size * width);
            let packed = packed.and_then(|len| data.get(..len));
            if let Some(packed) = packed {
                // The usual case, and much faster.
                out.extend(packed.chunks_exact(size).map(|b| decode(b, ty, accessor.normalized)));
            }
            for i in out.len() / width..accessor.count {
                let start = i.checked_mul(stride);
                let element = start.and_then(|s| data.get(s..s.checked_add(size * width)?));
                let element = element.ok_or_else(|| bad("runs past its buffer view"))?;
                out.extend_from_slice(&parts(element)[..width]);
            }
        } else {
            out.resize(accessor.count * width, T::default());
        }
        if let Some(sparse) = &accessor.sparse {
            let index_size = component_size(sparse.indices.component_type)
                .ok_or_else(|| bad("unknown sparse index type"))?;
            let indices = self.buffer_view(sparse.indices.buffer_view)?;
            let indices = indices.get(sparse.indices.byte_offset..).unwrap_or_default();
            let values = self.buffer_view(sparse.values.buffer_view)?;
            let values = values.get(sparse.values.byte_offset..).unwrap_or_default();
            let pairs = indices.chunks_exact(index_size).zip(values.chunks_exact(size * width));
            for (at, value) in pairs.take(sparse.count) {
                let at = at.iter().rev().fold(0usize, |sum, byte| sum << 8 | *byte as usize);
                let slot = at.checked_mul(width).and_then(|s| out.get_mut(s..s.checked_add(width)?));
                slot.ok_or_else(|| bad("sparse index out of range"))?.copy_from_slice(&parts(value)[..width]);
            }
        }
        Ok(out)
    }
}

/// Where the parts of a file are.
struct Chunks {
    json: Range<usize>,
    bin: Range<usize>,
    /// Whether the file ends too early.
    cut: bool,
}

impl Chunks {
    fn of(bytes: &[u8]) -> Result<Self, Error> {
        Self::find(bytes.len(), |at| bytes[at..at + 4].try_into().unwrap_or_default())
    }

    /// `four_at` returns the four bytes at a position in the file, whose size is `size`.
    fn find(size: usize, four_at: impl Fn(usize) -> [u8; 4]) -> Result<Self, Error> {
        if size < 4 || four_at(0) != *b"glTF" {
            return Ok(Self { json: 0..size, bin: 0..0, cut: false });
        }
        let u32_at = |at: usize| -> Option<usize> {
            (at.checked_add(4)? <= size).then(|| u32::from_le_bytes(four_at(at)) as usize)
        };
        match u32_at(4) {
            Some(2) => {}
            Some(v) => return Err(malformed(format!("GLB container version {v}, expected 2"))),
            None => return Err(malformed("GLB header is cut off")),
        }
        let (mut at, mut json, mut bin, mut cut) = (12, None, None, false);
        while let (Some(len), Some(kind)) = (u32_at(at), u32_at(at + 4)) {
            let start = at + 8;
            let end = start.saturating_add(len);
            // An unfinished download still shows whatever arrived, but not without its JSON.
            if end > size && kind == 0x4E4F_534A {
                return Err(malformed("GLB JSON chunk runs past the end of the file"));
            }
            cut |= end > size;
            let end = end.min(size);
            match kind {
                0x4E4F_534A if json.is_none() => json = Some(start..end),
                0x004E_4942 if bin.is_none() => bin = Some(start..end),
                _ => {}
            }
            at = end;
        }
        let json = json.ok_or_else(|| malformed("GLB has no JSON chunk"))?;
        Ok(Self { json, bin: bin.unwrap_or(0..0), cut })
    }

    fn parse(&self, json: &[u8]) -> Result<(Root, Vec<String>), Error> {
        let mut warnings = Vec::new();
        if self.cut {
            warnings.push("the file is cut off, so some meshes or images may be missing".to_owned());
        }
        let json = json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json);
        let text = String::from_utf8_lossy(json);
        if matches!(text, std::borrow::Cow::Owned(_)) {
            warnings.push("the file has text that is not UTF-8".to_owned());
        }
        // Most files fit the types as they are. Only repair those that do not.
        let json: Root = match serde_json::from_str(&text) {
            Ok(json) => json,
            Err(_) => {
                let mut json: Value = serde_json::from_str(&text)?;
                repair(&mut json);
                warnings.push("the file has empty or invalid glTF values, which were ignored".to_owned());
                // Reading the value itself would build all of the types above into programs twice.
                serde_json::from_str(&json.to_string())?
            }
        };
        Ok((json, warnings))
    }
}

/// Makes damaged glTF JSON fit the types above. Exporters write `null` or -1
/// for "none", and whole numbers as `3.0`. VRM extensions are left alone, as
/// their loader checks each value.
fn repair(json: &mut Value) {
    // A joint keeps its place, as vertices count on it. No file has this many nodes.
    let missing = || Value::from(u32::MAX);
    match json {
        Value::Object(object) => {
            object.retain(|key, value| {
                let is_count = !matches!(
                    key.as_str(),
                    "translation" | "rotation" | "scale" | "matrix" | "weights" | "extras" | "extensions"
                );
                if is_count && !value.is_object() {
                    whole(value);
                }
                let texture = key.ends_with("Texture") && value["index"].as_f64().is_none_or(|i| i < 0.0);
                let index = matches!(
                    key.as_str(),
                    "mesh"
                        | "skin"
                        | "skeleton"
                        | "source"
                        | "sampler"
                        | "material"
                        | "indices"
                        | "bufferView"
                        | "inverseBindMatrices"
                        | "byteStride"
                        | "node"
                );
                !(value.is_null() || texture || index && value.as_f64().is_some_and(|i| i < 0.0))
            });
            for (key, value) in object {
                match (key.as_str(), &mut *value) {
                    ("extensions" | "extras", _) => {}
                    ("attributes", Value::Object(map)) => {
                        map.values_mut().for_each(whole);
                        map.retain(|_, v| v.as_u64().is_some());
                    }
                    ("children", Value::Array(list)) => list.retain(|v| v.as_u64().is_some()),
                    ("joints", Value::Array(list)) => {
                        list.iter_mut().filter(|v| v.as_u64().is_none()).for_each(|v| *v = missing());
                    }
                    _ => repair(value),
                }
            }
        }
        Value::Array(list) => list.iter_mut().for_each(repair),
        _ => {}
    }
}

/// Turns `3.0` into `3`, also inside a list.
fn whole(value: &mut Value) {
    match value {
        Value::Array(list) => list.iter_mut().filter(|v| v.is_f64()).for_each(whole),
        Value::Number(n) if n.is_f64() => {
            if let Some(i) = n.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9e15) {
                *value = Value::from(i as i64);
            }
        }
        _ => {}
    }
}

fn external(uri: &str) -> Error {
    Error::ExternalFile(uri.chars().take(100).collect())
}

/// The folder in full, where an empty path means the current one.
fn folder_or_here(folder: &Path) -> std::io::Result<PathBuf> {
    if folder.as_os_str().is_empty() { Path::new(".").canonicalize() } else { folder.canonicalize() }
}

/// Turns `my%20room.png` into `my room.png`.
fn percent_decode(uri: &str) -> String {
    let (mut out, mut rest) = (Vec::new(), uri.as_bytes());
    while let Some((&first, after)) = rest.split_first() {
        let hex = after.get(..2).filter(|h| first == b'%' && h.iter().all(u8::is_ascii_hexdigit));
        let code = hex.and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(code.unwrap_or(first));
        rest = if code.is_some() { &after[2..] } else { after };
    }
    String::from_utf8(out).unwrap_or_else(|_| uri.to_owned())
}

fn decode_data_uri(uri: &str) -> Result<Vec<u8>, Error> {
    let data = uri.strip_prefix("data:").and_then(|rest| rest.split_once(";base64,"));
    let (_, data) = data.ok_or_else(|| external(uri))?;
    let decoded = base64::engine::general_purpose::STANDARD.decode(data);
    decoded.map_err(|e| malformed(format!("bad base64 data: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gltf(json: Value, bin: Vec<u8>) -> Gltf {
        Gltf { json: serde_json::from_value(json).unwrap(), buffers: vec![bin], ..Gltf::default() }
    }

    #[test]
    fn reads_strided_normalized_and_sparse_data() {
        let g = gltf(
            serde_json::json!({
                "bufferViews": [
                    {"buffer": 0, "byteLength": 8, "byteStride": 4},
                    {"buffer": 0, "byteOffset": 8, "byteLength": 1},
                    {"buffer": 0, "byteOffset": 9, "byteLength": 2}
                ],
                "accessors": [
                    {"bufferView": 0, "componentType": 5121, "normalized": true, "count": 2, "type": "VEC2"},
                    {"componentType": 5121, "count": 3, "type": "VEC2",
                     "sparse": {"count": 1, "indices": {"bufferView": 1, "componentType": 5121},
                                "values": {"bufferView": 2}}}
                ]
            }),
            vec![255, 0, 9, 9, 0, 255, 9, 9, 2, 7, 8],
        );
        assert_eq!(g.read_f32(0).unwrap(), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(g.read_u32(1).unwrap(), [0, 0, 0, 0, 7, 8]);
    }

    #[test]
    fn bad_ranges_are_errors() {
        let g = gltf(
            serde_json::json!({
                "bufferViews": [{"buffer": 0, "byteLength": 4}, {"buffer": 0, "byteOffset": usize::MAX, "byteLength": 4}],
                "accessors": [
                    {"bufferView": 0, "componentType": 5126, "count": 2, "type": "SCALAR"},
                    {"bufferView": 1, "componentType": 5126, "count": 1, "type": "SCALAR"},
                    {"componentType": 5126, "count": u32::MAX, "type": "MAT4"}
                ]
            }),
            vec![0; 4],
        );
        for i in 0..4 {
            assert!(g.read_f32(i).is_err(), "accessor {i}");
        }
        assert!(Gltf::from_slice(b"glTF").is_err());
        assert!(Gltf::from_slice(b"").is_err());
    }

    fn glb(json: &[u8], bin: &[u8], claimed: u32) -> Vec<u8> {
        let mut file = b"glTF\x02\0\0\0\0\0\0\0".to_vec();
        file.extend((json.len() as u32).to_le_bytes());
        file.extend(b"JSON");
        file.extend(json);
        file.extend(claimed.to_le_bytes());
        file.extend(b"BIN\0");
        file.extend(bin);
        file
    }

    #[test]
    fn damaged_json_still_loads() {
        let json = r#"{"nodes": [
            {"mesh": -1, "skin": 0.0, "children": [1, -1, null], "extensions": null, "translation": [-1, 2.0, 0]},
            {"mesh": 0.0, "children": null}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0.0, "NORMAL": -1}, "material": -1}]}],
            "skins": [{"joints": [0, -1, 1], "skeleton": -1}],
            "samplers": [{"minFilter": 9987.0}], "textures": [{"source": -1, "sampler": 0}],
            "materials": [{"pbrMetallicRoughness": {"baseColorTexture": {"index": -1}}, "normalTexture": {"index": 0.0}}]}"#;
        let g = Gltf::from_slice(json.as_bytes()).unwrap();
        assert_eq!(g.warnings.len(), 1);
        let [first, second] = &g.json.nodes[..] else { panic!() };
        assert_eq!((first.mesh, first.skin, &first.children[..]), (None, Some(0), &[1][..]));
        assert_eq!(first.translation, Some([-1.0, 2.0, 0.0]));
        assert_eq!((second.mesh, second.children.len()), (Some(0), 0));
        assert_eq!(g.json.meshes[0].primitives[0].attributes.len(), 1);
        assert_eq!(g.json.meshes[0].primitives[0].attributes["POSITION"], 0);
        assert_eq!(g.json.meshes[0].primitives[0].material, None);
        assert_eq!(g.json.skins[0].joints, [0, u32::MAX as usize, 1]);
        assert_eq!(g.json.skins[0].skeleton, None);
        assert_eq!(g.json.samplers[0].min_filter, Some(9987));
        assert_eq!(g.json.textures[0].source, None);
        assert!(g.json.materials[0].pbr_metallic_roughness.base_color_texture.is_none());
        assert_eq!(g.json.materials[0].normal_texture.as_ref().unwrap().index, 0);
    }

    #[test]
    fn odd_encodings_and_cut_off_files_still_load() {
        let g = Gltf::from_slice(b"\xEF\xBB\xBF{\"nodes\": [{\"name\": \"a\"}]}").unwrap();
        assert_eq!((g.json.nodes.len(), g.warnings.len()), (1, 0));
        let g = Gltf::from_slice(b"{\"nodes\": [{\"name\": \"\xFF\"}]}").unwrap();
        assert_eq!((g.json.nodes[0].name.as_deref(), g.warnings.len()), (Some("\u{FFFD}"), 1));

        let json = br#"{"buffers": [{}], "bufferViews": [{"buffer": 0, "byteLength": 4}, {"buffer": 0, "byteOffset": 4, "byteLength": 4}]}"#;
        let g = Gltf::from_slice(&glb(json, &[1, 2, 3, 4], 8)).unwrap();
        assert_eq!(g.buffer_view(0).unwrap()[..], [1, 2, 3, 4]);
        assert!(g.buffer_view(1).is_err());
        assert_eq!(g.warnings.len(), 1);
    }

    #[test]
    fn files_next_to_a_gltf_are_read_but_none_outside_its_folder() {
        let folder = std::env::temp_dir().join(format!("oxivrm-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("room/my textures")).unwrap();
        std::fs::write(folder.join("secret.png"), [9]).unwrap();
        std::fs::write(folder.join("room/a.bin"), [1, 2, 3]).unwrap();
        std::fs::write(folder.join("room/my textures/b.png"), [4, 5]).unwrap();
        let json = br#"{"buffers": [{"uri": "a.bin"}], "bufferViews": [{"buffer": 0, "byteLength": 3}],
            "images": [{"uri": "my%20textures/b.png"}, {"uri": "../secret.png"}],
            "textures": [{"extensions": {"EXT_texture_webp": {"source": 0}}}]}"#;
        std::fs::write(folder.join("room/scene.gltf"), json).unwrap();
        let g = Gltf::from_path(folder.join("room/scene.gltf"));
        let missing = Gltf::from_path(folder.join("room/none.gltf"));
        std::fs::remove_dir_all(&folder).unwrap();
        let g = g.unwrap();
        assert_eq!(g.buffer_view(0).unwrap()[..], [1, 2, 3]);
        assert_eq!(g.image_bytes(0).unwrap()[..], [4, 5]);
        assert!(g.image_bytes(1).is_err());
        assert_eq!((g.warnings.len(), g.json.textures[0].source), (1, Some(0)));
        assert!(matches!(missing, Err(Error::File(..))));
        assert!(matches!(Gltf::from_slice(json), Err(Error::ExternalFile(_))));
    }

    #[test]
    fn a_kept_buffer_reads_the_same() {
        let json = br#"{"buffers": [{}], "bufferViews": [{"buffer": 0, "byteOffset": 1, "byteLength": 3}]}"#;
        let mut file = glb(json, &[1, 2, 3, 4], 4);
        file.extend(*b"\x01\0\0\0MORE\x09");
        for g in [Gltf::from_slice(&file), Gltf::from_vec(file.clone())] {
            let g = g.unwrap();
            assert_eq!((&g.buffer_view(0).unwrap()[..], g.buffers[0].len()), (&[2, 3, 4][..], 4));
        }
        assert!(Gltf::from_vec(json.to_vec()).unwrap().buffer_view(0).is_err());
        assert!(Gltf::from_vec(Vec::new()).is_err());
    }

    #[test]
    fn a_file_can_stay_elsewhere() {
        let json = br#"{"buffers": [{}], "bufferViews": [
                {"buffer": 0, "byteOffset": 2, "byteLength": 2},
                {"buffer": 0, "byteOffset": 4, "byteLength": 6, "byteStride": 3},
                {"buffer": 0, "byteOffset": 9, "byteLength": 2}],
            "accessors": [
                {"bufferView": 1, "byteOffset": 1, "componentType": 5121, "count": 2, "type": "SCALAR"},
                {"bufferView": 1, "byteOffset": 1, "componentType": 5121, "count": 3, "type": "SCALAR"},
                {"bufferView": 0, "componentType": 5121, "count": 9, "type": "SCALAR"}],
            "images": [{"bufferView": 0}, {"bufferView": 2}, {"uri": "data:;base64,AQI="}]}"#;
        let file = glb(json, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 10);
        let (size, all) = (file.len(), Gltf::from_slice(&file).unwrap());
        let copy = file.clone();
        let read = move |at: usize, part: &mut [u8]| part.copy_from_slice(&copy[at..at + part.len()]);
        let parts = Gltf::from_parts(size, read).unwrap();
        assert!(parts.buffers[0].is_empty());
        for gltf in [&all, &parts] {
            assert_eq!(gltf.binary_size(), 10);
            assert_eq!(gltf.read_u32(0).unwrap(), [6, 9]);
            assert!(gltf.read_u32(1).is_err() && gltf.read_u32(2).is_err());
            assert_eq!([0, 1, 2, 3].map(|i| gltf.stored(i)), [2, 3, 3, 0]);
            assert_eq!(gltf.image_bytes(0).unwrap()[..], [3, 4]);
            assert_eq!([0, 1, 2, 3].map(|i| gltf.image_size(i)), [Some(2), None, Some(2), None]);
            assert!(gltf.image_bytes(1).is_err());
        }
        assert_eq!(file[parts.image_place(0).unwrap()], [3, 4]);
        assert!([1, 2, 3].iter().all(|i| parts.image_place(*i).is_none()));
        assert!(all.image_place(0).is_none());
    }
}
