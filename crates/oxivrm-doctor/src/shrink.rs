//! Makes a file smaller.

use std::{collections::HashMap, io::Cursor};

use image::{DynamicImage, ImageFormat, RgbaImage, codecs::jpeg::JpegEncoder};
use rayon::prelude::*;
use serde_json::{Value, json};

use crate::{
    Error, Report,
    compare::{self, Pixels},
    examine,
    file::{Document, Layout, list, number},
    refs::{self, Kind},
};

/// What may be lost to make a file smaller. By default nothing: the avatar looks and
/// moves exactly as before.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Shrink {
    /// Halve images until neither side is longer than this. **Changes the picture:**
    /// fine detail gets softer. This also saves video memory.
    pub max_image_size: Option<u32>,
    /// Store color images without transparency as JPEG of this quality, from 1 to 100.
    /// **Changes the picture:** at 90 this is hard to see. It makes the file smaller,
    /// but saves no video memory.
    pub jpeg_quality: Option<u8>,
}

/// Where bytes were saved.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Saving {
    /// What was done, in plain words.
    pub what: &'static str,
    /// Bytes of the file that this saved.
    pub bytes: u64,
}

/// The result of [`shrink`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Shrunk {
    /// The new file.
    pub file: Vec<u8>,
    /// What was found and repaired before shrinking, as [`crate::repair`] does.
    pub report: Report,
    /// What made the file smaller. Together they make up the difference, give or take a few bytes.
    pub savings: Vec<Saving>,
    /// Bytes that all images now take in memory. Compare with [`crate::Facts::image_memory`].
    pub image_memory: u64,
}

/// Repairs a file as [`crate::repair`] does, and makes it smaller. Unless `options`
/// allow a loss, the result is compared with the original, and an error is returned
/// if anything differs.
pub fn shrink(file: &[u8], options: &Shrink) -> Result<Shrunk, Error> {
    let (original, report) = examine(file)?;
    let mut document = original.clone();
    // With an extension that this crate does not know, only what stays in its place is safe to change.
    let free = refs::unknown_extension(&document.json).is_none();
    let mut savings = Vec::new();
    let mut size = file.len();
    // Measures whole files, so that the savings add up. A step that saves nothing may add
    // a few bytes of description, which count against the next one.
    let mut save = |document: &Document, what| -> Result<(), Error> {
        let now = document.write()?.len();
        if now < size {
            savings.push(Saving { what, bytes: (size - now) as u64 });
            size = now;
        }
        Ok(())
    };
    save(&document, "stored equal data once, without gaps")?;
    if free {
        drop_unused(&mut document);
        refs::drop_unused_views(&mut document);
        save(&document, "removed images and data that nothing uses")?;
    }
    let packed = pack_images(&document, options);
    place_images(&mut document, &packed);
    if free {
        merge_images(&mut document);
        refs::drop_unused_views(&mut document);
    }
    save(&document, "stored images better")?;
    if free {
        pack_accessors(&mut document);
        refs::drop_unused_views(&mut document);
        save(&document, "stored meshes, faces and shapes better")?;
    }
    let lossless = options.max_image_size.is_none() && options.jpeg_quality.is_none();
    let small = document.write()?;
    let (again, _) = Document::read(&small)?;
    if let Some(what) = compare::difference(&original, &again, lossless) {
        return Err(Error::NotIdentical(what));
    }
    let image_memory = image_memory(&again);
    let unchanged = if report.can_be_repaired() { original.write()? } else { file.to_vec() };
    // Some files are as small as they get.
    if small.len() >= unchanged.len() {
        let image_memory = report.facts.image_memory;
        return Ok(Shrunk { file: unchanged, report, savings: Vec::new(), image_memory });
    }
    Ok(Shrunk { file: small, report, savings, image_memory })
}

fn image_memory(document: &Document) -> u64 {
    let size = |i| {
        let image = image::ImageReader::new(Cursor::new(document.image(i)?)).with_guessed_format().ok()?;
        image.into_dimensions().ok()
    };
    (0..document.list("images").len()).filter_map(size).map(|(w, h)| w as u64 * h as u64 * 4).sum()
}

fn drop_unused(document: &mut Document) {
    for kind in [Kind::Texture, Kind::Image, Kind::Accessor] {
        let used = refs::used(document, kind);
        refs::keep(document, kind, &used);
    }
}

