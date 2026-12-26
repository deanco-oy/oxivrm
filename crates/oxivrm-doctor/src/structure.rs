//! Checks the glTF part of a file: references between its lists, and its images.

use std::collections::HashSet;

use image::ImageFormat;
use rayon::prelude::*;
use serde_json::{Value, json};

use crate::{
    Facts, Finding, count,
    file::{Document, number},
    refs::{self, Kind, each},
};

pub(crate) fn examine(document: &mut Document, findings: &mut Vec<Finding>, facts: &mut Facts) {
    let mut empty = 0;
    remove_empty(&mut document.json, &mut empty);
    if empty > 0 {
        let message = format!("{} without a value, which some programs reject", count(empty, "setting"));
        findings.push(Finding::error(message).repair("remove them, so that the defaults apply"));
    }
    let mut fractions = 0;
    make_whole(&mut document.json, &mut fractions);
    if fractions > 0 {
        let message = format!("{} written with a decimal point, such as 3.0", count(fractions, "index"));
        let message = message.replace("indexs", "indices");
        findings.push(Finding::error(message).repair("write them as whole numbers"));
    }
    references(document, findings);
    images(document, findings, facts);
}

/// Removes `null`. A list of numbers with a hole in it is of no use, so it goes as a whole.
fn remove_empty(json: &mut Value, removed: &mut usize) {
    match json {
        Value::Object(object) => {
            let before = object.len();
            object.retain(|key, value| {
                let numbers = value
                    .as_array()
                    .is_some_and(|l| l.contains(&Value::Null) && l.iter().any(Value::is_number));
                let is_list_of_indices = matches!(key.as_str(), "children" | "joints" | "nodes" | "bones");
                key == "extras" || !(value.is_null() || numbers && !is_list_of_indices)
            });
            *removed += before - object.len();
            object.iter_mut().filter(|(key, _)| *key != "extras").for_each(|(_, v)| remove_empty(v, removed));
        }
        Value::Array(list) => list.iter_mut().for_each(|value| remove_empty(value, removed)),
        _ => {}
    }
}

/// Turns `3.0` into `3` wherever glTF wants a whole number.
fn make_whole(json: &mut Value, changed: &mut usize) {
    const KEYS: [&str; 30] = [
        "attributes",
        "buffer",
        "bufferView",
        "byteLength",
        "byteOffset",
        "byteStride",
        "children",
        "componentType",
        "count",
        "index",
        "indices",
        "input",
        "inverseBindMatrices",
        "joints",
        "magFilter",
        "material",
        "mesh",
        "minFilter",
        "mode",
        "node",
        "nodes",
        "output",
        "sampler",
        "scene",
        "skeleton",
        "skin",
        "source",
        "texCoord",
        "wrapS",
        "wrapT",
    ];
    fn fix(value: &mut Value, changed: &mut usize) {
        match value {
            Value::Number(n) if n.is_f64() => {
                if let Some(whole) = n.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9e15) {
                    *value = (whole as i64).into();
                    *changed += 1;
                }
            }
            Value::Array(list) => list.iter_mut().filter(|v| v.is_f64()).for_each(|v| fix(v, changed)),
            _ => {}
        }
    }
    match json {
        Value::Object(object) => {
            for (key, value) in object.iter_mut().filter(|(key, _)| *key != "extras") {
                if KEYS.contains(&key.as_str()) {
                    fix(value, changed);
                }
                if key == "attributes" {
                    value.as_object_mut().into_iter().flatten().for_each(|(_, v)| fix(v, changed));
                }
                make_whole(value, changed);
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|value| make_whole(value, changed)),
        _ => {}
    }
}

/// Removes a reference that leads nowhere. Exporters often write -1 for "none".
fn check_reference(json: &mut Value, key: &str, length: usize, broken: &mut usize) {
    let Some(object) = json.as_object_mut() else { return };
    if object.get(key).is_some_and(|v| number(v).is_none_or(|i| i >= length)) {
        object.shift_remove(key);
        *broken += 1;
    }
}

