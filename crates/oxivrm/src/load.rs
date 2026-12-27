//! Turns VRM 0.x and 1.0 data into the one model that the library works with.

use std::collections::HashSet;

use glam::{Quat, Vec2, Vec3};
use serde_json::Value;

use crate::{
    Error, FirstPerson, SpecVersion, Vrm,
    constraint::{Constraint, ConstraintKind, Constraints},
    expression::{
        ColorBind, ColorKind, Expression, Expressions, Morph, MorphBind, Override, Preset, TextureBind,
    },
    gltf::Gltf,
    humanoid::{Bone, Humanoid},
    json::{array, entries, float, floats, index, xyz},
    look_at::{Gaze, LookAt, LookAtKind, RangeMap},
    material::{self, Material, srgb_to_linear},
    meta::Meta,
    node::{Nodes, normalized},
    spring::{Collider, Joint, JointSettings, Limit, Shape, SpringBones},
};

/// The most pairs of joints and colliders. Each is looked at many times a second, and ordinary
/// avatars have a few thousand.
const MOST_HITS: usize = 1 << 21;

struct Loader<'a> {
    gltf: &'a Gltf,
    nodes: Nodes,
    materials: Vec<Material>,
    /// Number of morph targets of the mesh at each node.
    morph_counts: Vec<usize>,
    warnings: Vec<String>,
    /// How many more pairs of joints and colliders the avatar may have.
    hits_left: usize,
}

/// The version of the avatar, and what the file says about it.
fn root(gltf: &Gltf) -> Result<(SpecVersion, &Value), Error> {
    let extension = |name: &str| gltf.json.extensions.get(name);
    match (extension("VRMC_vrm"), extension("VRM")) {
        (Some(root), _) => Ok((SpecVersion::V1, root)),
        (None, Some(root)) => Ok((SpecVersion::V0, root)),
        (None, None) => Err(Error::NotVrm),
    }
}

pub(crate) fn materials(gltf: &Gltf) -> Result<Vec<Material>, Error> {
    let (version, root) = root(gltf)?;
    Ok(material::load(gltf, (version == SpecVersion::V0).then_some(root)))
}

pub(crate) fn load(gltf: &Gltf) -> Result<Vrm, Error> {
    let extension = |name: &str| gltf.json.extensions.get(name);
    let (version, root) = root(gltf)?;
    let old = version == SpecVersion::V0;
    let nodes = Nodes::new(gltf, old);
    let morph_counts = nodes.iter().map(|node| {
        let primitives = node.mesh.map_or(&[][..], |m| &gltf.json.meshes[m].primitives);
        primitives.iter().map(|p| p.targets.len()).max().unwrap_or(0)
    });
    let mut loader = Loader {
        gltf,
        morph_counts: morph_counts.collect(),
        nodes,
        materials: material::load(gltf, old.then_some(root)),
        warnings: gltf.warnings.clone(),
        hits_left: MOST_HITS,
    };
    if !old && !matches!(root["specVersion"].as_str(), Some("1.0" | "1.0-beta")) {
        loader.warn(format!("unknown VRMC_vrm version {}, read as 1.0", root["specVersion"]));
    }
    if let Some(packing) = gltf.packing() {
        loader.warn(format!("the meshes cannot be shown: {packing} is not supported"));
    }
    if let Some(warning) = gltf.missing_images() {
        loader.warn(warning);
    }
    let bones = loader.bones(&root["humanoid"]["humanBones"], old);
    let humanoid = Humanoid::new(&loader.nodes, &bones);
    let missing: Vec<_> =
        Bone::REQUIRED.iter().filter(|b| humanoid.node(**b).is_none()).map(|b| b.name()).collect();
    if !missing.is_empty() {
        loader.warn(format!("required bones are missing: {}", missing.join(", ")));
    }
    let expressions = match old {
        true => loader.expressions0(&root["blendShapeMaster"]["blendShapeGroups"]),
        false => loader.expressions1(&root["expressions"]),
    };
    let expressions =
        Expressions::new(expressions, loader.default_morphs(), loader.morphs(), &loader.materials);
    let look_at = match old {
        true => loader.look_at0(&root["firstPerson"], &humanoid),
        false => loader.look_at1(&root["lookAt"], &humanoid),
    };
    let first_person = loader.first_person(&root["firstPerson"]["meshAnnotations"], old);
    let constraints = loader.constraints();
    let (joints, colliders) = match old {
        true => loader.springs0(&root["secondaryAnimation"]),
        false => loader.springs1(extension("VRMC_springBone").unwrap_or(&Value::Null)),
    };
    let (springs, looped) = SpringBones::new(&mut loader.nodes, joints, colliders, &constraints);
    // A loop of constraints alone has its own warning.
    if looped && !constraints.looped {
        loader.warn("some spring bones depend on each other in a loop");
    }
    let meta = &root["meta"];
    let scene = gltf.json.scenes.get(gltf.json.scene.unwrap_or(0)).map(|scene| &scene.extras);
    let extras = scene.into_iter().chain([&gltf.json.extras, &gltf.json.asset.extras]);
    let extras = extras.into_iter().find(|extras| !extras.is_null()).cloned().unwrap_or_default();
    Ok(Vrm {
        version,
        meta: if old { Meta::vrm0(meta, gltf) } else { Meta::vrm1(meta, gltf) },
        nodes: loader.nodes,
        humanoid,
        #[cfg(feature = "limbs")]
        limbs: crate::Limbs::default(),
        #[cfg(feature = "limbs")]
        life: None,
        expressions,
        look_at,
        first_person,
        constraints,
        springs,
        materials: loader.materials,
        extras,
        warnings: loader.warnings,
    })
}