/// Points everything at the first of several equal entries.
fn merge(document: &mut Document, kind: Kind, same: impl Fn(&Document, usize) -> Value) {
    let mut first = HashMap::new();
    let entries = (0..document.list(kind.list()).len()).map(|i| (i, same(document, i).to_string()));
    let to: Vec<usize> = entries.map(|(i, key)| *first.entry(key).or_insert(i)).collect();
    refs::redirect(document, kind, &to);
    let used = refs::used(document, kind);
    refs::keep(document, kind, &used);
}

fn merge_images(document: &mut Document) {
    let mut places = HashMap::new();
    let views: Vec<usize> =
        document.views.iter().enumerate().map(|(i, v)| *places.entry(v).or_insert(i)).collect();
    drop(places);
    merge(document, Kind::Image, |document, i| {
        let image = &document.list("images")[i];
        // An image in a file of its own is only equal to itself.
        number(&image["bufferView"]).and_then(|v| views.get(v)).map_or(json!([i, image]), |v| json!(v))
    });
    merge(document, Kind::Texture, |document, i| {
        let mut texture = document.list("textures")[i].clone();
        if let Some(texture) = texture.as_object_mut() {
            texture.shift_remove("name");
        }
        texture
    });
}

/// How an image is used.
#[derive(Clone, Copy, Default)]
struct Use {
    /// Holds colors, as opposed to directions or strengths.
    color: bool,
    data: bool,
    /// An extension points to it, such as `EXT_texture_webp`, which allows only its own format.
    fixed: bool,
}

fn uses(document: &Document) -> Vec<Use> {
    const COLOR: [&str; 11] = [
        "baseColorTexture",
        "emissiveTexture",
        "shadeMultiplyTexture",
        "matcapTexture",
        "rimMultiplyTexture",
        "sheenColorTexture",
        "_MainTex",
        "_ShadeTexture",
        "_EmissionMap",
        "_SphereAdd",
        "_RimTexture",
    ];
    let mut uses = vec![Use::default(); document.list("images").len()];
    let textures = document.list("textures");
    for texture in textures {
        for (_, extension) in texture["extensions"].as_object().into_iter().flatten() {
            if let Some(image) = number(&extension["source"]).and_then(|i| uses.get_mut(i)) {
                image.fixed = true;
            }
        }
    }
    let mut mark = |slot: &str, texture: &Value| {
        let image = number(texture).and_then(|t| number(&textures.get(t)?["source"]));
        if let Some(image) = image.and_then(|i| uses.get_mut(i)) {
            match COLOR.contains(&slot) {
                true => image.color = true,
                false => image.data = true,
            }
        }
    };
    fn walk(json: &Value, mark: &mut dyn FnMut(&str, &Value)) {
        for (key, value) in json.as_object().into_iter().flatten() {
            if key.ends_with("Texture") {
                mark(key, &value["index"]);
            }
            walk(value, mark);
        }
    }
    document.list("materials").iter().for_each(|m| walk(m, &mut mark));
    for material in list(&document.json["extensions"]["VRM"], "materialProperties") {
        for (slot, texture) in material["textureProperties"].as_object().into_iter().flatten() {
            mark(slot, texture);
        }
    }
    uses
}

/// Encodes every image again. `None` where the old one is best.
fn pack_images(document: &Document, options: &Shrink) -> Vec<Option<(Vec<u8>, ImageFormat)>> {
    let uses = uses(document);
    let mut first = HashMap::new();
    let count = uses.len();
    let originals: Vec<usize> = (0..count).map(|i| *first.entry(document.image(i)).or_insert(i)).collect();
    // Equal images have to stay equal, so what one of them needs counts for all.
    let mut merged = vec![Use::default(); count];
    for (i, original) in originals.iter().enumerate() {
        merged[*original].color |= uses[i].color;
        merged[*original].data |= uses[i].data;
        merged[*original].fixed |= uses[i].fixed;
    }
    let pack =
        |i: usize| (originals[i] == i).then(|| pack_image(document.image(i)?, merged[i], options)).flatten();
    let packed: Vec<_> = (0..count).into_par_iter().map(pack).collect();
    originals.into_iter().map(|original| packed[original].clone()).collect()
}