fn references(document: &mut Document, findings: &mut Vec<Finding>) {
    let length = |key: &str| document.list(key).len();
    let nodes = length("nodes");
    let lists = [
        ("nodes", "mesh", length("meshes")),
        ("nodes", "skin", length("skins")),
        ("skins", "skeleton", nodes),
        ("skins", "inverseBindMatrices", length("accessors")),
        ("textures", "source", length("images")),
        ("textures", "sampler", length("samplers")),
    ];
    let (materials, scenes) = (length("materials"), length("scenes"));
    let mut broken = 0;
    for (list, key, length) in lists {
        for entry in each(&mut document.json, list) {
            check_reference(entry, key, length, &mut broken);
        }
    }
    check_reference(&mut document.json, "scene", scenes, &mut broken);
    for mesh in each(&mut document.json, "meshes") {
        for primitive in each(mesh, "primitives") {
            check_reference(primitive, "material", materials, &mut broken);
        }
    }
    // Each node may hang from one other node, and never from itself.
    let mut attached = vec![false; nodes];
    // The topmost node above each, or one on the way to it. Walking up again and again would
    // take forever in a very long chain.
    let mut tops: Vec<usize> = (0..nodes).collect();
    let mut tangled = 0;
    for i in 0..nodes {
        let Some(children) = document.json["nodes"][i].get_mut("children").and_then(Value::as_array_mut)
        else {
            continue;
        };
        children.retain(|child| {
            let Some(child) = number(child).filter(|c| *c < nodes) else {
                broken += 1;
                return false;
            };
            let mut top = i;
            while tops[top] != top {
                tops[top] = tops[tops[top]];
                top = tops[top];
            }
            if attached[child] || top == child {
                tangled += 1;
                return false;
            }
            (attached[child], tops[child]) = (true, i);
            true
        });
        if children.is_empty()
            && let Some(node) = document.json["nodes"][i].as_object_mut()
        {
            node.shift_remove("children");
        }
    }
    for scene in each(&mut document.json, "scenes") {
        if let Some(roots) = scene.get_mut("nodes").and_then(Value::as_array_mut) {
            let before = roots.len();
            roots.retain(|root| number(root).is_some_and(|root| root < nodes));
            broken += before - roots.len();
        }
    }
    if broken > 0 {
        let message = format!("{} to parts that do not exist", count(broken, "reference"));
        findings.push(Finding::error(message).repair("remove them"));
    }
    if tangled > 0 {
        let message = format!("{} attached in two places or in a circle", count(tangled, "node"));
        findings.push(Finding::error(message).repair("keep the first place"));
    }
    let lost = |skin: &&Value| {
        let joints = skin["joints"].as_array();
        joints.is_none_or(|j| j.is_empty() || j.iter().any(|j| number(j).is_none_or(|j| j >= nodes)))
    };
    let lost = document.list("skins").iter().filter(lost).count();
    if lost > 0 {
        let message =
            format!("{} with bones that do not exist, so the mesh cannot move right", count(lost, "skin"));
        findings.push(Finding::error(message));
    }
}

fn mime_type(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Jpeg => "image/jpeg",
        ImageFormat::WebP => "image/webp",
        _ => "image/png",
    }
}

fn images(document: &mut Document, findings: &mut Vec<Finding>, facts: &mut Facts) {
    let count_images = document.list("images").len();
    let read = |i: usize| -> Result<(ImageFormat, u32, u32), String> {
        let bytes = document.image(i).ok_or("its data is missing")?;
        let format = image::guess_format(bytes).map_err(|_| "its format is not known")?;
        let image = image::load_from_memory_with_format(bytes, format).map_err(|_| "it is damaged")?;
        Ok((format, image.width(), image.height()))
    };
    let results: Vec<_> = (0..count_images).into_par_iter().map(read).collect();
    facts.images = count_images;
    let (mut mislabeled, mut dead) = (0, vec![false; count_images]);
    for (i, result) in results.into_iter().enumerate() {
        let image = &mut document.json["images"][i];
        let name = image["name"].as_str().map_or(format!("number {i}"), |name| format!("{name:?}"));
        match result {
            Ok((format, width, height)) => {
                facts.largest_image = facts.largest_image.max(width).max(height);
                facts.image_memory += width as u64 * height as u64 * 4;
                if image["mimeType"] != mime_type(format) {
                    image["mimeType"] = mime_type(format).into();
                    mislabeled += 1;
                }
            }
            Err(_) if image["uri"].is_string() => {
                findings.push(Finding::error(format!(
                    "the image {name} is a separate file, which is not in this one"
                )));
            }
            // KTX2 is a valid format that this crate cannot read.
            Err(_) if image["mimeType"] == "image/ktx2" => {}
            Err(why) => {
                dead[i] = true;
                let finding = Finding::error(format!("the image {name} cannot be read: {why}"));
                findings
                    .push(finding.repair("remove it, so that programs show plain color instead of failing"));
            }
        }
    }
    if mislabeled > 0 {
        let message = format!("{} labeled as the wrong kind of file", count(mislabeled, "image"));
        findings.push(Finding::error(message).repair("correct the label"));
    }
    remove_dead_images(document, findings, &dead);
}

