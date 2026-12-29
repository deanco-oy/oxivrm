//! Turns a VRM 1.0 avatar into one of VRM 0.x, for the tests: `older new.vrm old.vrm`.
//!
//! `scripts/fetch-avatars.sh` runs it, because there is no sample avatar of the old format that everybody may
//! use for tests. Like exporters of that time, it leaves no rotations in the skeleton and lets the avatar face
//! -Z. What the old format doesn't have gets lost, such as twisting bones. It is made for the sample avatar, and
//! not for every file.

use std::collections::{BTreeSet, HashMap};

use oxivrm::{Gltf, glam::*};
use serde_json::{Value, json};

/// From an avatar that faces +Z to one that faces -Z.
const TURN: Vec3 = Vec3::new(-1.0, 1.0, -1.0);
/// The old format stores places in left-handed axes.
const LEFT_HANDED: Vec3 = Vec3::new(1.0, 1.0, -1.0);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let [from, to] = [1, 2].map(|i| std::env::args().nth(i).expect("older new.vrm old.vrm"));
    std::fs::write(to, older(&std::fs::read(from)?)?)?;
    Ok(())
}

fn older(file: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let gltf = Gltf::from_slice(file)?;
    let length = u32::from_le_bytes(file[12..16].try_into()?) as usize;
    let mut json: Value = serde_json::from_slice(&file[20..20 + length])?;
    let world = world(&gltf);
    let mut data = Data::default();
    mesh_data(&gltf, &world, &mut json, &mut data)?;
    skeleton(&gltf, &world, &mut json);
    data.keep_rest(&gltf, &mut json)?;

    let new = json["extensions"].take();
    let (vrm, springs) = (&new["VRMC_vrm"], &new["VRMC_springBone"]);
    json["textures"].as_array_mut().unwrap().push(json!({ "source": vrm["meta"]["thumbnailImage"] }));
    let portrait = list(&json["textures"]).len() - 1;
    json["extensions"] = json!({ "VRM": {
        "specVersion": "0.0",
        "exporterVersion": "oxivrm tests",
        "meta": meta(&vrm["meta"], portrait),
        "humanoid": { "humanBones": bones(&vrm["humanoid"]["humanBones"]) },
        "firstPerson": first_person(vrm, &world, &json),
        "blendShapeMaster": { "blendShapeGroups": faces(&vrm["expressions"], &json) },
        "secondaryAnimation": swing(springs, &world),
        "materialProperties": list(&json["materials"]).iter().map(material).collect::<Vec<_>>(),
    }});
    json["extensionsUsed"] = json!(["KHR_materials_unlit", "VRM"]);
    for material in json["materials"].as_array_mut().unwrap() {
        material["extensions"].as_object_mut().unwrap().remove("VRMC_materials_mtoon");
    }
    json["bufferViews"] = data.views.into();
    json["buffers"] = json!([{ "byteLength": data.bytes.len() }]);
    Ok(glb(&json, &data.bytes))
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn number(value: &Value) -> f32 {
    value.as_f64().unwrap_or(0.0) as f32
}

fn index(value: &Value) -> usize {
    value.as_u64().unwrap() as usize
}

fn vec3(value: &Value) -> Vec3 {
    Vec3::from_array([0, 1, 2].map(|i| number(&value[i])))
}

fn named(v: Vec3) -> Value {
    json!({ "x": v.x, "y": v.y, "z": v.z })
}

/// Where every node is at rest.
fn world(gltf: &Gltf) -> Vec<Mat4> {
    let nodes = &gltf.json.nodes;
    let mut world = vec![Mat4::IDENTITY; nodes.len()];
    let children: BTreeSet<_> = nodes.iter().flat_map(|n| &n.children).copied().collect();
    let mut stack: Vec<_> =
        (0..nodes.len()).filter(|i| !children.contains(i)).map(|i| (i, Mat4::IDENTITY)).collect();
    while let Some((i, parent)) = stack.pop() {
        let node = &nodes[i];
        assert!(
            node.matrix.is_none() && node.scale.is_none_or(|s| Vec3::from(s).abs_diff_eq(Vec3::ONE, 1e-5))
        );
        let rotation = Quat::from_array(node.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]));
        world[i] =
            parent * Mat4::from_rotation_translation(rotation, node.translation.unwrap_or_default().into());
        stack.extend(node.children.iter().map(|child| (*child, world[i])));
    }
    world
}

