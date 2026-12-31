//! Writes the VRM file.

use std::collections::{BTreeMap, HashMap, HashSet};

use oxivrm::{
    Bone,
    glam::{Mat3, Mat4, Vec3},
};
use serde_json::{Map, Value, json};

use super::{
    AvatarOptions, ConvertedAvatar, DESCRIPTOR,
    face::{self, Face},
    look,
    model::Mesh,
    picture::Pictures,
    project::{
        FILTER, Import, Project, RENDERER, Reference, SKINNED, float, is_on, list, reference, rotation,
        vector,
    },
    rig::{Rig, Tree},
    swing::{self, At},
};
use crate::{Error, names::Bones};

/// How large the meshes may get.
const MAX_SIZE: usize = 1 << 30;

/// Bones that every VRM avatar needs.
const NEEDED: [Bone; 15] = [
    Bone::Hips,
    Bone::Spine,
    Bone::Head,
    Bone::LeftUpperArm,
    Bone::LeftLowerArm,
    Bone::LeftHand,
    Bone::RightUpperArm,
    Bone::RightLowerArm,
    Bone::RightHand,
    Bone::LeftUpperLeg,
    Bone::LeftLowerLeg,
    Bone::LeftFoot,
    Bone::RightUpperLeg,
    Bone::RightLowerLeg,
    Bone::RightFoot,
];

pub fn missing(bones: &Bones) -> Option<Vec<Bone>> {
    let missing: Vec<Bone> = NEEDED.into_iter().filter(|b| !bones.contains_key(b)).collect();
    (!missing.is_empty()).then_some(missing)
}

/// The parts of the file that hold numbers.
#[derive(Default)]
struct Buffer {
    bytes: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Buffer {
    fn view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
        let mut view = json!({"buffer": 0, "byteOffset": self.bytes.len(), "byteLength": bytes.len()});
        if let Some(target) = target {
            view["target"] = json!(target);
        }
        self.bytes.extend_from_slice(bytes);
        self.views.push(view);
        self.views.len() - 1
    }

    fn accessor(&mut self, value: Value) -> usize {
        self.accessors.push(value);
        self.accessors.len() - 1
    }

    fn floats<const N: usize>(&mut self, values: &[[f32; N]], kind: &str, target: Option<u32>) -> usize {
        let bytes: Vec<u8> = values.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.view(&bytes, target);
        self.accessor(json!({"bufferView": view, "componentType": 5126, "count": values.len(), "type": kind}))
    }

    fn indices(&mut self, values: &[u32], points: usize) -> usize {
        let small = points < 65_536;
        let bytes: Vec<u8> = match small {
            true => values.iter().flat_map(|v| (*v as u16).to_le_bytes()).collect(),
            false => values.iter().flat_map(|v| v.to_le_bytes()).collect(),
        };
        let view = self.view(&bytes, Some(34963));
        let kind = if small { 5123 } else { 5125 };
        self.accessor(
            json!({"bufferView": view, "componentType": kind, "count": values.len(), "type": "SCALAR"}),
        )
    }

    /// Vectors of which most are zero.
    fn sparse(&mut self, count: usize, values: &[(u32, Vec3)], bounds: bool) -> usize {
        let mut out = json!({"componentType": 5126, "count": count, "type": "VEC3"});
        if bounds {
            // What is not in the list is zero.
            let zero = if values.len() < count { Vec3::ZERO } else { values[0].1 };
            let low = values.iter().fold(zero, |a, v| a.min(v.1));
            let high = values.iter().fold(zero, |a, v| a.max(v.1));
            (out["min"], out["max"]) = (json!(low.to_array()), json!(high.to_array()));
        }
        if !values.is_empty() {
            let small = count < 65_536;
            let places: Vec<u8> = match small {
                true => values.iter().flat_map(|v| (v.0 as u16).to_le_bytes()).collect(),
                false => values.iter().flat_map(|v| v.0.to_le_bytes()).collect(),
            };
            let moves: Vec<u8> =
                values.iter().flat_map(|v| v.1.to_array()).flat_map(|v| v.to_le_bytes()).collect();
            let (places, moves) = (self.view(&places, None), self.view(&moves, None));
            let kind = if small { 5123 } else { 5125 };
            out["sparse"] = json!({
                "count": values.len(),
                "indices": {"bufferView": places, "componentType": kind},
                "values": {"bufferView": moves},
            });
        }
        self.accessor(out)
    }
}