fn remove_dead_images(document: &mut Document, findings: &mut Vec<Finding>, dead: &[bool]) {
    let is_dead = |v: &Value| number(v).is_none_or(|i| dead.get(i).is_none_or(|dead| *dead));
    for texture in each(&mut document.json, "textures") {
        if let Some(texture) = texture.as_object_mut()
            && texture.get("source").is_some_and(&is_dead)
        {
            texture.shift_remove("source");
        }
    }
    let works = |t: &Value| t["source"].is_number() || t["extensions"].is_object();
    let works: Vec<bool> = document.list("textures").iter().map(works).collect();
    let broken = |v: &Value| number(v).is_none_or(|t| !works.get(t).unwrap_or(&false));
    let mut lost = 0;
    fn clean(json: &mut Value, broken: &dyn Fn(&Value) -> bool, lost: &mut usize) {
        let Some(object) = json.as_object_mut() else { return };
        let before = object.len();
        object
            .retain(|key, value| !(key.ends_with("Texture") && value.is_object() && broken(&value["index"])));
        *lost += before - object.len();
        object.iter_mut().filter(|(key, _)| *key != "extras").for_each(|(_, v)| clean(v, broken, lost));
    }
    for material in each(&mut document.json, "materials") {
        clean(material, &broken, &mut lost);
    }
    if let Some(old) = document.json.pointer_mut("/extensions/VRM") {
        for material in each(old, "materialProperties") {
            if let Some(textures) = material.get_mut("textureProperties").and_then(Value::as_object_mut) {
                let before = textures.len();
                textures.retain(|_, texture| !broken(texture));
                lost += before - textures.len();
            }
        }
        if let Some(meta) = old.get_mut("meta").and_then(Value::as_object_mut)
            && meta.get("texture").is_some_and(&broken)
        {
            // -1 is how old files say that there is no portrait.
            if meta["texture"] != -1 {
                lost += 1;
            }
            meta.shift_remove("texture");
        }
    }
    if let Some(meta) = document.json.pointer_mut("/extensions/VRMC_vrm/meta").and_then(Value::as_object_mut)
        && meta.get("thumbnailImage").is_some_and(&is_dead)
    {
        meta.shift_remove("thumbnailImage");
        lost += 1;
    }
    if lost > 0 {
        let message = format!("{} without a usable image", count(lost, "texture reference"));
        findings.push(Finding::error(message).repair("remove them"));
    }
    if dead.contains(&true) && refs::unknown_extension(&document.json).is_none() {
        refs::keep(document, Kind::Image, &dead.iter().map(|dead| !dead).collect::<Vec<_>>());
        refs::drop_unused_views(document);
    }
}

/// Every extension in the file has to be listed at its start.
pub(crate) fn list_extensions(document: &mut Document, findings: &mut Vec<Finding>) {
    let mut found = HashSet::new();
    refs::extensions(&document.json, &mut found);
    let listed = document.list("extensionsUsed");
    let mut missing: Vec<String> =
        found.into_iter().filter(|name| !listed.iter().any(|l| l == name.as_str())).collect();
    if missing.is_empty() {
        return;
    }
    missing.sort();
    let message = format!("the file does not say that it uses {}", crate::names(&missing));
    findings.push(Finding::error(message).repair("add that"));
    if !document.json["extensionsUsed"].is_array() {
        document.json["extensionsUsed"] = json!([]);
    }
    if let Some(list) = document.json["extensionsUsed"].as_array_mut() {
        list.extend(missing.into_iter().map(Value::from));
    }
}
