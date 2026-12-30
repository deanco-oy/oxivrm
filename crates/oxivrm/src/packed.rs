//! Unpacks meshes when a file is read, so that everything after it sees an ordinary one.

use std::collections::HashMap;

use serde_json::{Map, Value};

#[cfg(feature = "draco")]
use crate::gltf::{Accessor, BufferView};
use crate::{Error, Gltf};

/// All that one file may unpack to, in bytes. Real avatars need a tiny part of it, and without a
/// limit a small file could fill all memory.
const MOST: usize = 1 << 29;

const DRACO: &str = "KHR_draco_mesh_compression";
const MESHOPT: [&str; 2] = ["KHR_meshopt_compression", "EXT_meshopt_compression"];

/// What all warnings about damage say.
const PROBLEM: &str = "cannot be unpacked with";

/// Unpacks what this build can. What is damaged stays as it is, with a warning.
pub(crate) fn unpack_in(gltf: &mut Gltf) {
    let mut left = MOST;
    #[cfg(feature = "meshopt")]
    unpack_views(gltf, &mut left);
    // Its data could be in such a view.
    #[cfg(feature = "draco")]
    unpack_primitives(gltf, &mut left);
}

#[cfg(feature = "meshopt")]
fn unpack_views(gltf: &mut Gltf, left: &mut usize) {
    for i in 0..gltf.json.buffer_views.len() {
        let extensions = &gltf.json.buffer_views[i].extensions;
        let Some(packed) = MESHOPT.iter().find_map(|name| extensions.get(*name)) else { continue };
        let number = |key: &str| packed[key].as_u64().and_then(|n| usize::try_from(n).ok());
        let work = || {
            let place =
                number("buffer").zip(number("byteLength")).zip(number("count").zip(number("byteStride")));
            let ((buffer, length), (count, stride)) = place.ok_or("its description is incomplete")?;
            let size = count.checked_mul(stride).filter(|size| size <= left).ok_or("it is too large")?;
            let start = number("byteOffset").unwrap_or(0);
            let data = gltf.part(buffer, start, length).ok_or("its data is not in the file")?;
            let text = |key: &str, usual| packed[key].as_str().unwrap_or(usual);
            let (mode, filter) = (text("mode", ""), text("filter", "NONE"));
            let packing = crate::meshopt::Packing { mode, filter, count, stride };
            Ok::<_, &str>((size, crate::meshopt::unpack(&data, packing)?))
        };
        match work() {
            Ok((size, data)) => {
                *left -= size;
                let length = data.len();
                let buffer = gltf.add_buffer(data);
                let view = &mut gltf.json.buffer_views[i];
                MESHOPT.iter().for_each(|name| drop(view.extensions.remove(*name)));
                (view.buffer, view.byte_offset, view.byte_length) = (buffer, 0, length);
            }
            Err(problem) => {
                gltf.warnings.push(format!("buffer view {i} {PROBLEM} meshopt: {problem}"));
            }
        }
    }
}