/// The binary part of the new file.
#[derive(Default)]
struct Data {
    bytes: Vec<u8>,
    views: Vec<Value>,
    /// The accessors that were written anew.
    done: BTreeSet<usize>,
}

impl Data {
    fn view(&mut self, bytes: &[u8]) -> usize {
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
        let view = json!({ "buffer": 0, "byteOffset": self.bytes.len(), "byteLength": bytes.len() });
        self.views.push(view);
        self.bytes.extend(bytes);
        self.views.len() - 1
    }

    fn numbers(&mut self, json: &mut Value, accessor: usize, kind: &str, size: usize, numbers: &[f32]) {
        let bytes: Vec<u8> = numbers.iter().flat_map(|n| n.to_le_bytes()).collect();
        let view = self.view(&bytes);
        let mut new =
            json!({ "bufferView": view, "componentType": 5126, "count": numbers.len() / size, "type": kind });
        if kind == "VEC3" {
            let edge = |start: f32, pick: fn(f32, f32) -> f32| {
                [0, 1, 2].map(|i| numbers.iter().skip(i).step_by(3).copied().fold(start, pick))
            };
            new["min"] = json!(edge(f32::INFINITY, f32::min));
            new["max"] = json!(edge(f32::NEG_INFINITY, f32::max));
        }
        json["accessors"][accessor] = new;
        self.done.insert(accessor);
    }

    /// Takes over what stays as it is: images, triangles, texture coordinates and weights.
    fn keep_rest(&mut self, gltf: &Gltf, json: &mut Value) -> Result<(), oxivrm::Error> {
        let mut places = HashMap::new();
        let accessors = json["accessors"].as_array_mut().unwrap().iter_mut().enumerate();
        let accessors: Vec<_> = accessors.filter(|(i, _)| !self.done.contains(i)).map(|(_, a)| a).collect();
        assert!(accessors.iter().all(|a| a.get("sparse").is_none()));
        for user in accessors {
            let old = index(&user["bufferView"]);
            if let std::collections::hash_map::Entry::Vacant(place) = places.entry(old) {
                place.insert(self.view(&gltf.buffer_view(old)?));
            }
            user["bufferView"] = places[&old].into();
        }
        for image in json["images"].as_array_mut().unwrap() {
            image["bufferView"] = self.view(&gltf.buffer_view(index(&image["bufferView"]))?).into();
        }
        Ok(())
    }
}