/// A mesh that is shown.
struct Shown<'a> {
    item: usize,
    value: &'a Value,
    import: std::rc::Rc<Import>,
    mesh: usize,
    materials: Vec<Value>,
    /// Weights that its shapes always have, from 0 to 1.
    weights: Vec<f32>,
}

impl Shown<'_> {
    fn mesh(&self) -> &Mesh {
        &self.import.model.meshes[self.mesh]
    }
}

/// The meshes that are switched on.
fn shown<'a>(rig: &Rig<'a>) -> Vec<Shown<'a>> {
    let mut filters: HashMap<usize, &Value> = HashMap::new();
    rig.parts(FILTER).for_each(|(i, v)| _ = filters.insert(i, &v["m_Mesh"]));
    let simple = rig.parts(RENDERER).filter_map(|(i, v)| Some((i, v, *filters.get(&i)?)));
    let skinned = rig.parts(SKINNED).map(|(i, v)| (i, v, &v["m_Mesh"]));
    let mut out = Vec::new();
    for (item, value, mesh) in skinned.chain(simple) {
        if !rig.items[item].shown || value.get("m_Enabled").is_some_and(|e| !is_on(e)) {
            continue;
        }
        let Some(at) = reference(mesh) else { continue };
        let name = &rig.items[item].name;
        let import = rig.project.import(&at.file);
        let found = import.and_then(|import| Some((*import.meshes.get(&at.id)?, import)));
        let Some((mesh, import)) = found else {
            rig.project.note(format!("the mesh of {name} is missing, or saved in a way that can't be read"));
            continue;
        };
        let weights = list(&value["m_BlendShapeWeights"]).iter();
        out.push(Shown {
            item,
            value,
            mesh,
            import,
            materials: list(&value["m_Materials"]).to_vec(),
            weights: weights.map(|w| (float(w, 0.0) / 100.0).clamp(0.0, 1.0)).collect(),
        });
    }
    out
}

