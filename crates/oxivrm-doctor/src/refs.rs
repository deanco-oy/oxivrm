//! Finds every place in the JSON that points at a texture, image or accessor, so
//! that unused ones can go and the others can move up.

use std::collections::HashSet;

use serde_json::Value;

use crate::file::{Document, number};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Texture,
    Image,
    Accessor,
}

impl Kind {
    pub fn list(self) -> &'static str {
        match self {
            Kind::Texture => "textures",
            Kind::Image => "images",
            Kind::Accessor => "accessors",
        }
    }
}

/// Extensions whose references are all found by [`visit`].
fn known(extension: &str) -> bool {
    extension.starts_with("KHR_materials_")
        || matches!(
            extension,
            "VRM"
                | "VRMC_vrm"
                | "VRMC_vrm_animation"
                | "VRMC_materials_mtoon"
                | "VRMC_materials_hdr_emissiveMultiplier"
                | "VRMC_springBone"
                | "VRMC_springBone_extended_collider"
                | "VRMC_springBone_limit"
                | "VRMC_node_constraint"
                | "KHR_texture_transform"
                | "KHR_texture_basisu"
                | "EXT_texture_webp"
                | "EXT_texture_avif"
                | "KHR_mesh_quantization"
                | "KHR_lights_punctual"
                | "KHR_xmp_json_ld"
        )
}

/// The names of all extensions that hold data, at any level.
pub(crate) fn extensions(json: &Value, found: &mut HashSet<String>) {
    match json {
        Value::Object(object) => {
            for (key, value) in object.iter().filter(|(key, _)| *key != "extras") {
                if key == "extensions" {
                    found.extend(value.as_object().into_iter().flatten().map(|(name, _)| name.clone()));
                }
                extensions(value, found);
            }
        }
        Value::Array(list) => list.iter().for_each(|value| extensions(value, found)),
        _ => {}
    }
}

/// An extension that may point at things in ways this crate does not know.
pub(crate) fn unknown_extension(json: &Value) -> Option<String> {
    let mut found = HashSet::new();
    extensions(json, &mut found);
    found.into_iter().filter(|name| !known(name)).min()
}

/// The entries of a list, to change them. Unlike `json[key]`, this never adds the list.
pub(crate) fn each<'a>(json: &'a mut Value, key: &str) -> impl Iterator<Item = &'a mut Value> {
    json.get_mut(key).and_then(Value::as_array_mut).into_iter().flatten()
}

fn values<'a>(json: &'a mut Value, key: &str) -> impl Iterator<Item = &'a mut Value> {
    json.get_mut(key).and_then(Value::as_object_mut).into_iter().flatten().map(|(_, value)| value)
}

/// Calls `f` with every reference to a texture, image or accessor.
pub(crate) fn visit(json: &mut Value, f: &mut dyn FnMut(Kind, &mut Value)) {
    for material in each(json, "materials") {
        visit_textures(material, f);
    }
    for texture in each(json, "textures") {
        texture.get_mut("source").into_iter().for_each(|v| f(Kind::Image, v));
        for extension in values(texture, "extensions") {
            extension.get_mut("source").into_iter().for_each(|v| f(Kind::Image, v));
        }
    }
    for mesh in each(json, "meshes") {
        for primitive in each(mesh, "primitives") {
            values(primitive, "attributes").for_each(|v| f(Kind::Accessor, v));
            primitive.get_mut("indices").into_iter().for_each(|v| f(Kind::Accessor, v));
            for target in each(primitive, "targets") {
                target.as_object_mut().into_iter().flatten().for_each(|(_, v)| f(Kind::Accessor, v));
            }
        }
    }
    for skin in each(json, "skins") {
        skin.get_mut("inverseBindMatrices").into_iter().for_each(|v| f(Kind::Accessor, v));
    }
    for animation in each(json, "animations") {
        for sampler in each(animation, "samplers") {
            sampler.get_mut("input").into_iter().for_each(|v| f(Kind::Accessor, v));
            sampler.get_mut("output").into_iter().for_each(|v| f(Kind::Accessor, v));
        }
    }
    if let Some(old) = json.pointer_mut("/extensions/VRM") {
        for material in each(old, "materialProperties") {
            values(material, "textureProperties").for_each(|v| f(Kind::Texture, v));
        }
        old.pointer_mut("/meta/texture").into_iter().for_each(|v| f(Kind::Texture, v));
    }
    let portrait = json.pointer_mut("/extensions/VRMC_vrm/meta/thumbnailImage");
    portrait.into_iter().for_each(|v| f(Kind::Image, v));
}

