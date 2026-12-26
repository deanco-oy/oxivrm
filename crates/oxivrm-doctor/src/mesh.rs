//! Checks the numbers that the meshes are made of.

use std::collections::{BTreeMap, HashMap};

use rayon::prelude::*;
use serde_json::Value;

use crate::{
    Facts, Finding, count,
    file::{Document, list, number},
    refs::{self, Kind},
};

/// What one reading of an accessor shows.
struct Data {
    count: usize,
    width: usize,
    /// Elements that hold NaN or infinity.
    broken: Vec<usize>,
    /// The smallest and largest value of each component.
    range: Vec<[f64; 2]>,
}

struct Part {
    mesh: usize,
    primitive: usize,
    attributes: BTreeMap<String, usize>,
    indices: Option<usize>,
    targets: Vec<usize>,
    target_count: usize,
    /// Whether it is a list of triangles, and not of lines or points.
    triangles: bool,
}

const VERTICES: u64 = 34962;
const INDICES: u64 = 34963;

pub(crate) fn examine(document: &mut Document, findings: &mut Vec<Finding>, facts: &mut Facts) {
    let used = refs::used(document, Kind::Accessor);
    let read = |i: usize| if used[i] { read(document, i) } else { None };
    let data: Vec<Option<Data>> = (0..used.len()).into_par_iter().map(read).collect();
    let parts = parts(document);
    facts.parts = parts.len();
    let mut changed = false;
    missing(document, findings, &parts, &data);
    let holes = broken_numbers(document, findings, &parts, &data, &mut changed);
    triangles(document, findings, facts, &parts, &data, &holes, &mut changed);
    weights(document, findings, &parts, &mut changed);
    bounds(document, findings, &parts, &data);
    if changed && refs::unknown_extension(&document.json).is_none() {
        refs::drop_unused_views(document);
    }
}

fn read(document: &Document, index: usize) -> Option<Data> {
    let (width, numbers) = (document.layout(index)?.width, document.numbers(index)?);
    let mut data = Data {
        count: numbers.len() / width,
        width,
        broken: Vec::new(),
        range: vec![[f64::MAX, f64::MIN]; width],
    };
    for (i, element) in numbers.chunks_exact(width).enumerate() {
        if element.iter().any(|v| !v.is_finite()) {
            data.broken.push(i);
        }
        for (range, value) in data.range.iter_mut().zip(element) {
            // The repair turns broken numbers into zeros.
            let value = if value.is_finite() { *value } else { 0.0 };
            *range = [range[0].min(value), range[1].max(value)];
        }
    }
    Some(data)
}

fn parts(document: &Document) -> Vec<Part> {
    let mut parts = Vec::new();
    for (m, mesh) in document.list("meshes").iter().enumerate() {
        for (p, primitive) in list(mesh, "primitives").iter().enumerate() {
            let entries = |json: &Value| {
                let entries = json.as_object().cloned().unwrap_or_default();
                entries.into_iter().map(|(name, v)| (name, number(&v).unwrap_or(usize::MAX)))
            };
            let targets = list(primitive, "targets");
            parts.push(Part {
                mesh: m,
                primitive: p,
                attributes: entries(&primitive["attributes"]).collect(),
                indices: primitive.get("indices").map(|v| number(v).unwrap_or(usize::MAX)),
                targets: targets.iter().flat_map(entries).map(|(_, accessor)| accessor).collect(),
                target_count: targets.len(),
                triangles: primitive["mode"].as_u64().unwrap_or(4) == 4,
            });
        }
    }
    parts
}

fn mesh_names(document: &Document, meshes: impl Iterator<Item = usize>) -> String {
    let name = |m: usize| match document.list("meshes")[m]["name"].as_str() {
        Some(name) if !name.is_empty() => format!("{name:?}"),
        _ => format!("number {m}"),
    };
    crate::names(&meshes.map(name).collect::<Vec<_>>())
}

/// Data that is not in the file, or does not fit the other data of its mesh.
fn missing(document: &Document, findings: &mut Vec<Finding>, parts: &[Part], data: &[Option<Data>]) {
    let count = |accessor: &usize| data.get(*accessor)?.as_ref().map(|d| d.count);
    let incomplete = |part: &&Part| {
        let vertices = part.attributes.get("POSITION").and_then(count);
        let same = part.attributes.values().chain(&part.targets).all(|a| count(a) == vertices);
        vertices.is_none() || !same || part.indices.is_some_and(|i| count(&i).is_none())
    };
    let bad: Vec<usize> = parts.iter().filter(incomplete).map(|p| p.mesh).collect();
    if !bad.is_empty() {
        let names = mesh_names(document, bad.into_iter());
        findings
            .push(Finding::error(format!("some data of these meshes is missing or does not fit: {names}")));
    }
    let uneven =
        parts.windows(2).filter(|p| p[0].mesh == p[1].mesh && p[0].target_count != p[1].target_count);
    let uneven: Vec<usize> = uneven.map(|p| p[0].mesh).collect();
    if !uneven.is_empty() {
        let names = mesh_names(document, uneven.into_iter());
        let message = format!("the parts of these meshes do not have the same face and body shapes: {names}");
        findings.push(Finding::warning(message));
    }
}