pub fn avatar(
    project: &Project,
    file: &str,
    top: i64,
    name: &str,
    options: &AvatarOptions,
) -> Result<ConvertedAvatar, Error> {
    let objects = project.objects(file);
    let rig = Rig::new(project, &objects, &Tree::new(&objects), top);
    if let Some(missing) = missing(&rig.bones) {
        let names = rig.items.iter().map(|i| i.name.clone()).collect();
        return Err(Error::UnknownSkeleton { missing, names });
    }
    let meshes = shown(&rig);
    if meshes.is_empty() {
        return Err(Error::NoAvatar(project.notes.take()));
    }
    let descriptor = rig.scripts(&DESCRIPTOR).next().map(|(_, v)| v);
    let shapes = |item: usize| {
        let mesh = meshes.iter().find(|m| m.item == item);
        mesh.map_or(Vec::new(), |m| m.mesh().shapes.iter().map(|s| s.name.clone()).collect())
    };
    let faces = face::read(&rig, descriptor, &shapes);
    let swing = swing::read(&rig);

    // Which items become nodes: bones, what swings, what holds meshes, and all above them.
    let mut needed: HashSet<usize> = rig.bones.values().copied().collect();
    needed.extend(&swing.used);
    let mut joints: Vec<Vec<Option<usize>>> = Vec::new();
    for shown in &meshes {
        let found = find_joints(&rig, shown);
        needed.extend(found.iter().flatten());
        if shown.mesh().bones.is_empty() {
            needed.insert(shown.item);
        }
        joints.push(found);
    }
    let below: Vec<usize> = needed.iter().copied().collect();
    for item in below {
        for above in rig.above(item).skip(1) {
            if !needed.insert(above) {
                break;
            }
        }
    }
    let order: Vec<usize> = (0..rig.items.len()).filter(|i| needed.contains(i)).collect();
    let nodes: HashMap<usize, usize> = order.iter().enumerate().map(|(n, i)| (*i, n)).collect();
    let mut tree: Vec<Value> = Vec::new();
    for &item in &order {
        let world = rig.new_world(item);
        let local = rig.items[item].parent.map_or(world, |p| rig.new_world(p).inverse() * world);
        let (_, turn, place) = local.to_scale_rotation_translation();
        let children: Vec<usize> =
            rig.items[item].children.iter().filter_map(|c| nodes.get(c).copied()).collect();
        let mut node = json!({
            "name": rig.items[item].name, "translation": place.to_array(), "rotation": turn.normalize().to_array(),
        });
        if !children.is_empty() {
            node["children"] = json!(children);
        }
        tree.push(node);
    }
    let attach = |tree: &mut Vec<Value>, parent: usize, node: Value| {
        tree.push(node);
        let number = tree.len() - 1;
        match tree[parent].get_mut("children").and_then(Value::as_array_mut) {
            Some(children) => children.push(json!(number)),
            None => tree[parent]["children"] = json!([number]),
        }
        number
    };
    let mut ends = Vec::new();
    for end in &swing.ends {
        let node = json!({"name": format!("{} end", rig.items[end.parent].name), "translation": end.offset.to_array()});
        ends.push(attach(&mut tree, nodes[&end.parent], node));
    }

    let mut out = Writer {
        rig: &rig,
        buffer: Buffer::default(),
        pictures: Pictures::new(project),
        materials: Vec::new(),
        known: HashMap::new(),
        skins: Vec::new(),
        left_out: 0,
    };
    let mut written: Vec<Value> = Vec::new();
    let mut roots = vec![0];
    // For each item with a mesh: its node, and the numbers of its shapes.
    let mut placed: HashMap<usize, (usize, Vec<String>)> = HashMap::new();
    for (shown, joints) in meshes.iter().zip(&joints) {
        let own = shapes(shown.item);
        let used = |shape: &String| {
            options.all_shapes
                || faces.iter().flat_map(|f| &f.binds).any(|b| b.item == shown.item && b.shape == *shape)
        };
        let kept: Vec<String> = own.into_iter().filter(used).collect();
        out.left_out += shown.mesh().shapes.len() - kept.len();
        // One that is shown many times is written each time.
        if out.buffer.bytes.len() > MAX_SIZE {
            return Err(Error::Malformed("Unity package", "the avatar is over 1 GB".into()));
        }
        let Some((mesh, skin)) = out.mesh(shown, joints, &kept, &nodes) else { continue };
        written.push(mesh);
        let mut node = json!({"name": rig.items[shown.item].name, "mesh": written.len() - 1});
        let number = if let Some(skin) = skin {
            node["skin"] = json!(skin);
            tree.push(node);
            roots.push(tree.len() - 1);
            tree.len() - 1
        } else {
            attach(&mut tree, nodes[&shown.item], node)
        };
        placed.entry(shown.item).or_insert((number, kept));
    }
    if written.is_empty() {
        return Err(Error::NoAvatar(project.notes.take()));
    }
    if out.left_out > 0 {
        project.note(format!("left out shapes that no expression uses: {}", out.left_out));
    }

    let title = options.name.clone().unwrap_or_else(|| name.to_owned());
    let humans: Map<String, Value> =
        rig.bones.iter().map(|(bone, item)| (bone.name().to_owned(), json!({"node": nodes[item]}))).collect();
    let authors = match options.authors.is_empty() {
        true => vec!["unknown".to_owned()],
        false => options.authors.clone(),
    };
    let vrm = json!({
        "specVersion": "1.0",
        // Nothing is allowed that nobody said is.
        "meta": {
            "name": title, "authors": authors, "licenseUrl": "https://vrm.dev/licenses/1.0/",
            "avatarPermission": "onlyAuthor", "commercialUsage": "personalNonProfit",
            "creditNotation": "required", "allowRedistribution": false, "modification": "prohibited",
            "allowExcessivelyViolentUsage": false, "allowExcessivelySexualUsage": false,
            "allowPoliticalOrReligiousUsage": false, "allowAntisocialOrHateUsage": false,
        },
        "humanoid": {"humanBones": humans},
        "lookAt": look_at(&rig, descriptor),
        "expressions": expressions(&faces, &placed, &meshes),
    });
    let mut extensions = json!({"VRMC_vrm": vrm});
    let mut used = BTreeMap::from([("VRMC_vrm", ()), ("VRMC_materials_mtoon", ())]);
    if !swing.springs.is_empty() {
        let node = |at: At| match at {
            At::Item(item) => nodes[&item],
            At::End(end) => ends[end],
        };
        let colliders: Vec<Value> = swing
            .colliders
            .iter()
            .map(|(item, shape)| {
                let mut shape = shape.clone();
                shape["node"] = json!(nodes[item]);
                shape
            })
            .collect();
        // Chains with the same colliders share a group.
        let mut groups: Vec<&Vec<usize>> = Vec::new();
        let mut springs = Vec::new();
        for spring in &swing.springs {
            let joints: Vec<Value> = spring
                .joints
                .iter()
                .map(|j| {
                    let mut joint = j.settings.clone();
                    joint["node"] = json!(node(j.at));
                    joint
                })
                .collect();
            let mut value = json!({"name": spring.name, "joints": joints});
            if !spring.hits.is_empty() {
                let group = groups.iter().position(|g| **g == spring.hits).unwrap_or_else(|| {
                    groups.push(&spring.hits);
                    groups.len() - 1
                });
                value["colliderGroups"] = json!([group]);
            }
            springs.push(value);
        }
        let mut value = json!({"specVersion": "1.0", "springs": springs});
        if !colliders.is_empty() {
            value["colliders"] = json!(colliders);
            value["colliderGroups"] = groups.iter().map(|g| json!({"colliders": g})).collect();
        }
        extensions["VRMC_springBone"] = value;
        used.insert("VRMC_springBone", ());
    }

    let Writer { mut buffer, pictures, materials, skins, .. } = out;
    let mut images = Vec::new();
    for (name, kind, content) in &pictures.images {
        let view = buffer.view(content, None);
        images.push(json!({"name": name, "mimeType": kind, "bufferView": view}));
    }
    let textures: Vec<Value> = (0..images.len()).map(|i| json!({"source": i, "sampler": i})).collect();
    let mut json = json!({
        "asset": {"version": "2.0", "generator": concat!("oxivrm-convert ", env!("CARGO_PKG_VERSION"))},
        "scene": 0, "scenes": [{"nodes": roots}], "nodes": tree, "meshes": written, "materials": materials,
        "accessors": buffer.accessors, "bufferViews": buffer.views,
        "buffers": [{"byteLength": buffer.bytes.len().next_multiple_of(4)}], "extensions": extensions,
    });
    for (key, list) in
        [("skins", skins), ("images", images), ("textures", textures), ("samplers", pictures.samplers)]
    {
        if !list.is_empty() {
            json[key] = json!(list);
        }
    }
    readable(&mut json);
    let text = json.to_string();
    for name in [
        "KHR_texture_transform",
        "KHR_materials_emissive_strength",
        "VRMC_springBone_limit",
        "VRMC_springBone_extended_collider",
    ] {
        if text.contains(&format!("\"{name}\":")) {
            used.insert(name, ());
        }
    }
    json["extensionsUsed"] = json!(used.keys().collect::<Vec<_>>());
    Ok(ConvertedAvatar { name: title, vrm: pack(&json, buffer.bytes)?, notes: project.notes.take() })
}

