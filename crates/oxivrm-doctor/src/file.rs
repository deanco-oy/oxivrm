//! Reads and writes the file itself: the GLB container, its JSON and its binary data.

use std::collections::HashMap;

use base64::Engine;
use serde_json::{Map, Value, json};

use crate::{Error, Finding};

const JSON: u32 = 0x4E4F_534A;
const BIN: u32 = 0x004E_4942;

/// A glTF file that can be changed. Each buffer view owns its bytes, so none has to
/// move when another one changes.
#[derive(Clone)]
pub(crate) struct Document {
    pub json: Value,
    /// The bytes of each buffer view, or `None` if the file does not have them.
    pub views: Vec<Option<Vec<u8>>>,
}

/// How the numbers of an accessor are stored.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Layout {
    pub component: u64,
    pub width: usize,
}

impl Layout {
    pub fn component_size(self) -> usize {
        match self.component {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            _ => 4,
        }
    }

    pub fn size(self) -> usize {
        self.component_size() * self.width
    }
}

pub(crate) fn list<'a>(json: &'a Value, key: &str) -> &'a [Value] {
    json[key].as_array().map_or(&[], Vec::as_slice)
}

/// A whole number that is not negative, also when it is written as `3.0`.
pub(crate) fn number(value: &Value) -> Option<usize> {
    let whole = || value.as_f64().filter(|v| *v >= 0.0 && v.fract() == 0.0 && *v < 9e15).map(|v| v as u64);
    value.as_u64().or_else(whole).and_then(|v| usize::try_from(v).ok())
}

impl Document {
    /// Reads a file, together with what is wrong with its outer layers.
    pub fn read(bytes: &[u8]) -> Result<(Self, Vec<Finding>), Error> {
        let mut findings = Vec::new();
        let (json, bin) = chunks(bytes, &mut findings)?;
        let mut json = parse(json, &mut findings)?;
        let Some(root) = json.as_object_mut() else { return Err(Error::NotGltf) };
        let misshapen = straighten(root);
        if misshapen > 0 {
            let message =
                format!("{} of the wrong kind in the lists of the file", crate::count(misshapen, "part"));
            findings.push(Finding::error(message).repair("empty them"));
        }
        let packed = ["EXT_meshopt_compression", "KHR_meshopt_compression", "KHR_draco_mesh_compression"];
        let used = |key: &str| list(&json, key).iter().any(|e| packed.iter().any(|p| e == p));
        if used("extensionsUsed") || used("extensionsRequired") {
            return Err(Error::Packed);
        }
        let mut buffers: Vec<Vec<u8>> = Vec::new();
        for (i, buffer) in list(&json, "buffers").iter().enumerate() {
            buffers.push(match buffer["uri"].as_str() {
                None if i == 0 => bin.to_vec(),
                None => Vec::new(),
                Some(uri) => data_uri(uri).ok_or_else(|| Error::External(short(uri)))?,
            });
        }
        // Buffer views may overlap, but a small file with many large ones could fill all memory.
        let lengths = list(&json, "bufferViews").iter().filter_map(|view| number(&view["byteLength"]));
        let all = lengths.filter(|n| *n <= bytes.len()).fold(0, usize::saturating_add);
        if all > bytes.len().saturating_mul(4).max(64 << 20) {
            return Err(Error::Overlapping);
        }
        let view = |view: &Value| {
            let start = number(&view["byteOffset"]).unwrap_or(0);
            let end = start.checked_add(number(&view["byteLength"])?)?;
            Some(buffers.get(number(&view["buffer"])?)?.get(start..end)?.to_vec())
        };
        let views = list(&json, "bufferViews").iter().map(view).collect();
        let mut document = Self { json, views };
        document.embed_images();
        Ok((document, findings))
    }

    /// Images written as text inside the JSON become ordinary binary ones.
    fn embed_images(&mut self) {
        for i in 0..list(&self.json, "images").len() {
            let Some(bytes) = self.json["images"][i]["uri"].as_str().and_then(data_uri) else { continue };
            let view = self.add_view(bytes, None);
            let Some(image) = self.json["images"][i].as_object_mut() else { continue };
            image.shift_remove("uri");
            image.insert("bufferView".into(), view.into());
            image.entry("mimeType").or_insert("image/png".into());
        }
    }