#[cfg(feature = "draco")]
fn unpack_primitives(gltf: &mut Gltf, left: &mut usize) {
    // Several primitives can show the same mesh.
    let mut done = std::collections::HashSet::new();
    let mut used = std::collections::HashSet::new();
    for mesh in 0..gltf.json.meshes.len() {
        for part in 0..gltf.json.meshes[mesh].primitives.len() {
            let primitive = &gltf.json.meshes[mesh].primitives[part];
            let Some(packed) = primitive.extensions.get(DRACO).cloned() else { continue };
            let wanted: Vec<_> = primitive
                .attributes
                .iter()
                .filter_map(|(name, accessor)| Some((*accessor, packed["attributes"][name].as_u64()?)))
                .collect();
            let view = packed["bufferView"].as_u64().and_then(|view| usize::try_from(view).ok());
            let key = (view, primitive.indices, wanted.clone());
            let result = if done.contains(&key) {
                Ok(None)
            } else {
                unpack_primitive(gltf, view, &wanted, left).map(Some)
            };
            match result {
                Ok(unpacked) => {
                    if let Some((indices, attributes)) = unpacked {
                        let place = gltf.json.meshes[mesh].primitives[part].indices;
                        let place = place.unwrap_or(gltf.json.accessors.len());
                        if place == gltf.json.accessors.len() {
                            gltf.json
                                .accessors
                                .push(Accessor { kind: "SCALAR".into(), ..Default::default() });
                        }
                        gltf.json.meshes[mesh].primitives[part].indices = Some(place);
                        let count = indices.len() / 4;
                        store(gltf, place, 5125, count, indices);
                        for (accessor, count, data) in attributes {
                            let kind = gltf.json.accessors[accessor].component_type;
                            store(gltf, accessor, kind, count, data);
                        }
                        done.insert(key);
                    }
                    used.extend(view);
                    let primitive = &mut gltf.json.meshes[mesh].primitives[part];
                    primitive.extensions.remove(DRACO);
                    // Strips become single triangles too.
                    primitive.mode = None;
                }
                Err(problem) => {
                    let name = format!("part {part} of mesh {mesh}");
                    gltf.warnings.push(format!("{name} {PROBLEM} Draco: {problem}"));
                }
            }
        }
    }
    // Nothing reads them again.
    for view in used {
        gltf.json.buffer_views[view].byte_length = 0;
    }
}

#[cfg(feature = "draco")]
type Attributes = Vec<(usize, usize, Vec<u8>)>;

/// The corners of the triangles, and for each accessor how many elements it has and their bytes.
#[cfg(feature = "draco")]
fn unpack_primitive(
    gltf: &Gltf,
    view: Option<usize>,
    wanted: &[(usize, u64)],
    left: &mut usize,
) -> Result<(Vec<u8>, Attributes), String> {
    let data = gltf.buffer_view(view.ok_or("its data is not in the file")?).map_err(|e| e.to_string())?;
    let mut limits = draco_core::DecodeLimits::default();
    (limits.max_points, limits.max_faces) = (1 << 24, 1 << 25);
    limits.max_decoded_bytes = *left as u64;
    let mesh = draco_core::MeshDecoder::new().decode_bytes(&data, limits).map_err(|e| e.to_string())?;
    let mut take = |size: usize| {
        *left = left.checked_sub(size).ok_or("it is too large")?;
        Ok::<_, &str>(())
    };
    let count = mesh.num_points();
    take(mesh.num_faces() * 12)?;
    let mut indices = Vec::with_capacity(mesh.num_faces() * 12);
    for corner in mesh.faces().iter().flatten() {
        if corner.0 as usize >= count {
            return Err("it refers to a corner that does not exist".into());
        }
        indices.extend_from_slice(&corner.0.to_le_bytes());
    }
    let mut attributes = Vec::new();
    for (accessor, id) in wanted {
        let packed = u32::try_from(*id).ok().and_then(|id| mesh.attribute_by_unique_id(id));
        let packed = packed.ok_or("one of its attributes is missing")?;
        let target = gltf.json.accessors.get(*accessor).ok_or("one of its accessors is missing")?;
        if crate::gltf::component_count(&target.kind) != Some(usize::from(packed.num_components())) {
            return Err("one of its attributes has the wrong size".into());
        }
        let size =
            crate::gltf::component_size(target.component_type).ok_or("one of its accessors is damaged")?;
        take(count * usize::from(packed.num_components()) * size)?;
        let bytes = packed.read_packed_bytes(count).map_err(|e| e.to_string())?;
        attributes.push((*accessor, count, convert(bytes, packed, target.component_type)?));
    }
    Ok((indices, attributes))
}