/// Numbers that got too large, as in damaged files, are written as `null`, which nothing can read.
fn readable(json: &mut Value) {
    match json {
        Value::Null => *json = json!(0.0),
        Value::Array(list) => list.iter_mut().for_each(readable),
        Value::Object(map) => map.values_mut().for_each(readable),
        _ => {}
    }
}

/// One file of the JSON and the numbers.
fn pack(json: &Value, mut bytes: Vec<u8>) -> Result<Vec<u8>, Error> {
    let mut text = json.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    let size = |n: usize| {
        u32::try_from(n).map_err(|_| Error::Malformed("Unity package", "the avatar is over 4 GB".into()))
    };
    let mut out = Vec::with_capacity(28 + text.len() + bytes.len());
    out.extend(b"glTF\x02\0\0\0");
    out.extend(size(28 + text.len() + bytes.len())?.to_le_bytes());
    out.extend(size(text.len())?.to_le_bytes());
    out.extend(b"JSON");
    out.extend(text);
    out.extend(size(bytes.len())?.to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(bytes);
    Ok(out)
}

/// The item for each bone of a mesh. Its renderer lists them, but maybe in another order.
fn find_joints(rig: &Rig, shown: &Shown) -> Vec<Option<usize>> {
    let listed: Vec<Option<usize>> = list(&shown.value["m_Bones"]).iter().map(|b| rig.item(b)).collect();
    let bones = &shown.mesh().bones;
    let named = |name: &str| {
        let mut all = listed.iter().flatten().filter(|i| rig.items[**i].name == name);
        all.next().copied().filter(|_| all.next().is_none())
    };
    let find = |(i, bone): (usize, &super::model::Bone)| {
        let same = if listed.len() == bones.len() { listed[i] } else { None };
        same.filter(|s| rig.items[*s].name == bone.name).or_else(|| named(&bone.name)).or(same)
    };
    bones.iter().enumerate().map(find).collect()
}

struct Writer<'a> {
    rig: &'a Rig<'a>,
    buffer: Buffer,
    pictures: Pictures<'a>,
    materials: Vec<Value>,
    known: HashMap<Reference, usize>,
    skins: Vec<Value>,
    left_out: usize,
}