/// VRM 1.0 names thumb bones differently from 0.x.
fn new_thumb_name(name: &str) -> &str {
    match name {
        "leftThumbProximal" => "leftThumbMetacarpal",
        "leftThumbIntermediate" => "leftThumbProximal",
        "rightThumbProximal" => "rightThumbMetacarpal",
        "rightThumbIntermediate" => "rightThumbProximal",
        other => other,
    }
}

fn preset_from_vrm0(name: &str) -> Option<Preset> {
    Some(match name.to_ascii_lowercase().as_str() {
        "neutral" => Preset::Neutral,
        "a" => Preset::Aa,
        "i" => Preset::Ih,
        "u" => Preset::Ou,
        "e" => Preset::Ee,
        "o" => Preset::Oh,
        "blink" => Preset::Blink,
        "blink_l" => Preset::BlinkLeft,
        "blink_r" => Preset::BlinkRight,
        "joy" => Preset::Happy,
        "angry" => Preset::Angry,
        "sorrow" => Preset::Sad,
        "fun" => Preset::Relaxed,
        "surprised" => Preset::Surprised,
        "lookup" => Preset::LookUp,
        "lookdown" => Preset::LookDown,
        "lookleft" => Preset::LookLeft,
        "lookright" => Preset::LookRight,
        _ => return None,
    })
}

/// VRM 0.x stores local positions in left-handed axes, where Z points the other way.
fn from_left_handed(value: &Value, default: Vec3) -> Vec3 {
    xyz(value, default * Vec3::new(1.0, 1.0, -1.0)) * Vec3::new(1.0, 1.0, -1.0)
}