    /// Writes a GLB. Views with the same bytes share them.
    pub fn write(&self) -> Result<Vec<u8>, Error> {
        let mut json = self.json.clone();
        let mut bin: Vec<u8> = Vec::new();
        let mut places: HashMap<&[u8], usize> = HashMap::new();
        let mut missing = Vec::new();
        for (i, bytes) in self.views.iter().enumerate() {
            json["bufferViews"][i]["buffer"] = 0.into();
            let Some(bytes) = bytes else {
                missing.push(i);
                continue;
            };
            let start = *places.entry(bytes).or_insert_with(|| {
                bin.resize(bin.len().next_multiple_of(4), 0);
                bin.extend_from_slice(bytes);
                bin.len() - bytes.len()
            });
            json["bufferViews"][i]["byteOffset"] = start.into();
            json["bufferViews"][i]["byteLength"] = bytes.len().into();
        }
        // What the file never had must not point at the bytes of something else.
        for i in missing {
            json["bufferViews"][i]["byteOffset"] = bin.len().into();
        }
        if let Some(root) = json.as_object_mut() {
            match bin.is_empty() && self.views.is_empty() {
                true => drop(root.shift_remove("buffers")),
                false => drop(root.insert("buffers".into(), json!([{ "byteLength": bin.len() }]))),
            }
        }
        let mut text = serde_json::to_vec(&json)?;
        text.resize(text.len().next_multiple_of(4), b' ');
        bin.resize(bin.len().next_multiple_of(4), 0);
        let bin_chunk = if bin.is_empty() { 0 } else { 8 + bin.len() };
        let total = u32::try_from(20 + text.len() + bin_chunk).map_err(|_| Error::TooLarge)?;
        let mut file = Vec::with_capacity(total as usize);
        file.extend(b"glTF");
        file.extend(2u32.to_le_bytes());
        file.extend(total.to_le_bytes());
        file.extend((text.len() as u32).to_le_bytes());
        file.extend(JSON.to_le_bytes());
        file.extend(text);
        if !bin.is_empty() {
            file.extend((bin.len() as u32).to_le_bytes());
            file.extend(BIN.to_le_bytes());
            file.extend(bin);
        }
        Ok(file)
    }

    pub fn list(&self, key: &str) -> &[Value] {
        list(&self.json, key)
    }

    /// Adds a buffer view and returns its index.
    pub fn add_view(&mut self, bytes: Vec<u8>, target: Option<u64>) -> usize {
        let mut view = Map::new();
        if let Some(target) = target {
            view.insert("target".into(), target.into());
        }
        if !self.json["bufferViews"].is_array() {
            self.json["bufferViews"] = json!([]);
        }
        if let Some(views) = self.json["bufferViews"].as_array_mut() {
            views.push(view.into());
        }
        self.views.push(Some(bytes));
        self.views.len() - 1
    }

    pub fn view(&self, index: &Value) -> Option<&[u8]> {
        self.views.get(number(index)?)?.as_deref()
    }

    /// The encoded bytes of an image.
    pub fn image(&self, index: usize) -> Option<&[u8]> {
        self.view(&self.list("images").get(index)?["bufferView"])
    }

    pub fn layout(&self, accessor: usize) -> Option<Layout> {
        let accessor = self.list("accessors").get(accessor)?;
        let component =
            accessor["componentType"].as_u64().filter(|c| matches!(c, 5120..=5123 | 5125 | 5126))?;
        let width = match accessor["type"].as_str()? {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" | "MAT2" => 4,
            "MAT3" => 9,
            "MAT4" => 16,
            _ => return None,
        };
        Some(Layout { component, width })
    }