/// A corner that several triangles may share: its point, normal and place in the picture.
type Key = (u32, [u32; 3], [u32; 2]);

impl Writer<'_> {
    fn material(&mut self, value: &Value, shown: &Shown) -> usize {
        let at = reference(value).unwrap_or_default();
        if let Some(known) = self.known.get(&at) {
            return *known;
        }
        let project = self.rig.project;
        let mut found = look::material(project, &at.file, &mut self.pictures);
        if found.is_none() {
            // It may be inside a model.
            let import = project.import(&at.file).unwrap_or_else(|| shown.import.clone());
            let name = import.materials.get(&at.id).cloned().unwrap_or_default();
            let paint = import.model.paints.get(&name);
            let picture = paint.and_then(|p| p.picture.as_ref()).and_then(|p| self.pictures.named(p));
            let color = match paint {
                // Pictures already have the color.
                Some(paint) if picture.is_none() => paint.color.extend(paint.opacity).to_array(),
                _ => [1.0; 4],
            };
            if paint.is_none() {
                project.note(format!("a material of {} is missing", self.rig.items[shown.item].name));
            }
            found = Some(look::plain(&name, color, picture));
        }
        self.materials.extend(found);
        self.known.insert(at, self.materials.len() - 1);
        self.materials.len() - 1
    }

    /// Writes a mesh, and its skin if it has one.
    fn mesh(
        &mut self,
        shown: &Shown,
        joints: &[Option<usize>],
        kept: &[String],
        nodes: &HashMap<usize, usize>,
    ) -> Option<(Value, Option<usize>)> {
        let (rig, mesh) = (self.rig, shown.mesh());
        if mesh.corners.is_empty() {
            return None;
        }
        // Shapes that are always on become part of the mesh.
        let mut points = mesh.points.clone();
        let mut turned: HashMap<u32, Vec3> = HashMap::new();
        for (shape, weight) in mesh.shapes.iter().zip(&shown.weights).filter(|(_, w)| **w > 0.0) {
            for (point, by, normal) in &shape.moves {
                points[*point as usize] += *by * *weight;
                *turned.entry(*point).or_default() += *normal * *weight;
            }
        }

        // The numbers of the mesh may be in any size and direction. Those of one bone make them
        // sit where they are seen.
        let skinned = !mesh.bones.is_empty();
        let item = |bone: usize| joints[bone].unwrap_or(shown.item);
        let base = match skinned {
            true => {
                let mut pull = vec![0.0; mesh.bones.len()];
                mesh.weights.iter().flatten().for_each(|(b, w)| pull[*b as usize] += w);
                let most = (0..pull.len()).max_by(|a, b| pull[*a].total_cmp(&pull[*b])).unwrap_or(0);
                rig.worlds[item(most)] * mesh.bones[most].bind
            }
            // Below its node, with the scale that the node doesn't have anymore.
            false => rig.new_world(shown.item).inverse() * rig.worlds[shown.item],
        };
        let base = if base.determinant().abs() > 1e-18 && base.is_finite() { base } else { Mat4::IDENTITY };
        let undo = base.inverse();
        let straight = Mat3::from_mat4(base).inverse().transpose();
        let mirrored = base.determinant() < 0.0;

        let used: Vec<u32> = {
            let mut used: Vec<u32> = mesh.weights.iter().flatten().map(|w| w.0).collect();
            used.sort_unstable();
            used.dedup();
            if used.is_empty() && skinned { vec![0] } else { used }
        };
        let joint: HashMap<u32, u16> = used.iter().enumerate().map(|(i, b)| (*b, i as u16)).collect();
        let pulls: Vec<([u16; 4], [f32; 4])> = mesh
            .weights
            .iter()
            .map(|all| {
                let mut all = all.clone();
                all.sort_by(|a, b| b.1.total_cmp(&a.1));
                all.truncate(4);
                let sum: f32 = all.iter().map(|w| w.1).sum();
                let mut out = ([0; 4], [0.0; 4]);
                for (i, (bone, weight)) in all.iter().enumerate() {
                    (out.0[i], out.1[i]) = (joint[bone], weight / sum);
                }
                if all.is_empty() {
                    out.1[0] = 1.0;
                }
                out
            })
            .collect();

        let shapes: Vec<&super::model::Shape> =
            kept.iter().filter_map(|k| mesh.shapes.iter().find(|s| s.name == *k)).collect();
        let mut slots: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (triangle, slot) in mesh.slots.iter().enumerate() {
            slots.entry(*slot as usize).or_default().push(triangle);
        }
        let mut primitives = Vec::new();
        for (slot, triangles) in slots {
            let mut index: HashMap<Key, u32> = HashMap::new();
            let (mut corners, mut order) = (Vec::new(), Vec::new());
            for triangle in triangles {
                let mut face = [0, 1, 2].map(|k| {
                    let corner = mesh.corners[triangle * 3 + k];
                    let key = (
                        corner.point,
                        corner.normal.to_array().map(f32::to_bits),
                        corner.uv.to_array().map(f32::to_bits),
                    );
                    *index.entry(key).or_insert_with(|| {
                        corners.push(corner);
                        corners.len() as u32 - 1
                    })
                });
                if mirrored {
                    face.swap(1, 2);
                }
                order.extend(face);
            }
            let places: Vec<Vec3> =
                corners.iter().map(|c| base.transform_point3(points[c.point as usize])).collect();
            let normals: Vec<[f32; 3]> = corners
                .iter()
                .map(|c| {
                    let normal = c.normal + turned.get(&c.point).copied().unwrap_or_default();
                    (straight * normal).try_normalize().unwrap_or(Vec3::Y).to_array()
                })
                .collect();
            let uvs: Vec<[f32; 2]> = corners.iter().map(|c| [c.uv.x, 1.0 - c.uv.y]).collect();
            let low = places.iter().fold(Vec3::INFINITY, |a, p| a.min(*p));
            let high = places.iter().fold(Vec3::NEG_INFINITY, |a, p| a.max(*p));
            let places: Vec<[f32; 3]> = places.iter().map(|p| p.to_array()).collect();
            let buffer = &mut self.buffer;
            let position = buffer.floats(&places, "VEC3", Some(34962));
            buffer.accessors[position]["min"] = json!(low.to_array());
            buffer.accessors[position]["max"] = json!(high.to_array());
            let mut attributes = json!({
                "POSITION": position,
                "NORMAL": buffer.floats(&normals, "VEC3", Some(34962)),
                "TEXCOORD_0": buffer.floats(&uvs, "VEC2", Some(34962)),
            });
            if skinned {
                let pull = |c: &super::model::Corner| pulls[c.point as usize];
                let bytes: Vec<u8> =
                    corners.iter().flat_map(|c| pull(c).0).flat_map(u16::to_le_bytes).collect();
                let view = buffer.view(&bytes, Some(34962));
                let joints = json!({"bufferView": view, "componentType": 5123, "count": corners.len(), "type": "VEC4"});
                attributes["JOINTS_0"] = json!(buffer.accessor(joints));
                let weights: Vec<[f32; 4]> = corners.iter().map(|c| pull(c).1).collect();
                attributes["WEIGHTS_0"] = json!(buffer.floats(&weights, "VEC4", Some(34962)));
            }
            let mut primitive =
                json!({"attributes": attributes, "indices": buffer.indices(&order, corners.len())});
            let mut same: HashMap<u32, Vec<u32>> = HashMap::new();
            for (i, corner) in corners.iter().enumerate() {
                same.entry(corner.point).or_default().push(i as u32);
            }
            // Shapes that don't touch this part all share one list of zeros.
            let mut nothing = None;
            let targets: Vec<Value> = shapes
                .iter()
                .map(|shape| {
                    let moves = shape.moves.iter().filter_map(|m| Some((same.get(&m.0)?, m.1, m.2)));
                    let mut all: Vec<(u32, Vec3, Vec3)> = moves
                        .flat_map(|(at, by, normal)| at.iter().map(move |i| (*i, by, normal)))
                        .map(|(i, by, normal)| (i, base.transform_vector3(by), straight * normal))
                        .collect();
                    all.sort_unstable_by_key(|m| m.0);
                    if all.is_empty() {
                        let nothing = nothing.get_or_insert_with(|| buffer.sparse(corners.len(), &[], true));
                        return json!({"POSITION": nothing});
                    }
                    let by: Vec<(u32, Vec3)> = all.iter().map(|m| (m.0, m.1)).collect();
                    let mut target = json!({"POSITION": buffer.sparse(corners.len(), &by, true)});
                    if all.iter().any(|m| m.2.length_squared() > 1e-8) {
                        let turn: Vec<(u32, Vec3)> = all.iter().map(|m| (m.0, m.2)).collect();
                        target["NORMAL"] = json!(buffer.sparse(corners.len(), &turn, false));
                    }
                    target
                })
                .collect();
            if !targets.is_empty() {
                // All of them need the same lists.
                primitive["targets"] = json!(self.even(targets, corners.len()));
            }
            // The last material goes on for parts that have none.
            let material = shown.materials.get(slot).or(shown.materials.last()).unwrap_or(&Value::Null);
            primitive["material"] = json!(self.material(material, shown));
            primitives.push(primitive);
        }
        let mut out = json!({"name": rig.items[shown.item].name, "primitives": primitives});
        if !shapes.is_empty() {
            out["extras"] = json!({"targetNames": kept});
        }
        if !skinned {
            return Some((out, None));
        }
        let binds: Vec<[f32; 16]> = used
            .iter()
            .map(|b| {
                let (item, bind) = (item(*b as usize), mesh.bones[*b as usize].bind);
                let mut all = rig.new_world(item).inverse() * rig.worlds[item] * bind * undo;
                // Rounding must not touch the last row.
                (all.x_axis.w, all.y_axis.w, all.z_axis.w, all.w_axis.w) = (0.0, 0.0, 0.0, 1.0);
                all.to_cols_array()
            })
            .collect();
        let binds = self.buffer.floats(&binds, "MAT4", None);
        // Bones that are gone are replaced by the closest thing that is there.
        let node = |b: &u32| rig.above(item(*b as usize)).find_map(|i| nodes.get(&i)).copied().unwrap_or(0);
        let joints: Vec<usize> = used.iter().map(node).collect();
        self.skins.push(json!({"inverseBindMatrices": binds, "joints": joints}));
        Some((out, Some(self.skins.len() - 1)))
    }

    /// Gives all shapes normals if one has them.
    fn even(&mut self, mut targets: Vec<Value>, count: usize) -> Vec<Value> {
        if targets.iter().any(|t| t.get("NORMAL").is_some()) {
            let mut nothing = None;
            for target in targets.iter_mut().filter(|t| t.get("NORMAL").is_none()) {
                let nothing = nothing.get_or_insert_with(|| self.buffer.sparse(count, &[], false));
                target["NORMAL"] = json!(nothing);
            }
        }
        targets
    }
}