fn pack_image(bytes: &[u8], usage: Use, options: &Shrink) -> Option<(Vec<u8>, ImageFormat)> {
    if usage.fixed {
        return None;
    }
    let format = image::guess_format(bytes).ok()?;
    let image = image::load_from_memory_with_format(bytes, format).ok()?;
    let (mut width, mut height) = (image.width(), image.height());
    let has_alpha = image.color().has_alpha();
    let pixels = Pixels::new(image);
    if let Some(color) = pixels.single_color() {
        // Whatever its size, an image of one color looks the same. Graphics cards want at least 4 pixels.
        let small = image::ImageBuffer::from_pixel(4, 4, image::Rgba(color));
        let small = match pixels {
            Pixels::Small(_) => DynamicImage::ImageRgba16(small).into_rgba8().into(),
            Pixels::Large(_) => DynamicImage::ImageRgba16(small),
        };
        return smaller(png(&small)?, ImageFormat::Png, bytes).filter(|_| width * height > 16);
    }
    let too_large = options.max_image_size.is_some_and(|max| width.max(height) > max.max(1));
    let mut best = None;
    let mut source = std::borrow::Cow::Borrowed(bytes);
    let mut halved = None;
    if let (Some(max), true, Pixels::Small(mut pixels)) = (options.max_image_size, too_large, pixels) {
        let linear = usage.data;
        while width.max(height) > max.max(1) {
            pixels = halve(&pixels, width, height, linear);
            (width, height) = ((width / 2).max(1), (height / 2).max(1));
        }
        let image = DynamicImage::from(RgbaImage::from_raw(width, height, pixels)?);
        let image = if has_alpha { image } else { image.into_rgb8().into() };
        let encoded = match format {
            ImageFormat::Jpeg => (jpeg(&image, options.jpeg_quality.unwrap_or(92))?, ImageFormat::Jpeg),
            _ => (png(&image)?, ImageFormat::Png),
        };
        source = encoded.0.clone().into();
        best = Some(encoded);
        halved = Some(image);
    }
    if best.as_ref().map_or(format, |b| b.1) == ImageFormat::Png {
        // Level 2 takes twice as long, for files that are 1% smaller.
        let mut settings = oxipng::Options::from_preset(1);
        // Hidden colors show at soft edges, so they have to stay.
        settings.optimize_alpha = false;
        settings.interlace = Some(false);
        // Notes inside an image may say who made it.
        settings.strip = oxipng::StripChunks::None;
        if let Ok(packed) = oxipng::optimize_from_memory(&source, &settings) {
            best = smaller(packed, ImageFormat::Png, &source).or(best);
        }
    }
    if let Some(quality) = options.jpeg_quality.filter(|_| usage.color && !usage.data)
        && format != ImageFormat::Jpeg
    {
        let image = halved.or_else(|| image::load_from_memory(bytes).ok())?;
        let opaque = !has_alpha || image.to_rgba8().pixels().all(|p| p[3] == 255);
        let now = best.as_ref().map_or(bytes, |(bytes, _)| bytes);
        if opaque && let Some(jpeg) = smaller(jpeg(&image, quality)?, ImageFormat::Jpeg, now) {
            best = Some(jpeg);
        }
    }
    best
}

fn smaller(new: Vec<u8>, format: ImageFormat, old: &[u8]) -> Option<(Vec<u8>, ImageFormat)> {
    (new.len() < old.len()).then_some((new, format))
}

fn png(image: &DynamicImage) -> Option<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn jpeg(image: &DynamicImage, quality: u8) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    image.to_rgb8().write_with_encoder(encoder).ok()?;
    Some(out)
}

/// Half the size, averaging blocks of four pixels. Colors are averaged as light.
fn halve(pixels: &[u8], width: u32, height: u32, linear: bool) -> Vec<u8> {
    let decode = |v: f32| match v {
        _ if linear => v,
        _ if v <= 0.04045 => v / 12.92,
        _ => ((v + 0.055) / 1.055).powf(2.4),
    };
    let light: [f32; 256] = std::array::from_fn(|v| decode(v as f32 / 255.0));
    let encode = |v: f32| match v {
        _ if linear => v,
        _ if v <= 0.0031308 => v * 12.92,
        _ => 1.055 * v.powf(1.0 / 2.4) - 0.055,
    };
    let (new_width, new_height) = ((width / 2).max(1), (height / 2).max(1));
    let at = |x: u32, y: u32| ((y.min(height - 1) * width + x.min(width - 1)) * 4) as usize;
    let mut out = Vec::with_capacity((new_width * new_height * 4) as usize);
    for y in 0..new_height {
        for x in 0..new_width {
            let (x, y) = (x * 2, y * 2);
            let four = [at(x, y), at(x + 1, y), at(x, y + 1), at(x + 1, y + 1)];
            for channel in 0..3 {
                let sum: f32 = four.iter().map(|i| light[pixels[i + channel] as usize]).sum();
                out.push((encode(sum / 4.0) * 255.0).round() as u8);
            }
            let alpha: u32 = four.iter().map(|i| pixels[i + 3] as u32).sum();
            out.push(((alpha + 2) / 4) as u8);
        }
    }
    out
}