    /// The bytes of an accessor without gaps, and with sparse data filled in.
    pub fn accessor(&self, index: usize) -> Option<Vec<u8>> {
        let size = self.layout(index)?.size();
        let accessor = &self.list("accessors")[index];
        let count = number(&accessor["count"])?;
        let mut out = Vec::new();
        if accessor["bufferView"].is_null() {
            // A tiny file must not be able to ask for terabytes.
            if count > 1 << 22 {
                return None;
            }
            out.resize(count * size, 0);
        } else {
            let data = self.view(&accessor["bufferView"])?;
            let data = data.get(number(&accessor["byteOffset"]).unwrap_or(0)..)?;
            let view = &self.list("bufferViews")[number(&accessor["bufferView"])?];
            let stride = number(&view["byteStride"]).filter(|s| *s > 0).unwrap_or(size);
            if count > 0 && (count - 1).checked_mul(stride)?.checked_add(size)? > data.len() {
                return None;
            }
            out.reserve_exact(count * size);
            for i in 0..count {
                out.extend_from_slice(&data[i * stride..i * stride + size]);
            }
        }
        let sparse = &accessor["sparse"];
        if sparse.is_object() {
            let part = |part: &Value| {
                self.view(&part["bufferView"])?.get(number(&part["byteOffset"]).unwrap_or(0)..)
            };
            let (places, values) = (part(&sparse["indices"])?, part(&sparse["values"])?);
            let width = match sparse["indices"]["componentType"].as_u64()? {
                5121 => 1,
                5123 => 2,
                5125 => 4,
                _ => return None,
            };
            let pairs = places.chunks_exact(width).zip(values.chunks_exact(size));
            for (place, value) in pairs.take(number(&sparse["count"])?) {
                let place = place.iter().rev().fold(0, |sum, byte| sum << 8 | *byte as usize);
                let start = place.checked_mul(size)?;
                out.get_mut(start..start.checked_add(size)?)?.copy_from_slice(value);
            }
        }
        Some(out)
    }

    /// The numbers of an accessor as stored, without normalization.
    pub fn numbers(&self, index: usize) -> Option<Vec<f64>> {
        let (layout, bytes) = (self.layout(index)?, self.accessor(index)?);
        let read = |b: &[u8]| match layout.component {
            5120 => b[0] as i8 as f64,
            5121 => b[0] as f64,
            5122 => i16::from_le_bytes([b[0], b[1]]) as f64,
            5123 => u16::from_le_bytes([b[0], b[1]]) as f64,
            5125 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
            _ => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
        };
        Some(bytes.chunks_exact(layout.component_size()).map(read).collect())
    }
}

fn chunks<'a>(bytes: &'a [u8], findings: &mut Vec<Finding>) -> Result<(&'a [u8], &'a [u8]), Error> {
    if !bytes.starts_with(b"glTF") {
        let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let looks_right = text.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{');
        return if looks_right { Ok((bytes, &[])) } else { Err(Error::NotGltf) };
    }
    let u32_at = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?));
    if u32_at(4) != Some(2) {
        return Err(Error::NotGltf);
    }
    let (mut at, mut json, mut bin, mut cut) = (12, None, None, false);
    while let (Some(length), Some(kind)) = (u32_at(at), u32_at(at + 4)) {
        let start = at + 8;
        let end = start.saturating_add(length as usize);
        cut |= end > bytes.len();
        let end = end.min(bytes.len());
        match kind {
            JSON if json.is_none() => json = Some(&bytes[start..end]),
            BIN if bin.is_none() => bin = Some(&bytes[start..end]),
            _ => {}
        }
        at = end;
    }
    if cut {
        let message = "the end of the file is missing, so parts of the avatar may be lost. Get it again from its source";
        findings.push(Finding::error(message));
    } else if u32_at(8) != Some(bytes.len() as u32) {
        findings
            .push(Finding::error("the file states the wrong length for itself").repair("correct the length"));
    }
    Ok((json.ok_or(Error::NotGltf)?, bin.unwrap_or(&[])))
}