fn expressions(faces: &[Face], placed: &HashMap<usize, (usize, Vec<String>)>, meshes: &[Shown]) -> Value {
    let (mut preset, mut custom) = (Map::new(), Map::new());
    for face in faces {
        let binds: Vec<Value> = face
            .binds
            .iter()
            .filter_map(|bind| {
                let (node, shapes) = placed.get(&bind.item)?;
                let index = shapes.iter().position(|s| *s == bind.shape)?;
                // Part of it may already be in the mesh.
                let shown = meshes.iter().find(|m| m.item == bind.item)?;
                let place = shown.mesh().shapes.iter().position(|s| s.name == bind.shape)?;
                let always = shown.weights.get(place).copied().unwrap_or(0.0);
                let weight = (bind.weight - always).max(0.0);
                (weight > 0.0).then(|| json!({"node": node, "index": index, "weight": weight}))
            })
            .collect();
        if binds.is_empty() {
            continue;
        }
        let rest = if face.whole { "block" } else { "none" };
        let value = json!({
            "morphTargetBinds": binds, "isBinary": false,
            "overrideBlink": rest, "overrideLookAt": "none", "overrideMouth": "none",
        });
        if face.preset { &mut preset } else { &mut custom }.insert(face.name.clone(), value);
    }
    json!({"preset": preset, "custom": custom})
}