/// Replaces the data of an accessor.
fn store(document: &mut Document, accessor: usize, bytes: Vec<u8>, target: u64) {
    let count = bytes.len() / document.layout(accessor).map_or(1, |l| l.size());
    let view = document.add_view(bytes, Some(target));
    if let Some(json) = document.json["accessors"][accessor].as_object_mut() {
        json.insert("bufferView".into(), view.into());
        json.insert("count".into(), count.into());
        json.shift_remove("byteOffset");
        json.shift_remove("sparse");
    }
}

/// Zeroes NaN and infinity. Returns the vertices without a position, by accessor.
fn broken_numbers(
    document: &mut Document,
    findings: &mut Vec<Finding>,
    parts: &[Part],
    data: &[Option<Data>],
    changed: &mut bool,
) -> HashMap<usize, Vec<usize>> {
    let mut total = 0;
    for (i, data) in data.iter().enumerate() {
        let Some(data) = data.as_ref().filter(|d| !d.broken.is_empty()) else { continue };
        let Some(mut bytes) = document.accessor(i) else { continue };
        for element in &data.broken {
            let element = &mut bytes[element * data.width * 4..][..data.width * 4];
            for value in element.as_chunks_mut::<4>().0 {
                if !f32::from_le_bytes(*value).is_finite() {
                    *value = [0; 4];
                }
            }
        }
        total += data.broken.len();
        store(document, i, bytes, VERTICES);
        *changed = true;
    }
    if total > 0 {
        let message = format!("{} with NaN or infinite numbers", count(total, "mesh value"));
        findings
            .push(Finding::error(message).repair("set them to zero, and remove triangles without a place"));
    }
    let positions = parts.iter().filter_map(|p| p.attributes.get("POSITION"));
    let broken =
        |i: &usize| Some((*i, data.get(*i)?.as_ref()?.broken.clone())).filter(|(_, b)| !b.is_empty());
    positions.filter_map(broken).collect()
}

/// Removes triangles that use vertices that do not exist.
fn triangles(
    document: &mut Document,
    findings: &mut Vec<Finding>,
    facts: &mut Facts,
    parts: &[Part],
    data: &[Option<Data>],
    holes: &HashMap<usize, Vec<usize>>,
    changed: &mut bool,
) {
    let (mut removed, mut incomplete) = (0, 0);
    for part in parts {
        let Some(position) = part.attributes.get("POSITION") else { continue };
        let Some(vertices) = data.get(*position).and_then(|d| d.as_ref()).map(|d| d.count) else { continue };
        let Some(accessor) = part.indices else {
            facts.triangles += if part.triangles { vertices / 3 } else { 0 };
            continue;
        };
        let Some(range) = data.get(accessor).and_then(|d| d.as_ref()) else { continue };
        if !part.triangles {
            continue;
        }
        facts.triangles += range.count / 3;
        let holes = holes.get(position).map_or(&[][..], Vec::as_slice);
        let too_large = range.count > 0 && range.range[0][1] >= vertices as f64;
        if !too_large && holes.is_empty() && range.count % 3 == 0 {
            continue;
        }
        let (Some(layout), Some(bytes)) = (document.layout(accessor), document.accessor(accessor)) else {
            continue;
        };
        let size = layout.component_size();
        let index = |b: &[u8]| b.iter().rev().fold(0usize, |sum, byte| sum << 8 | *byte as usize);
        let fits = |t: &&[u8]| {
            t.chunks_exact(size).map(index).all(|i| i < vertices && holes.binary_search(&i).is_err())
        };
        let kept: Vec<u8> = bytes.chunks_exact(size * 3).filter(fits).flatten().copied().collect();
        removed += range.count / 3 - kept.len() / size / 3;
        incomplete += usize::from(range.count % 3 != 0);
        // Another mesh may use the same list with other vertices, so this one gets its own.
        let copy = document.json["accessors"][accessor].clone();
        let Some(accessors) = document.json["accessors"].as_array_mut() else { continue };
        accessors.push(copy);
        let new = accessors.len() - 1;
        for key in ["min", "max"] {
            accessors[new].as_object_mut().map(|a| a.shift_remove(key));
        }
        store(document, new, kept, INDICES);
        document.json["meshes"][part.mesh]["primitives"][part.primitive]["indices"] = new.into();
        *changed = true;
    }
    if removed > 0 {
        let message = format!("{} with vertices that do not exist", count(removed, "triangle"));
        findings.push(Finding::error(message).repair("remove them"));
    }
    if incomplete > 0 {
        let message = format!("{} ending in half a triangle", count(incomplete, "mesh part"));
        findings.push(Finding::error(message).repair("remove the rest of it"));
    }
}