fn parse(json: &[u8], findings: &mut Vec<Finding>) -> Result<Value, Error> {
    let without_mark = json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json);
    if without_mark.len() < json.len() {
        let message = "the data starts with a byte order mark, which many programs reject";
        findings.push(Finding::error(message).repair("remove the mark"));
    }
    let text = String::from_utf8_lossy(without_mark);
    if matches!(text, std::borrow::Cow::Owned(_)) {
        let message = "some names are not valid text";
        findings.push(Finding::error(message).repair("replace the unreadable characters"));
    }
    let first = match serde_json::from_str(&text) {
        Ok(json) => return Ok(json),
        Err(error) => error,
    };
    let (text, count) = without_invalid_numbers(&text);
    let json = serde_json::from_str(&text).map_err(|_| first)?;
    let message = format!("{count} values are NaN or infinite, so most programs cannot open the file");
    findings.push(Finding::error(message).repair("remove those values"));
    Ok(json)
}

/// Replaces the bare words NaN and Infinity, which some exporters write, with null.
fn without_invalid_numbers(text: &str) -> (String, usize) {
    let (mut out, mut count, mut rest) = (String::with_capacity(text.len()), 0, text);
    let (mut quoted, mut escaped) = (false, false);
    while let Some(c) = rest.chars().next() {
        let word = ["NaN", "-NaN", "Infinity", "-Infinity", "nan", "-nan", "inf", "-inf"];
        if let Some(word) = word.iter().find(|w| !quoted && rest.starts_with(**w)) {
            out.push_str("null");
            count += 1;
            rest = &rest[word.len()..];
            continue;
        }
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = quoted,
            '"' => quoted = !quoted,
            _ => {}
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    (out, count)
}

/// Makes sure that the lists of the file are lists of objects.
fn straighten(root: &mut Map<String, Value>) -> usize {
    const LISTS: [&str; 13] = [
        "nodes",
        "meshes",
        "skins",
        "materials",
        "textures",
        "images",
        "samplers",
        "accessors",
        "bufferViews",
        "buffers",
        "scenes",
        "animations",
        "cameras",
    ];
    let mut wrong = 0;
    for key in LISTS {
        match root.get_mut(key) {
            Some(Value::Array(list)) => {
                for entry in list.iter_mut().filter(|entry| !entry.is_object()) {
                    *entry = json!({});
                    wrong += 1;
                }
            }
            Some(_) => {
                root.shift_remove(key);
                wrong += 1;
            }
            None => {}
        }
    }
    wrong
}

fn data_uri(uri: &str) -> Option<Vec<u8>> {
    let (_, data) = uri.strip_prefix("data:")?.split_once(";base64,")?;
    base64::engine::general_purpose::STANDARD.decode(data).ok()
}

fn short(uri: &str) -> String {
    uri.chars().take(100).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_numbers_are_only_replaced_outside_of_text() {
        let (text, count) = without_invalid_numbers(r#"{"a":NaN,"b\"":"NaN \\","c":[-Infinity,1]}"#);
        assert_eq!((text.as_str(), count), (r#"{"a":null,"b\"":"NaN \\","c":[null,1]}"#, 2));
    }

    #[test]
    fn sparse_and_strided_data_is_read() {
        let mut document = Document { json: json!({}), views: Vec::new() };
        document.add_view(vec![1, 2, 0, 0, 3, 4], None);
        document.json["bufferViews"][0]["byteStride"] = 4.into();
        document.add_view(vec![1], None);
        document.add_view(vec![9, 8], None);
        document.json["accessors"] = json!([{
            "bufferView": 0, "componentType": 5121, "type": "VEC2", "count": 2,
            "sparse": {"count": 1, "indices": {"bufferView": 1, "componentType": 5121}, "values": {"bufferView": 2}}
        }]);
        assert_eq!(document.accessor(0).unwrap(), [1, 2, 9, 8]);
        let (again, findings) = Document::read(&document.write().unwrap()).unwrap();
        assert!(findings.is_empty());
        assert_eq!(again.accessor(0).unwrap(), [1, 2, 9, 8]);
        document.json["accessors"][0]["count"] = 3.into();
        assert!(document.accessor(0).is_none());
    }
}