fn look_at(rig: &Rig, descriptor: Option<&Value>) -> Value {
    let head = rig.bones[&Bone::Head];
    let mut eyes = Vec3::new(0.0, 0.06, 0.0);
    let mut reach = [10.0; 4];
    if let Some(d) = descriptor {
        // The view is counted from the root, which may be scaled.
        let view = vector(&d["ViewPosition"]);
        let place = rig.new_world(head).inverse().transform_point3(view);
        if view != Vec3::ZERO && place.length() < 0.5 {
            eyes = place;
        }
        let s = &d["customEyeLookSettings"];
        let angle = |key: &str| {
            let left = rotation(&s[key]["left"]);
            let straight = rotation(&s["eyesLookingStraight"]["left"]);
            let angle = straight.angle_between(left).to_degrees();
            if s.get(key).is_some() && angle > 0.5 { angle.min(45.0) } else { 10.0 }
        };
        reach = ["eyesLookingRight", "eyesLookingLeft", "eyesLookingDown", "eyesLookingUp"].map(angle);
    }
    let map = |angle: f32| json!({"inputMaxValue": 60.0, "outputScale": angle});
    json!({
        "type": "bone", "offsetFromHeadBone": eyes.to_array(),
        "rangeMapHorizontalInner": map(reach[0]), "rangeMapHorizontalOuter": map(reach[1]),
        "rangeMapVerticalDown": map(reach[2]), "rangeMapVerticalUp": map(reach[3]),
    })
}