/// Moves the vertices to where they are at rest, so that the bones can do without rotations, and turns them.
fn mesh_data(gltf: &Gltf, world: &[Mat4], json: &mut Value, data: &mut Data) -> Result<(), oxivrm::Error> {
    for node in &gltf.json.nodes {
        let (Some(mesh), Some(skin)) = (node.mesh, node.skin) else { continue };
        let skin = &gltf.json.skins[skin];
        let binds = gltf.read_f32(skin.inverse_bind_matrices.unwrap())?;
        let joints: Vec<_> = skin
            .joints
            .iter()
            .zip(binds.chunks_exact(16))
            .map(|(joint, bind)| Mat4::from_scale(TURN) * world[*joint] * Mat4::from_cols_slice(bind))
            .collect();
        for part in &gltf.json.meshes[mesh].primitives {
            let weights = gltf.read_f32(part.attributes["WEIGHTS_0"])?;
            let bones = gltf.read_u32(part.attributes["JOINTS_0"])?;
            let moves: Vec<Mat4> = weights
                .chunks_exact(4)
                .zip(bones.chunks_exact(4))
                .map(|(weights, bones)| {
                    let all = weights.iter().zip(bones).map(|(w, bone)| joints[*bone as usize] * *w);
                    all.fold(Mat4::ZERO, |sum, one| sum + one) * weights.iter().sum::<f32>().recip()
                })
                .collect();
            for (shape, accessors) in std::iter::once(&part.attributes).chain(&part.targets).enumerate() {
                for (name, accessor) in accessors {
                    let is_place = name == "POSITION";
                    if !is_place && name != "NORMAL" || data.done.contains(accessor) {
                        continue;
                    }
                    let old = gltf.read_f32(*accessor)?;
                    let new = old.chunks_exact(3).zip(&moves).flat_map(|(v, by)| {
                        let v = Vec3::from_slice(v);
                        match (shape, is_place) {
                            (0, true) => by.transform_point3(v),
                            (0, false) => by.transform_vector3(v).normalize_or_zero(),
                            _ => by.transform_vector3(v),
                        }
                        .to_array()
                    });
                    data.numbers(json, *accessor, "VEC3", 3, &new.collect::<Vec<_>>());
                }
            }
        }
    }
    for skin in &gltf.json.skins {
        let binds = skin
            .joints
            .iter()
            .flat_map(|joint| Mat4::from_translation(-place(world, *joint)).to_cols_array());
        let binds: Vec<_> = binds.collect();
        data.numbers(json, skin.inverse_bind_matrices.unwrap(), "MAT4", 16, &binds);
    }
    Ok(())
}

/// Where a node is in the new file.
fn place(world: &[Mat4], node: usize) -> Vec3 {
    world[node].w_axis.truncate() * TURN
}

fn skeleton(gltf: &Gltf, world: &[Mat4], json: &mut Value) {
    let nodes = &gltf.json.nodes;
    let parent = |child: usize| nodes.iter().position(|node| node.children.contains(&child));
    let mut parents: Vec<_> = (0..nodes.len()).map(parent).collect();
    for i in 0..nodes.len() {
        // A sleeve that aimed at the lower arm now hangs on the upper arm.
        let aim = &json["nodes"][i]["extensions"]["VRMC_node_constraint"]["constraint"]["aim"];
        if aim.is_object() {
            parents[i] = parent(index(&aim["source"]));
        }
    }
    for (i, node) in json["nodes"].as_array_mut().unwrap().iter_mut().enumerate() {
        let from = parents[i].map_or(Vec3::ZERO, |parent| place(world, parent));
        node["translation"] = json!((place(world, i) - from).to_array());
        let children: Vec<_> = (0..parents.len()).filter(|child| parents[*child] == Some(i)).collect();
        node.as_object_mut().unwrap().remove("children");
        if !children.is_empty() {
            node["children"] = json!(children);
        }
        (node["rotation"], node["scale"]) = (json!([0, 0, 0, 1]), json!([1, 1, 1]));
        // Constraints.
        node.as_object_mut().unwrap().remove("extensions");
    }
}

/// A place next to a node, as the old format stores it.
fn beside(world: &[Mat4], node: usize, offset: &Value) -> Vec3 {
    world[node].transform_vector3(vec3(offset)) * TURN * LEFT_HANDED
}

fn meta(meta: &Value, portrait: usize) -> Value {
    let allowed = |name: &str| if meta[name] == true { "Allow" } else { "Disallow" };
    let authors: Vec<_> = list(&meta["authors"]).iter().filter_map(Value::as_str).collect();
    // The misspellings are what the format uses.
    json!({
        "title": format!("{}, changed to VRM 0.x", meta["name"].as_str().unwrap()), "version": meta["version"],
        "author": authors.join(", "), "contactInformation": "", "reference": "", "texture": portrait,
        "allowedUserName": if meta["avatarPermission"] == "everyone" { "Everyone" } else { "OnlyAuthor" },
        "violentUssageName": allowed("allowExcessivelyViolentUsage"),
        "sexualUssageName": allowed("allowExcessivelySexualUsage"),
        "commercialUssageName": if meta["commercialUsage"] == "corporation" { "Allow" } else { "Disallow" },
        "licenseName": "Other", "otherLicenseUrl": meta["licenseUrl"], "otherPermissionUrl": "",
    })
}