/// Turns the numbers of Draco into those that the accessor promises. They are nearly always the same.
#[cfg(feature = "draco")]
fn convert(bytes: Vec<u8>, from: &draco_core::PointAttribute, to: u32) -> Result<Vec<u8>, String> {
    use draco_core::DataType;
    let kind = from.data_type();
    let same = match kind {
        DataType::Int8 => 5120,
        DataType::Uint8 | DataType::Bool => 5121,
        DataType::Int16 => 5122,
        DataType::Uint16 => 5123,
        DataType::Uint32 => 5125,
        DataType::Float32 => 5126,
        _ => 0,
    };
    if same == to {
        return Ok(bytes);
    }
    fn parts<const N: usize>(bytes: &[u8], read: fn([u8; N]) -> f64) -> Vec<f64> {
        bytes.chunks_exact(N).filter_map(|part| part.try_into().ok()).map(read).collect()
    }
    let (numbers, max) = match kind {
        DataType::Int8 => (parts(&bytes, |b| i8::from_le_bytes(b).into()), 127.0),
        DataType::Uint8 | DataType::Bool => (parts(&bytes, |b| u8::from_le_bytes(b).into()), 255.0),
        DataType::Int16 => (parts(&bytes, |b| i16::from_le_bytes(b).into()), 32767.0),
        DataType::Uint16 => (parts(&bytes, |b| u16::from_le_bytes(b).into()), 65535.0),
        DataType::Int32 => (parts(&bytes, |b| i32::from_le_bytes(b).into()), i32::MAX.into()),
        DataType::Uint32 => (parts(&bytes, |b| u32::from_le_bytes(b).into()), u32::MAX.into()),
        DataType::Float32 => (parts(&bytes, |b| f32::from_le_bytes(b).into()), 1.0),
        DataType::Float64 => (parts(&bytes, f64::from_le_bytes), 1.0),
        _ => return Err("one of its attributes is of an unknown kind".into()),
    };
    let scale = if to == 5126 && from.normalized() { 1.0 / max } else { 1.0 };
    let numbers = numbers.into_iter().map(|number| number * scale);
    Ok(match to {
        5120 => numbers.flat_map(|n| (n as i8).to_le_bytes()).collect(),
        5121 => numbers.flat_map(|n| (n as u8).to_le_bytes()).collect(),
        5122 => numbers.flat_map(|n| (n as i16).to_le_bytes()).collect(),
        5123 => numbers.flat_map(|n| (n as u16).to_le_bytes()).collect(),
        5125 => numbers.flat_map(|n| (n as u32).to_le_bytes()).collect(),
        _ => numbers.flat_map(|n| (n as f32).to_le_bytes()).collect(),
    })
}

/// Gives an accessor data of its own.
#[cfg(feature = "draco")]
fn store(gltf: &mut Gltf, accessor: usize, component_type: u32, count: usize, data: Vec<u8>) {
    let view = BufferView { byte_length: data.len(), buffer: gltf.add_buffer(data), ..Default::default() };
    gltf.json.buffer_views.push(view);
    let view = gltf.json.buffer_views.len() - 1;
    if let Some(accessor) = gltf.json.accessors.get_mut(accessor) {
        (accessor.buffer_view, accessor.byte_offset) = (Some(view), 0);
        (accessor.component_type, accessor.count, accessor.sparse) = (component_type, count, None);
    }
}