impl Loader<'_> {
    fn warn(&mut self, message: impl Into<String>) {
        // A broken file could repeat the same problem a million times.
        if self.warnings.len() < 100 {
            self.warnings.push(message.into());
        }
    }

    fn node(&mut self, value: &Value, what: impl FnOnce() -> String) -> Option<usize> {
        let node = index(value, self.nodes.len());
        if node.is_none() {
            let what = what();
            self.warn(format!("{what} refers to node {value}, which does not exist"));
        }
        node
    }

    fn bones(&mut self, bones: &Value, old: bool) -> Vec<(Bone, usize)> {
        let old_thumbs = old
            || bones.get("leftThumbIntermediate").is_some()
            || bones.get("rightThumbIntermediate").is_some();
        let list: Vec<(&str, &Value)> = match old {
            true => array(bones).iter().filter_map(|b| Some((b["bone"].as_str()?, &b["node"]))).collect(),
            false => entries(bones).map(|(name, b)| (name.as_str(), &b["node"])).collect(),
        };
        let (mut found, mut seen) = (Vec::new(), HashSet::new());
        for (name, node) in list {
            let name = if old_thumbs { new_thumb_name(name) } else { name };
            let Some(bone) = Bone::from_name(name) else {
                self.warn(format!("unknown bone {name:?}"));
                continue;
            };
            let Some(node) = self.node(node, || format!("bone {name}")) else { continue };
            match seen.insert(bone) {
                true => found.push((bone, node)),
                false => self.warn(format!("bone {name} is listed twice")),
            }
        }
        found
    }

    fn default_morphs(&self) -> Vec<Vec<f32>> {
        let weights = self.gltf.json.nodes.iter().zip(&self.morph_counts).map(|(node, &count)| {
            let mesh = node.mesh.and_then(|m| self.gltf.json.meshes.get(m));
            let weights = node.weights.as_ref().or_else(|| mesh?.weights.as_ref());
            let mut weights = weights.cloned().unwrap_or_default();
            weights.resize(count, 0.0);
            weights
        });
        weights.collect()
    }

    fn morphs(&self) -> Vec<Morph> {
        let mut list = Vec::new();
        for (node, &count) in self.morph_counts.iter().enumerate().filter(|(_, count)| **count > 0) {
            let mesh = self.nodes[node].mesh.map(|m| &self.gltf.json.meshes[m]);
            // The format does not say where names go. Files have them in one of these places.
            let extras = mesh.into_iter().flat_map(|m| {
                std::iter::once(&m.extras).chain(m.primitives.iter().map(|primitive| &primitive.extras))
            });
            let names = extras.map(|e| array(&e["targetNames"])).find(|names| !names.is_empty());
            list.extend((0..count).map(|index| {
                let name = names.and_then(|names| names.get(index)?.as_str());
                Morph { node, index, name: name.filter(|n| !n.is_empty()).map(str::to_owned) }
            }));
        }
        list
    }

    fn morph(&mut self, expression: &mut Expression, node: usize, morph: &Value, weight: f32) {
        match index(morph, self.morph_counts[node]) {
            Some(index) => expression.morphs.push(MorphBind { node, index, weight }),
            None => self
                .warn(format!("expression {:?} uses morph {morph}, which does not exist", expression.name)),
        }
    }

    fn expressions1(&mut self, json: &Value) -> Vec<Expression> {
        let mut list = Vec::new();
        let presets = entries(&json["preset"]).map(|e| (e, true));
        for ((name, source), is_preset) in presets.chain(entries(&json["custom"]).map(|e| (e, false))) {
            let preset = Preset::from_name(name);
            if preset.is_some() != is_preset {
                self.warn(format!("expression {name:?} is in the wrong list"));
                if preset.is_some() {
                    continue;
                }
            }
            let mode = |key: &str| match source[key].as_str() {
                Some("block") => Override::Block,
                Some("blend") => Override::Blend,
                _ => Override::None,
            };
            let mut e = Expression::new(name, preset);
            e.is_binary = source["isBinary"].as_bool().unwrap_or(false);
            e.override_mouth = mode("overrideMouth");
            e.override_blink = mode("overrideBlink");
            e.override_look_at = mode("overrideLookAt");
            for bind in array(&source["morphTargetBinds"]) {
                if let Some(node) = self.node(&bind["node"], || format!("expression {name:?}")) {
                    self.morph(&mut e, node, &bind["index"], float(&bind["weight"], 1.0));
                }
            }
            for bind in array(&source["materialColorBinds"]) {
                let kind = match bind["type"].as_str() {
                    Some("color") => ColorKind::Color,
                    Some("emissionColor") => ColorKind::Emission,
                    Some("shadeColor") => ColorKind::Shade,
                    Some("matcapColor") => ColorKind::Matcap,
                    Some("rimColor") => ColorKind::Rim,
                    Some("outlineColor") => ColorKind::Outline,
                    _ => continue,
                };
                if let Some(material) = index(&bind["material"], self.materials.len()) {
                    let mut target = floats(&bind["targetValue"], [1.0; 4]);
                    if kind == ColorKind::Emission {
                        let strength = material::emissive_strength(&self.gltf.json.materials[material]);
                        target = target.map(|c| c * strength);
                    }
                    e.colors.push(ColorBind { material, kind, target });
                }
            }
            for bind in array(&source["textureTransformBinds"]) {
                if let Some(material) = index(&bind["material"], self.materials.len()) {
                    e.textures.push(TextureBind {
                        material,
                        offset: floats(&bind["offset"], [0.0; 2]).into(),
                        scale: floats(&bind["scale"], [1.0; 2]).into(),
                    });
                }
            }
            list.push(e);
        }
        list
    }

    fn expressions0(&mut self, json: &Value) -> Vec<Expression> {
        let groups = array(json);
        let explicit = |g: &Value| preset_from_vrm0(g["presetName"].as_str().unwrap_or_default());
        let taken: HashSet<_> = groups.iter().filter_map(explicit).collect();
        let (mut list, mut seen) = (Vec::new(), HashSet::new());
        for group in groups {
            let own_name = group["name"].as_str().unwrap_or_default();
            // Some tools leave the preset "unknown" and only name it, as with "Surprised".
            let preset = explicit(group)
                .or_else(|| preset_from_vrm0(own_name).filter(|preset| !taken.contains(preset)));
            let name = match preset {
                Some(preset) => preset.name(),
                None => own_name,
            };
            if name.is_empty() || !seen.insert(name.to_owned()) {
                self.warn(format!("expression {name:?} is unnamed or listed twice"));
                continue;
            }
            let mut e = Expression::new(name, preset);
            e.is_binary = group["isBinary"].as_bool().unwrap_or(false);
            for bind in array(&group["binds"]) {
                let mesh = index(&bind["mesh"], self.gltf.json.meshes.len());
                let users = (0..self.nodes.len()).filter(|n| mesh.is_some() && self.nodes[*n].mesh == mesh);
                let users: Vec<_> = users.collect();
                if users.is_empty() {
                    self.warn(format!("expression {name:?} uses mesh {}, which is not shown", bind["mesh"]));
                }
                for node in users {
                    self.morph(&mut e, node, &bind["index"], 0.01 * float(&bind["weight"], 100.0));
                }
            }
            for value in array(&group["materialValues"]) {
                self.material_value0(&mut e, value);
            }
            list.push(e);
        }
        list
    }

    fn material_value0(&mut self, e: &mut Expression, value: &Value) {
        let (Some(name), Some(property)) = (value["materialName"].as_str(), value["propertyName"].as_str())
        else {
            return;
        };
        let target = &value["targetValue"];
        let [sx, sy, ox, oy] = floats(target, [1.0, 1.0, 0.0, 0.0]);
        let kind = match property {
            "_Color" => Some(ColorKind::Color),
            "_EmissionColor" => Some(ColorKind::Emission),
            "_ShadeColor" => Some(ColorKind::Shade),
            "_RimColor" => Some(ColorKind::Rim),
            "_OutlineColor" => Some(ColorKind::Outline),
            _ => None,
        };
        // VRM 0.x texture coordinates start at the bottom, glTF's at the top.
        let place = match property {
            "_MainTex_ST" => Some((sx, sy, ox, oy)),
            "_MainTex_ST_S" => Some((sx, 1.0, ox, 0.0)),
            "_MainTex_ST_T" => Some((1.0, sy, 0.0, oy)),
            _ => None,
        };
        for material in (0..self.materials.len()).filter(|m| self.materials[*m].name == name) {
            if let Some(kind) = kind {
                // Stored like the material's own colors: sRGB, but linear for what glows.
                let [r, g, b, a] = floats(target, [1.0; 4]);
                let target = match kind {
                    ColorKind::Emission => [r, g, b, a],
                    _ => [srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b), a],
                };
                e.colors.push(ColorBind { material, kind, target });
            } else if let Some((sx, sy, ox, oy)) = place {
                let (offset, scale) = (Vec2::new(ox, 1.0 - oy - sy), Vec2::new(sx, sy));
                e.textures.push(TextureBind { material, offset, scale });
            }
        }
    }

    fn look_at(&self, humanoid: &Humanoid, kind: LookAtKind, offset: Vec3, maps: [RangeMap; 4]) -> LookAt {
        let head = humanoid.node(Bone::Head);
        let [inner, outer, down, up] = maps;
        LookAt {
            gaze: Gaze::Free,
            strength: 1.0,
            follow: None,
            kind,
            offset_from_head: offset,
            inner,
            outer,
            down,
            up,
            head_rest: head.map_or(Quat::IDENTITY, |head| self.nodes[head].world_rotation()),
            state: Default::default(),
        }
    }

    fn look_at1(&self, json: &Value, humanoid: &Humanoid) -> Option<LookAt> {
        json.as_object()?;
        let kind = match json["type"].as_str() {
            Some("expression") => LookAtKind::Expression,
            _ => LookAtKind::Bone,
        };
        let default_scale = if kind == LookAtKind::Expression { 1.0 } else { 10.0 };
        let map = |key: &str| RangeMap {
            input_max: float(&json[key]["inputMaxValue"], 90.0),
            output_scale: float(&json[key]["outputScale"], default_scale),
        };
        let maps = [
            "rangeMapHorizontalInner",
            "rangeMapHorizontalOuter",
            "rangeMapVerticalDown",
            "rangeMapVerticalUp",
        ];
        let offset = floats(&json["offsetFromHeadBone"], [0.0, 0.06, 0.0]);
        Some(self.look_at(humanoid, kind, offset.into(), maps.map(map)))
    }

    fn look_at0(&self, json: &Value, humanoid: &Humanoid) -> Option<LookAt> {
        json.as_object()?;
        let kind = match json["lookAtTypeName"].as_str() {
            Some("BlendShape") => LookAtKind::Expression,
            _ => LookAtKind::Bone,
        };
        let default_scale = if kind == LookAtKind::Expression { 1.0 } else { 10.0 };
        let map = |key: &str| RangeMap {
            input_max: float(&json[key]["xRange"], 90.0),
            output_scale: float(&json[key]["yRange"], default_scale),
        };
        let maps =
            ["lookAtHorizontalInner", "lookAtHorizontalOuter", "lookAtVerticalDown", "lookAtVerticalUp"];
        let offset = from_left_handed(&json["firstPersonBoneOffset"], Vec3::new(0.0, 0.06, 0.0));
        Some(self.look_at(humanoid, kind, offset, maps.map(map)))
    }

    fn first_person(&self, json: &Value, old: bool) -> Vec<(usize, FirstPerson)> {
        let kind = |name: &str| match name.to_ascii_lowercase().as_str() {
            "both" => FirstPerson::Both,
            "firstpersononly" => FirstPerson::FirstPersonOnly,
            "thirdpersononly" => FirstPerson::ThirdPersonOnly,
            _ => FirstPerson::Auto,
        };
        let find = |node: usize, mesh: usize| {
            let (key, wanted, value) = match old {
                true => ("mesh", mesh, "firstPersonFlag"),
                false => ("node", node, "type"),
            };
            let found = array(json).iter().find(|a| index(&a[key], usize::MAX) == Some(wanted));
            found.and_then(|a| a[value].as_str()).map_or(FirstPerson::Auto, kind)
        };
        let meshes = self.nodes.iter().enumerate().filter_map(|(i, node)| Some((i, node.mesh?)));
        meshes.map(|(node, mesh)| (node, find(node, mesh))).collect()
    }

    fn constraints(&mut self) -> Constraints {
        let mut list = Vec::new();
        let gltf = self.gltf;
        for (node, source) in gltf.json.nodes.iter().enumerate() {
            let Some(json) = source.extensions.get("VRMC_node_constraint") else { continue };
            let json = &json["constraint"];
            let axis = |name: &Value| {
                let name = name.as_str().unwrap_or_default();
                let sign = if name.starts_with("Negative") { -1.0 } else { 1.0 };
                match name.chars().last() {
                    Some('X') => Some(Vec3::X * sign),
                    Some('Y') => Some(Vec3::Y * sign),
                    Some('Z') => Some(Vec3::Z * sign),
                    _ => None,
                }
            };
            let (json, kind) = match () {
                _ if json["roll"].is_object() => {
                    (&json["roll"], axis(&json["roll"]["rollAxis"]).map(ConstraintKind::Roll))
                }
                _ if json["aim"].is_object() => {
                    (&json["aim"], axis(&json["aim"]["aimAxis"]).map(ConstraintKind::Aim))
                }
                _ => (&json["rotation"], Some(ConstraintKind::Rotation)),
            };
            let source = self.node(&json["source"], || format!("the constraint on node {node}"));
            match (source, kind) {
                (Some(source), Some(kind)) if source != node => {
                    let weight = float(&json["weight"], 1.0);
                    list.push(Constraint::new(&self.nodes, node, source, kind, weight));
                }
                (Some(_), _) => self.warn(format!("the constraint on node {node} is invalid")),
                (None, _) => {}
            }
        }
        let constraints = Constraints::new(&self.nodes, list);
        if constraints.looped {
            self.warn("some constraints depend on each other in a loop");
        }
        constraints
    }

    fn springs1(&mut self, json: &Value) -> (Vec<Joint>, Vec<Collider>) {
        let mut colliders = Vec::new();
        // File index to index in `colliders`, as broken ones are left out.
        let mut kept = Vec::new();
        for (i, source) in array(&json["colliders"]).iter().enumerate() {
            let node = self.node(&source["node"], || format!("collider {i}"));
            let extended = &source["extensions"]["VRMC_springBone_extended_collider"]["shape"];
            let shape = shape(extended).or_else(|| shape(&source["shape"]));
            kept.push(node.zip(shape).map(|(node, shape)| {
                colliders.push(Collider { node, shape });
                colliders.len() - 1
            }));
        }
        let groups: Vec<Vec<usize>> = array(&json["colliderGroups"])
            .iter()
            .map(|g| {
                let members = array(&g["colliders"]).iter();
                members.filter_map(|c| kept[index(c, kept.len())?]).collect()
            })
            .collect();
        let (mut joints, mut seen) = (Vec::new(), HashSet::new());
        for (i, spring) in array(&json["springs"]).iter().enumerate() {
            let hits = self.collider_list(&spring["colliderGroups"], &groups);
            let center = index(&spring["center"], self.nodes.len());
            for pair in array(&spring["joints"]).windows(2) {
                let what = || format!("spring {i}");
                let head = self.node(&pair[0]["node"], what);
                let (Some(head), Some(tail)) = (head, self.node(&pair[1]["node"], what)) else { continue };
                if head == tail || !self.nodes.is_ancestor(head, tail) || !seen.insert(head) {
                    self.warn(format!("spring {i} has joints that repeat or are not in one chain"));
                    continue;
                }
                let j = &pair[0];
                let default = JointSettings::default();
                let settings = JointSettings {
                    stiffness: float(&j["stiffness"], default.stiffness),
                    gravity_power: float(&j["gravityPower"], default.gravity_power),
                    gravity_direction: floats(&j["gravityDir"], default.gravity_direction.into()).into(),
                    drag: float(&j["dragForce"], default.drag),
                    hit_radius: float(&j["hitRadius"], default.hit_radius),
                    limit: limit(&j["extensions"]["VRMC_springBone_limit"]["limit"]),
                    ..default
                };
                let end = self.local_offset(head, self.nodes.position(tail) - self.nodes.position(head));
                let own = self.hits(&hits);
                joints.extend(Joint::new(&self.nodes, head, end, settings, own, center));
            }
        }
        (joints, colliders)
    }

    /// The colliders of some groups, each once.
    fn collider_list(&mut self, json: &Value, groups: &[Vec<usize>]) -> Vec<usize> {
        let chosen = array(json).iter().filter_map(|g| groups.get(index(g, groups.len())?));
        let mut seen = HashSet::new();
        let mut list = Vec::new();
        for collider in chosen.flatten() {
            if seen.insert(*collider) {
                list.push(*collider);
            } else if self.hits_left > 0 {
                // Repeated ones cost time as well.
                self.hits_left -= 1;
            } else {
                break;
            }
        }
        list
    }

    /// The colliders for one more joint, or none if the avatar has far too many already.
    fn hits(&mut self, colliders: &[usize]) -> Vec<usize> {
        if colliders.len() > self.hits_left {
            if self.hits_left > 0 {
                self.warn("the spring bones have too many colliders, and some are left out");
            }
            self.hits_left = 0;
            return Vec::new();
        }
        self.hits_left -= colliders.len();
        colliders.to_vec()
    }

    fn springs0(&mut self, json: &Value) -> (Vec<Joint>, Vec<Collider>) {
        let (mut colliders, mut groups) = (Vec::new(), Vec::new());
        for (i, group) in array(&json["colliderGroups"]).iter().enumerate() {
            let mut members = Vec::new();
            if let Some(node) = self.node(&group["node"], || format!("collider group {i}")) {
                for collider in array(&group["colliders"]) {
                    let offset = from_left_handed(&collider["offset"], Vec3::ZERO);
                    let radius = float(&collider["radius"], 0.0);
                    members.push(colliders.len());
                    colliders.push(Collider { node, shape: Shape::Sphere { offset, radius, inside: false } });
                }
            }
            groups.push(members);
        }
        let (mut joints, mut seen) = (Vec::new(), HashSet::new());
        for (i, group) in array(&json["boneGroups"]).iter().enumerate() {
            let default = JointSettings::default();
            let settings = JointSettings {
                // The misspelling is what the VRM 0.x format uses.
                stiffness: float(&group["stiffiness"], default.stiffness),
                gravity_power: float(&group["gravityPower"], default.gravity_power),
                // Left-handed axes, turned to match an avatar that faces +Z.
                gravity_direction: xyz(&group["gravityDir"], Vec3::NEG_Y) * Vec3::new(-1.0, 1.0, 1.0),
                drag: float(&group["dragForce"], default.drag),
                hit_radius: float(&group["hitRadius"], default.hit_radius),
                ..default
            };
            let hits = self.collider_list(&group["colliderGroups"], &groups);
            let center = index(&group["center"], self.nodes.len());
            for root in array(&group["bones"]) {
                let mut stack = Vec::from_iter(self.node(root, || format!("spring group {i}")));
                while let Some(node) = stack.pop() {
                    if !seen.insert(node) {
                        continue;
                    }
                    stack.extend(self.nodes[node].children());
                    let position = self.nodes.position(node);
                    let end = match self.nodes[node].children().first() {
                        Some(&child) => self.nodes.position(child) - position,
                        // The last bone swings as if it went on for 7 cm.
                        None => {
                            let parent =
                                self.nodes[node].parent().map_or(Vec3::ZERO, |p| self.nodes.position(p));
                            (position - parent).normalize_or_zero() * 0.07
                        }
                    };
                    let end = self.local_offset(node, end);
                    let own = self.hits(&hits);
                    joints.extend(Joint::new(&self.nodes, node, end, settings, own, center));
                }
            }
        }
        (joints, colliders)
    }

    /// A world-space offset in the space of a node.
    fn local_offset(&self, node: usize, offset: Vec3) -> Vec3 {
        let world = self.nodes[node].world();
        match world.determinant().abs() > 1e-20 {
            true => world.inverse().transform_vector3(offset),
            false => Vec3::ZERO,
        }
    }
}