fn bones(bones: &Value) -> Vec<Value> {
    let old = |name: &str| match name.strip_suffix("ThumbMetacarpal") {
        Some(side) => format!("{side}ThumbProximal"),
        None => name.replace("ThumbProximal", "ThumbIntermediate"),
    };
    let bones = bones.as_object().unwrap().iter();
    bones
        .map(|(name, bone)| json!({ "bone": old(name), "node": bone["node"], "useDefaultValues": true }))
        .collect()
}

fn first_person(vrm: &Value, world: &[Mat4], json: &Value) -> Value {
    let (look, head) = (&vrm["lookAt"], &vrm["humanoid"]["humanBones"]["head"]["node"]);
    let curve = |name: &str| {
        let map = &look[name];
        json!({ "curve": [0, 0, 0, 1, 1, 1, 1, 0], "xRange": map["inputMaxValue"], "yRange": map["outputScale"] })
    };
    let kind = |kind: &Value| match kind.as_str() {
        Some("both") => "Both",
        Some("firstPersonOnly") => "FirstPersonOnly",
        Some("thirdPersonOnly") => "ThirdPersonOnly",
        _ => "Auto",
    };
    let notes = list(&vrm["firstPerson"]["meshAnnotations"]).iter();
    let notes = notes.map(
        |n| json!({ "mesh": json["nodes"][index(&n["node"])]["mesh"], "firstPersonFlag": kind(&n["type"]) }),
    );
    json!({
        "firstPersonBone": head,
        "firstPersonBoneOffset": named(beside(world, index(head), &look["offsetFromHeadBone"])),
        "meshAnnotations": notes.collect::<Vec<_>>(),
        "lookAtTypeName": if look["type"] == "bone" { "Bone" } else { "BlendShape" },
        "lookAtHorizontalInner": curve("rangeMapHorizontalInner"),
        "lookAtHorizontalOuter": curve("rangeMapHorizontalOuter"),
        "lookAtVerticalDown": curve("rangeMapVerticalDown"),
        "lookAtVerticalUp": curve("rangeMapVerticalUp"),
    })
}

fn faces(expressions: &Value, json: &Value) -> Vec<Value> {
    let faces = expressions["preset"].as_object().unwrap().iter();
    let faces = faces.map(|(name, face)| {
        let preset = match name.as_str() {
            "happy" => "joy",
            "sad" => "sorrow",
            "relaxed" => "fun",
            "aa" => "a",
            "ih" => "i",
            "ou" => "u",
            "ee" => "e",
            "oh" => "o",
            "blinkLeft" => "blink_l",
            "blinkRight" => "blink_r",
            // Only the new format knows it.
            "surprised" => "unknown",
            other => &other.to_lowercase(),
        };
        let binds = list(&face["morphTargetBinds"]).iter().map(|bind| {
            let mesh = &json["nodes"][index(&bind["node"])]["mesh"];
            json!({ "mesh": mesh, "index": bind["index"], "weight": number(&bind["weight"]) * 100.0 })
        });
        json!({
            "name": name, "presetName": preset, "isBinary": face["isBinary"],
            "binds": binds.collect::<Vec<_>>(), "materialValues": [],
        })
    });
    faces.collect()
}