/// Unpacks the meshes of a file and writes it as an ordinary `.glb` or `.vrm`, for programs that
/// cannot unpack them. Everything else in the file stays the same. Images in other files stay there.
///
/// Reading a file with [`Gltf`] unpacks it too, so this is only for passing it on. Unlike there, a damaged
/// mesh is an error, as nobody would hear of a warning.
pub fn unpack(file: &[u8]) -> Result<Vec<u8>, Error> {
    let gltf = Gltf::from_slice(file)?;
    if let Some(problem) = gltf.warnings.iter().find(|warning| warning.contains(PROBLEM)) {
        return Err(Error::Malformed(problem.clone()));
    }
    let mut json = Gltf::raw_json(file)?;
    let object = |value: &mut Value| -> Map<String, Value> {
        value.as_object_mut().map(std::mem::take).unwrap_or_default()
    };
    let mut root = object(&mut json);
    let mut accessors = take_list(&mut root, "accessors");
    accessors.resize(gltf.json.accessors.len(), Value::Object(Map::new()));
    for (value, accessor) in accessors.iter_mut().zip(&gltf.json.accessors) {
        let mut map = object(value);
        map.remove("bufferView");
        map.remove("byteOffset");
        if let Some(view) = accessor.buffer_view {
            map.insert("bufferView".into(), view.into());
            map.insert("byteOffset".into(), accessor.byte_offset.into());
        }
        if accessor.sparse.is_none() {
            map.remove("sparse");
        }
        map.insert("componentType".into(), accessor.component_type.into());
        map.insert("count".into(), accessor.count.into());
        map.insert("type".into(), accessor.kind.as_str().into());
        *value = map.into();
    }
    let mut views = take_list(&mut root, "bufferViews");
    views.resize(gltf.json.buffer_views.len(), Value::Object(Map::new()));
    let mut bin = Vec::new();
    // Views can overlap. Those that were not packed keep doing so.
    let mut places = HashMap::new();
    for (i, (value, view)) in views.iter_mut().zip(&gltf.json.buffer_views).enumerate() {
        let mut map = object(value);
        let range = (view.buffer, view.byte_offset, view.byte_length);
        let start = *places.entry(range).or_insert_with(|| {
            bin.resize(bin.len().next_multiple_of(4), 0);
            let start = bin.len();
            if let Ok(bytes) = gltf.buffer_view(i) {
                bin.extend_from_slice(&bytes);
            }
            // No view may be empty.
            bin.resize(bin.len().max(start + 4), 0);
            start
        });
        map.insert("buffer".into(), 0.into());
        map.insert("byteOffset".into(), start.into());
        map.insert("byteLength".into(), view.byte_length.max(1).into());
        clean(&mut map);
        *value = map.into();
    }
    let mut meshes = take_list(&mut root, "meshes");
    for (value, mesh) in meshes.iter_mut().zip(&gltf.json.meshes) {
        let Some(Value::Array(parts)) = value.get_mut("primitives") else { continue };
        for (value, primitive) in parts.iter_mut().zip(&mesh.primitives) {
            let mut map = object(value);
            let was_packed = map.get("extensions").is_some_and(|e| e.get(DRACO).is_some());
            if was_packed && !primitive.extensions.contains_key(DRACO) {
                clean(&mut map);
                map.remove("mode");
                map.extend(primitive.indices.map(|accessor| ("indices".into(), accessor.into())));
            }
            *value = map.into();
        }
    }
    for key in ["extensionsUsed", "extensionsRequired"] {
        let names: Vec<_> =
            take_list(&mut root, key).into_iter().filter(|name| !is_packing(name.as_str())).collect();
        // The list may not be empty.
        if !names.is_empty() {
            root.insert(key.into(), names.into());
        }
    }
    bin.resize(bin.len().next_multiple_of(4), 0);
    let mut buffer = Map::new();
    buffer.insert("byteLength".into(), bin.len().into());
    for (key, list) in [
        ("accessors", accessors),
        ("bufferViews", views),
        ("meshes", meshes),
        ("buffers", vec![buffer.into()]),
    ] {
        if !list.is_empty() {
            root.insert(key.into(), list.into());
        }
    }
    let mut text = Value::Object(root).to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    let size = 12 + 8 + text.len() + 8 + bin.len();
    let too_large = |_| Error::Malformed("it is too large for one file".into());
    let mut out = Vec::with_capacity(size);
    let number = |out: &mut Vec<u8>, number: usize| {
        out.extend_from_slice(&u32::try_from(number).map_err(too_large)?.to_le_bytes());
        Ok::<_, Error>(())
    };
    out.extend_from_slice(b"glTF");
    number(&mut out, 2)?;
    number(&mut out, size)?;
    for (kind, chunk) in [(b"JSON", text), (b"BIN\0", bin)] {
        number(&mut out, chunk.len())?;
        out.extend_from_slice(kind);
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

fn take_list(root: &mut Map<String, Value>, key: &str) -> Vec<Value> {
    match root.remove(key) {
        Some(Value::Array(list)) => list,
        _ => Vec::new(),
    }
}

fn is_packing(name: Option<&str>) -> bool {
    name.is_some_and(|name| name == DRACO || MESHOPT.contains(&name))
}

/// Forgets how something was packed.
fn clean(map: &mut Map<String, Value>) {
    let Some(Value::Object(extensions)) = map.get_mut("extensions") else { return };
    extensions.retain(|name, _| !is_packing(Some(name)));
    if extensions.is_empty() {
        map.remove("extensions");
    }
}