fn shape(json: &Value) -> Option<Shape> {
    let vector = |v: &Value, default: Vec3| Vec3::from(floats(v, default.into()));
    let (sphere, capsule, plane) = (&json["sphere"], &json["capsule"], &json["plane"]);
    let inside = |v: &Value| v["inside"].as_bool().unwrap_or(false);
    if sphere.is_object() {
        let offset = vector(&sphere["offset"], Vec3::ZERO);
        Some(Shape::Sphere { offset, radius: float(&sphere["radius"], 0.0), inside: inside(sphere) })
    } else if capsule.is_object() {
        let (offset, tail) = (vector(&capsule["offset"], Vec3::ZERO), vector(&capsule["tail"], Vec3::ZERO));
        Some(Shape::Capsule { offset, tail, radius: float(&capsule["radius"], 0.0), inside: inside(capsule) })
    } else if plane.is_object() {
        let offset = vector(&plane["offset"], Vec3::ZERO);
        Some(Shape::Plane { offset, normal: vector(&plane["normal"], Vec3::Z) })
    } else {
        None
    }
}

fn limit(json: &Value) -> Option<Limit> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let rotation = |v: &Value| normalized(Quat::from_array(floats(&v["rotation"], [0.0, 0.0, 0.0, 1.0])));
    let angle = |v: &Value, max: f32| float(v, max).clamp(0.0, max);
    let (cone, hinge, spherical) = (&json["cone"], &json["hinge"], &json["spherical"]);
    if cone.is_object() {
        Some(Limit::Cone { angle: angle(&cone["angle"], PI), rotation: rotation(cone) })
    } else if hinge.is_object() {
        Some(Limit::Hinge { angle: angle(&hinge["angle"], PI), rotation: rotation(hinge) })
    } else if spherical.is_object() {
        let (pitch, yaw) = (angle(&spherical["pitch"], PI), angle(&spherical["yaw"], FRAC_PI_2));
        Some(Limit::Spherical { pitch, yaw, rotation: rotation(spherical) })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_handed_vectors_flip_z_once() {
        let v = serde_json::json!({"x": 1.0, "y": 2.0, "z": 3.0});
        assert_eq!(from_left_handed(&v, Vec3::ZERO), Vec3::new(1.0, 2.0, -3.0));
        assert_eq!(from_left_handed(&Value::Null, Vec3::new(0.0, 0.06, 0.5)), Vec3::new(0.0, 0.06, 0.5));
    }
}