fn swing(springs: &Value, world: &[Mat4]) -> Value {
    let groups = list(&springs["colliderGroups"]).iter().map(|group| {
        let members: Vec<_> =
            list(&group["colliders"]).iter().map(|i| &springs["colliders"][index(i)]).collect();
        let node = index(&members[0]["node"]);
        assert!(members.iter().all(|m| index(&m["node"]) == node), "a group had only one bone");
        let mut balls = Vec::new();
        for member in members {
            let ball = |offset: Vec3, radius: &Value| json!({ "offset": named(offset), "radius": radius });
            let (sphere, capsule) = (&member["shape"]["sphere"], &member["shape"]["capsule"]);
            if sphere.is_object() {
                balls.push(ball(beside(world, node, &sphere["offset"]), &sphere["radius"]));
            } else {
                // There were only balls. This many leave no gaps for hair to get into.
                let [start, end] = ["offset", "tail"].map(|end| beside(world, node, &capsule[end]));
                let steps = (start.distance(end) / number(&capsule["radius"]) * 4.0).ceil().max(1.0) as usize;
                let places = (0..=steps).map(|i| start.lerp(end, i as f32 / steps as f32));
                balls.extend(places.map(|at| ball(at, &capsule["radius"])));
            }
        }
        json!({ "node": node, "colliders": balls })
    });
    let bones = list(&springs["springs"]).iter().map(|spring| {
        // All bones that move have the same settings as the first.
        let joint = &spring["joints"][0];
        let direction = if joint["gravityDir"].is_array() { vec3(&joint["gravityDir"]) } else { Vec3::NEG_Y };
        json!({
            "comment": spring["name"], "stiffiness": joint["stiffness"], "gravityPower": number(&joint["gravityPower"]),
            "gravityDir": named(direction * TURN * LEFT_HANDED), "dragForce": joint["dragForce"], "center": -1,
            "hitRadius": joint["hitRadius"], "bones": [joint["node"]], "colliderGroups": list(&spring["colliderGroups"]),
        })
    });
    json!({ "boneGroups": bones.collect::<Vec<_>>(), "colliderGroups": groups.collect::<Vec<_>>() })
}