fn place_images(document: &mut Document, packed: &[Option<(Vec<u8>, ImageFormat)>]) {
    for (i, packed) in packed.iter().enumerate() {
        let Some((bytes, format)) = packed else { continue };
        let view = document.add_view(bytes.clone(), None);
        let image = &mut document.json["images"][i];
        image["bufferView"] = view.into();
        image["mimeType"] = format.to_mime_type().into();
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Role {
    Vertices,
    Joints,
    Indices,
    /// How far a face or body shape moves each vertex.
    Shape,
    Other,
}

/// What each accessor is for, or `None` if it has several uses.
fn roles(document: &Document) -> Vec<Option<Role>> {
    let mut roles: Vec<Option<Option<Role>>> = vec![None; document.list("accessors").len()];
    let mut mark = |accessor: &Value, role: Role| {
        if let Some(slot) = number(accessor).and_then(|i| roles.get_mut(i)) {
            *slot = Some(match slot {
                Some(other) if *other != Some(role) => None,
                _ => Some(role),
            });
        }
    };
    for primitive in document.list("meshes").iter().flat_map(|m| list(m, "primitives")) {
        for (name, accessor) in primitive["attributes"].as_object().into_iter().flatten() {
            mark(accessor, if name.starts_with("JOINTS_") { Role::Joints } else { Role::Vertices });
        }
        mark(&primitive["indices"], Role::Indices);
        for target in list(primitive, "targets") {
            target.as_object().into_iter().flatten().for_each(|(_, accessor)| mark(accessor, Role::Shape));
        }
    }
    for skin in document.list("skins") {
        mark(&skin["inverseBindMatrices"], Role::Other);
    }
    for sampler in document.list("animations").iter().flat_map(|a| list(a, "samplers")) {
        mark(&sampler["input"], Role::Other);
        mark(&sampler["output"], Role::Other);
    }
    roles.into_iter().map(Option::flatten).collect()
}

/// The new form of an accessor.
struct Packed {
    component: u64,
    data: Vec<u8>,
    stride: Option<usize>,
    /// Bytes per index and the indices, if `data` holds only the values at some places.
    places: Option<(usize, Vec<u8>)>,
}

fn pack_accessors(document: &mut Document) {
    let roles = roles(document);
    let shared: &Document = document;
    let pack = |i: usize| pack_accessor(shared, i, roles[i]?);
    let packed: Vec<Option<Packed>> = (0..roles.len()).into_par_iter().map(pack).collect();
    for (i, packed) in packed.into_iter().enumerate() {
        let Some(packed) = packed else { continue };
        let target = match roles[i] {
            Some(Role::Vertices | Role::Joints) => Some(34962),
            Some(Role::Indices) => Some(34963),
            _ => None,
        };
        let empty = packed.data.is_empty();
        let entry = |document: &mut Document, bytes| (!empty).then(|| document.add_view(bytes, target));
        let (view, places) = match packed.places {
            Some((width, places)) => (None, entry(document, places).map(|view| (width, view))),
            None => (entry(document, packed.data.clone()), None),
        };
        if let (Some(view), Some(stride)) = (view, packed.stride) {
            document.json["bufferViews"][view]["byteStride"] = stride.into();
        }
        let sparse = places.map(|(width, places)| {
            let count = document.views[places].as_ref().map_or(0, Vec::len) / width;
            let component = [5121, 5123, 5125][width / 2];
            let values = document.add_view(packed.data, None);
            json!({
                "count": count,
                "indices": { "bufferView": places, "componentType": component },
                "values": { "bufferView": values }
            })
        });
        let Some(json) = document.json["accessors"][i].as_object_mut() else { continue };
        for key in ["bufferView", "byteOffset", "sparse"] {
            json.shift_remove(key);
        }
        json.insert("componentType".into(), packed.component.into());
        view.map(|view| json.insert("bufferView".into(), view.into()));
        sparse.map(|sparse| json.insert("sparse".into(), sparse));
    }
    let mut places = HashMap::new();
    let views: Vec<usize> =
        document.views.iter().enumerate().map(|(i, v)| *places.entry(v).or_insert(i)).collect();
    drop(places);
    merge(document, Kind::Accessor, |document, i| {
        let mut accessor = document.list("accessors")[i].clone();
        if let Some(accessor) = accessor.as_object_mut() {
            accessor.shift_remove("name");
        }
        for path in ["/bufferView", "/sparse/indices/bufferView", "/sparse/values/bufferView"] {
            if let Some(view) = accessor.pointer_mut(path) {
                *view = number(view).and_then(|v| views.get(v)).copied().into();
            }
        }
        json!([format!("{:?}", roles[i]), accessor])
    });
}

fn pack_accessor(document: &Document, index: usize, role: Role) -> Option<Packed> {
    let layout = document.layout(index)?;
    let accessor = &document.list("accessors")[index];
    // Data that is already stored as differences stays that way, unless it can be stored better.
    if role != Role::Shape && accessor["sparse"].is_object() {
        return None;
    }
    // Small matrices have gaps of their own.
    if matches!(accessor["type"].as_str(), Some("MAT2" | "MAT3")) && layout.component_size() < 4 {
        return None;
    }
    let data = document.accessor(index)?;
    if data.is_empty() {
        return None;
    }
    let mut packed = Packed { component: layout.component, data, stride: None, places: None };
    let narrow = |data: &[u8], width: usize, max: u32| -> Option<Vec<u8>> {
        let number = |b: &[u8]| b.iter().rev().fold(0u32, |sum, byte| sum << 8 | *byte as u32);
        let numbers = || data.chunks_exact(layout.component_size()).map(number);
        numbers()
            .all(|n| n <= max)
            .then(|| numbers().flat_map(|n| n.to_le_bytes().into_iter().take(width)).collect())
    };
    match role {
        // The largest number has a special meaning, so it cannot be used.
        Role::Indices if layout.component == 5125 => {
            if let Some(data) = narrow(&packed.data, 2, 65534) {
                (packed.component, packed.data) = (5123, data);
            }
        }
        Role::Joints if layout.component == 5123 => {
            if let Some(data) = narrow(&packed.data, 1, 255) {
                (packed.component, packed.data) = (5121, data);
            }
        }
        Role::Shape => {
            // Most shapes move only a few vertices.
            let size = layout.size();
            let zero = |element: &[u8]| match layout.component {
                5126 => element.as_chunks::<4>().0.iter().all(|v| f32::from_le_bytes(*v) == 0.0),
                _ => element.iter().all(|b| *b == 0),
            };
            let elements = packed.data.chunks_exact(size).enumerate();
            let moved: Vec<usize> = elements.filter(|(_, e)| !zero(e)).map(|(i, _)| i).collect();
            let width = match moved.last() {
                Some(256..=65535) => 2,
                Some(65536..) => 4,
                _ => 1,
            };
            // The description of two more buffer views takes about 250 bytes.
            if moved.len() * (size + width) + 250 < packed.data.len() {
                let places = moved.iter().flat_map(|i| (*i as u32).to_le_bytes().into_iter().take(width));
                let places = places.collect();
                packed.data = moved.iter().flat_map(|i| &packed.data[i * size..][..size]).copied().collect();
                packed.places = Some((width, places));
                return Some(packed);
            }
        }
        _ => {}
    }
    // Graphics cards read vertices in steps of four bytes.
    let size = Layout { component: packed.component, ..layout }.size();
    if matches!(role, Role::Vertices | Role::Joints | Role::Shape) && !size.is_multiple_of(4) {
        let step = size.next_multiple_of(4);
        let pad = |element: &[u8]| {
            let mut padded = element.to_vec();
            padded.resize(step, 0);
            padded
        };
        packed.data = packed.data.chunks_exact(size).flat_map(pad).collect();
        packed.stride = Some(step);
    }
    Some(packed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halving_averages_light_and_keeps_flat_colors() {
        let flat = [200, 100, 50, 255].repeat(8);
        assert_eq!(halve(&flat, 4, 2, false), [200, 100, 50, 255].repeat(2));
        let checker = [[0, 0, 0, 255], [255, 255, 255, 255], [255, 255, 255, 255], [0, 0, 0, 255]].concat();
        assert_eq!(halve(&checker, 2, 2, false), [188, 188, 188, 255]);
        assert_eq!(halve(&checker, 2, 2, true), [128, 128, 128, 255]);
    }
}