fn visit_textures(json: &mut Value, f: &mut dyn FnMut(Kind, &mut Value)) {
    for (key, value) in json.as_object_mut().into_iter().flatten().filter(|(key, _)| *key != "extras") {
        if key.ends_with("Texture")
            && let Some(index) = value.get_mut("index")
        {
            f(Kind::Texture, index);
        }
        visit_textures(value, f);
    }
}

/// Which entries of a list are pointed at.
pub(crate) fn used(document: &mut Document, kind: Kind) -> Vec<bool> {
    let mut used = vec![false; document.list(kind.list()).len()];
    visit(&mut document.json, &mut |k, value| {
        let index = number(value).filter(|_| k == kind);
        if let Some(slot) = index.and_then(|i| used.get_mut(i)) {
            *slot = true;
        }
    });
    used
}

/// Points references elsewhere: `to[i]` replaces `i`.
pub(crate) fn redirect(document: &mut Document, kind: Kind, to: &[usize]) {
    visit(&mut document.json, &mut |k, value| {
        if let Some(new) = number(value).filter(|_| k == kind).and_then(|i| to.get(i)) {
            *value = (*new).into();
        }
    });
}

/// Removes the entries of a list that are not kept. Nothing may point at them.
pub(crate) fn keep(document: &mut Document, kind: Kind, kept: &[bool]) {
    let mut next = 0;
    let new = kept.iter().map(|kept| {
        next += usize::from(*kept);
        next.saturating_sub(1)
    });
    redirect(document, kind, &new.collect::<Vec<_>>());
    retain(&mut document.json, kind.list(), kept);
}

/// Removes entries from a list. An empty list is not valid glTF, so it goes too.
fn retain(json: &mut Value, key: &str, kept: &[bool]) {
    let Some(list) = json.get_mut(key).and_then(Value::as_array_mut) else { return };
    let mut kept = kept.iter();
    list.retain(|_| *kept.next().unwrap_or(&true));
    if list.is_empty()
        && let Some(root) = json.as_object_mut()
    {
        root.shift_remove(key);
    }
}

/// Calls `f` with every reference to a buffer view.
fn visit_views(json: &mut Value, f: &mut dyn FnMut(&mut Value)) {
    for accessor in each(json, "accessors") {
        accessor.get_mut("bufferView").into_iter().for_each(&mut *f);
        for part in ["/sparse/indices/bufferView", "/sparse/values/bufferView"] {
            accessor.pointer_mut(part).into_iter().for_each(&mut *f);
        }
    }
    for image in each(json, "images") {
        image.get_mut("bufferView").into_iter().for_each(&mut *f);
    }
}

/// Removes buffer views that nothing points at.
pub(crate) fn drop_unused_views(document: &mut Document) {
    let mut kept = vec![false; document.views.len()];
    visit_views(&mut document.json, &mut |value| {
        if let Some(slot) = number(value).and_then(|i| kept.get_mut(i)) {
            *slot = true;
        }
    });
    if !kept.contains(&false) {
        return;
    }
    let mut next = 0;
    let mut new = Vec::with_capacity(kept.len());
    for kept in &kept {
        new.push(next);
        next += usize::from(*kept);
    }
    visit_views(&mut document.json, &mut |value| {
        if let Some(new) = number(value).and_then(|i| new.get(i)) {
            *value = (*new).into();
        }
    });
    retain(&mut document.json, "bufferViews", &kept);
    let mut kept = kept.iter();
    document.views.retain(|_| *kept.next().unwrap_or(&true));
}