fn material(material: &Value) -> Value {
    let toon = &material["extensions"]["VRMC_materials_mtoon"];
    let srgb = |color: &Value, alpha: f32| {
        let [r, g, b] = vec3(color).to_array().map(|c| match c <= 0.0031308 {
            true => c * 12.92,
            false => 1.055 * c.powf(1.0 / 2.4) - 0.055,
        });
        json!([r, g, b, alpha])
    };
    // The light has to come from between these two to give a color in between.
    let (shift, soft) = (number(&toon["shadingShiftFactor"]), 1.0 - number(&toon["shadingToonyFactor"]));
    let (darkest, brightest) = (-shift - soft, -shift + soft);
    let offset = toon["renderQueueOffsetNumber"].as_i64().unwrap_or(0);
    let writes_depth = toon["transparentWithZWrite"] == true;
    let (mode, queue, tag, keyword) = match material["alphaMode"].as_str() {
        Some("BLEND") if writes_depth => (3, 2501 + offset, "Transparent", "_ALPHABLEND_ON"),
        Some("BLEND") => (2, 3000 + offset, "Transparent", "_ALPHABLEND_ON"),
        Some("MASK") => (1, 2450, "TransparentCutout", "_ALPHATEST_ON"),
        _ => (0, 2000, "Opaque", ""),
    };
    let outline = match toon["outlineWidthMode"].as_str() {
        Some("worldCoordinates") => 1,
        Some("screenCoordinates") => 2,
        _ => 0,
    };
    let base = &material["pbrMetallicRoughness"];
    let glow = vec3(&material["emissiveFactor"]);
    let mut textures = json!({});
    for (name, texture) in [
        ("_MainTex", &base["baseColorTexture"]),
        ("_ShadeTexture", &toon["shadeMultiplyTexture"]),
        ("_BumpMap", &material["normalTexture"]),
        ("_EmissionMap", &material["emissiveTexture"]),
        ("_SphereAdd", &toon["matcapTexture"]),
        ("_RimTexture", &toon["rimMultiplyTexture"]),
        ("_OutlineWidthTexture", &toon["outlineWidthMultiplyTexture"]),
        ("_UvAnimMaskTexture", &toon["uvAnimationMaskTexture"]),
    ] {
        if texture.is_object() {
            textures[name] = texture["index"].clone();
        }
    }
    let mut keywords = json!({});
    for (keyword, is_on) in [
        (keyword, !keyword.is_empty()),
        ("_NORMALMAP", material["normalTexture"].is_object()),
        ("MTOON_OUTLINE_WIDTH_WORLD", outline == 1),
    ] {
        if is_on {
            keywords[keyword] = true.into();
        }
    }
    let blends = mode >= 2;
    json!({
        "name": material["name"], "shader": "VRM/MToon", "renderQueue": queue,
        "keywordMap": keywords, "tagMap": { "RenderType": tag }, "textureProperties": textures,
        "floatProperties": {
            "_Cutoff": material["alphaCutoff"].as_f64().unwrap_or(0.5),
            "_BumpScale": material["normalTexture"]["scale"].as_f64().unwrap_or(1.0),
            "_ReceiveShadowRate": 1, "_ShadingGradeRate": 1, "_LightColorAttenuation": 0,
            "_ShadeShift": darkest, "_ShadeToony": (brightest - 1.0) / (darkest - 1.0),
            "_IndirectLightIntensity": 1.0 - number(&toon["giEqualizationFactor"]),
            "_RimLightingMix": toon["rimLightingMixFactor"], "_RimFresnelPower": toon["parametricRimFresnelPowerFactor"],
            "_RimLift": toon["parametricRimLiftFactor"],
            "_OutlineWidthMode": outline, "_OutlineColorMode": 1, "_OutlineScaledMaxDistance": 1, "_OutlineCullMode": 1,
            // From meters to centimeters, or from a share of the screen to percent of half of it.
            "_OutlineWidth": number(&toon["outlineWidthFactor"]) * if outline == 2 { 200.0 } else { 100.0 },
            "_OutlineLightingMix": toon["outlineLightingMixFactor"].as_f64().unwrap_or(1.0),
            "_UvAnimScrollX": toon["uvAnimationScrollXSpeedFactor"],
            "_UvAnimScrollY": -number(&toon["uvAnimationScrollYSpeedFactor"]),
            "_UvAnimRotation": number(&toon["uvAnimationRotationSpeedFactor"]) / std::f32::consts::TAU,
            "_BlendMode": mode, "_CullMode": if material["doubleSided"] == true { 0 } else { 2 }, "_DebugMode": 0,
            "_SrcBlend": if blends { 5 } else { 1 }, "_DstBlend": if blends { 10 } else { 0 },
            "_ZWrite": i32::from(!blends || writes_depth), "_AlphaToMask": i32::from(mode == 1), "_MToonVersion": 32,
        },
        "vectorProperties": {
            "_Color": srgb(&base["baseColorFactor"], number(&base["baseColorFactor"][3])),
            "_ShadeColor": srgb(&toon["shadeColorFactor"], 1.0),
            "_EmissionColor": [glow.x, glow.y, glow.z, 1.0],
            "_RimColor": srgb(&toon["parametricRimColorFactor"], 1.0),
            "_OutlineColor": srgb(&toon["outlineColorFactor"], 1.0),
            "_MainTex": [0, 0, 1, 1], "_ShadeTexture": [0, 0, 1, 1], "_BumpMap": [0, 0, 1, 1], "_EmissionMap": [0, 0, 1, 1],
        },
    })
}

fn glb(json: &Value, data: &[u8]) -> Vec<u8> {
    let mut json = json.to_string().into_bytes();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut data = data.to_vec();
    data.resize(data.len().next_multiple_of(4), 0);
    let mut file = b"glTF\x02\0\0\0".to_vec();
    file.extend((28 + json.len() as u32 + data.len() as u32).to_le_bytes());
    for (kind, chunk) in [(b"JSON", json), (b"BIN\0", data)] {
        file.extend((chunk.len() as u32).to_le_bytes());
        file.extend(kind);
        file.extend(chunk);
    }
    file
}