/// How much each bone pulls at a vertex. The shares have to add up to 1.
fn weights(document: &mut Document, findings: &mut Vec<Finding>, parts: &[Part], changed: &mut bool) {
    // Accessors for joints and weights, and the number of joints that the skin has.
    let mut jobs: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut more = 0;
    for node in document.list("nodes") {
        let (Some(mesh), Some(skin)) = (number(&node["mesh"]), number(&node["skin"])) else { continue };
        let Some(skin) = document.list("skins").get(skin) else { continue };
        for part in parts.iter().filter(|p| p.mesh == mesh) {
            more += usize::from(part.attributes.contains_key("JOINTS_1"));
            if let (Some(j), Some(w)) = (part.attributes.get("JOINTS_0"), part.attributes.get("WEIGHTS_0")) {
                let joints = list(skin, "joints").len();
                jobs.entry((*j, *w)).and_modify(|n| *n = joints.min(*n)).or_insert(joints);
            }
        }
    }
    // With more than four bones per vertex, the shares only add up across both sets.
    if more > 0 {
        let message = "some vertices follow more than four bones. Many programs use only the first four";
        findings.push(Finding::note(message));
        return;
    }
    let (mut uneven, mut lost) = (0, 0);
    for ((joints_at, weights_at), count) in jobs {
        let floats = document.layout(weights_at).is_some_and(|l| l.component == 5126 && l.width == 4);
        // A skin without joints has a finding of its own, and nothing can hold the vertices.
        if count == 0 {
            continue;
        }
        let (Some(mut joints), Some(mut weights)) =
            (document.numbers(joints_at), document.numbers(weights_at))
        else {
            continue;
        };
        if !floats || joints.len() != weights.len() {
            continue;
        }
        let (mut fix_joints, mut fix_weights) = (false, false);
        for (joints, weights) in joints.as_chunks_mut::<4>().0.iter_mut().zip(weights.as_chunks_mut::<4>().0)
        {
            for (joint, weight) in joints.iter_mut().zip(weights.iter_mut()) {
                if *joint >= count as f64 {
                    lost += usize::from(*weight > 0.0);
                    (*joint, *weight) = (0.0, 0.0);
                    (fix_joints, fix_weights) = (true, true);
                }
                if *weight < 0.0 {
                    *weight = 0.0;
                    fix_weights = true;
                }
            }
            let sum: f64 = weights.iter().sum();
            if (sum - 1.0).abs() > 0.01 {
                match sum > 1e-6 {
                    true => weights.iter_mut().for_each(|w| *w /= sum),
                    // What common renderers do with a vertex that no bone holds.
                    false => weights.copy_from_slice(&[1.0, 0.0, 0.0, 0.0]),
                }
                uneven += 1;
                fix_weights = true;
            }
        }
        if fix_weights {
            let bytes = weights.iter().flat_map(|w| (*w as f32).to_le_bytes()).collect();
            store(document, weights_at, bytes, VERTICES);
        }
        if fix_joints {
            let wide = document.layout(joints_at).is_some_and(|l| l.component_size() == 2);
            let write = |j: &f64| if wide { (*j as u16).to_le_bytes().to_vec() } else { vec![*j as u8] };
            store(document, joints_at, joints.iter().flat_map(write).collect(), VERTICES);
        }
        *changed |= fix_weights;
    }
    if lost > 0 {
        let message = format!("{} by bones that the mesh does not have", count(lost, "pull"));
        findings.push(Finding::error(message).repair("leave the vertices to their other bones"));
    }
    if uneven > 0 {
        let message = format!("{} with bone weights that do not add up to 1", count(uneven, "vertex"));
        let message = message.replace("vertexs", "vertices");
        findings.push(Finding::error(message).repair("scale the weights, as most programs do while loading"));
    }
}

/// Programs use the stated size of a mesh to decide whether it is in view.
fn bounds(document: &mut Document, findings: &mut Vec<Finding>, parts: &[Part], data: &[Option<Data>]) {
    let mut accessors: Vec<usize> =
        parts.iter().filter_map(|p| p.attributes.get("POSITION").copied()).collect();
    accessors.sort_unstable();
    accessors.dedup();
    let mut wrong = 0;
    for accessor in accessors {
        let Some(data) = data.get(accessor).and_then(|d| d.as_ref()).filter(|d| d.count > 0) else {
            continue;
        };
        let range = &data.range;
        let size = range.iter().map(|r| r[1] - r[0]).fold(0.0, f64::max);
        let json = &mut document.json["accessors"][accessor];
        let is_close = |key: &str, side: usize| {
            let stated = |i: usize| json.get(key).and_then(|v| v.get(i)).and_then(Value::as_f64);
            range
                .iter()
                .enumerate()
                .all(|(i, r)| stated(i).is_some_and(|v| (v - r[side]).abs() <= size * 1e-3 + 1e-6))
        };
        if !(is_close("min", 0) && is_close("max", 1)) {
            json["min"] = range.iter().map(|r| r[0]).collect::<Vec<_>>().into();
            json["max"] = range.iter().map(|r| r[1]).collect::<Vec<_>>().into();
            wrong += 1;
        }
    }
    if wrong > 0 {
        let message = format!(
            "{} without its right size, so parts can vanish at the screen's edge",
            count(wrong, "mesh part")
        );
        findings.push(Finding::error(message).repair("measure and write it"));
    }
}
