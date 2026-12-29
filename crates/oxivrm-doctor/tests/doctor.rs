//! Tests on small avatars made here, and on the sample avatars.

use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    process::Command,
};

use oxivrm::{Gltf, Vrm};
use oxivrm_doctor::{Error, Level, Shrink, check, repair, shrink};
use serde_json::{Value, json};

/// Builds the parts of a file.
#[derive(Default)]
struct Builder {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Builder {
    fn view(&mut self, bytes: &[u8]) -> usize {
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        self.views.push(json!({ "buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len() }));
        self.bin.extend(bytes);
        self.views.len() - 1
    }

    fn floats(&mut self, kind: &str, width: usize, values: &[f32]) -> usize {
        let view = self.view(&values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        let count = values.len() / width;
        self.accessors
            .push(json!({ "bufferView": view, "componentType": 5126, "type": kind, "count": count }));
        self.accessors.len() - 1
    }

    fn indices(&mut self, values: &[u32]) -> usize {
        let view = self.view(&values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        let count = values.len();
        self.accessors
            .push(json!({ "bufferView": view, "componentType": 5125, "type": "SCALAR", "count": count }));
        self.accessors.len() - 1
    }
}

fn png(size: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let image = image::RgbaImage::from_fn(size, size, |x, y| image::Rgba(pixel(x, y)));
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

const SIDE: usize = 20;

/// A VRM 1.0 avatar: a stick figure with a square sheet, a face shape and four images.
fn avatar() -> (Value, Vec<u8>) {
    let mut b = Builder::default();
    let grid = |f: &dyn Fn(usize, usize) -> Vec<f32>| -> Vec<f32> {
        (0..SIDE * SIDE).flat_map(|i| f(i % SIDE, i / SIDE)).collect()
    };
    let position = b.floats("VEC3", 3, &grid(&|x, y| vec![x as f32 * 0.05, y as f32 * 0.05, 0.0]));
    b.accessors[position]["min"] = json!([0.0, 0.0, 0.0]);
    b.accessors[position]["max"] = json!([0.95, 0.95, 0.0]);
    let normal = b.floats("VEC3", 3, &grid(&|_, _| vec![0.0, 0.0, 1.0]));
    let weights = b.floats("VEC4", 4, &grid(&|_, _| vec![0.75, 0.25, 0.0, 0.0]));
    let joints: Vec<u8> = (0..SIDE * SIDE).flat_map(|_| [0u16, 1, 0, 0]).flat_map(u16::to_le_bytes).collect();
    let joints = b.view(&joints);
    b.accessors
        .push(json!({ "bufferView": joints, "componentType": 5123, "type": "VEC4", "count": SIDE * SIDE }));
    let joints = b.accessors.len() - 1;
    let smile = b.floats("VEC3", 3, &grid(&|x, y| vec![0.0, if (x, y) == (3, 2) { 0.01 } else { 0.0 }, 0.0]));
    let nothing = b.floats("VEC3", 3, &grid(&|_, _| vec![0.0; 3]));
    let corners = (0..(SIDE - 1) * (SIDE - 1)).map(|i| (i / (SIDE - 1) * SIDE + i % (SIDE - 1)) as u32);
    let side = SIDE as u32;
    let indices = corners.flat_map(|i| [i, i + 1, i + side, i + 1, i + side + 1, i + side]);
    let indices = b.indices(&indices.collect::<Vec<_>>());
    let picture = png(64, |x, y| [x as u8 * 4, y as u8 * 4, (x * y) as u8, 255]);
    let images = [
        picture.clone(),
        picture,
        png(64, |_, _| [10, 200, 30, 255]),
        png(32, |x, y| [x as u8, y as u8, 0, (x ^ y) as u8 * 8]),
        png(32, |x, _| [x as u8, 0, 0, 255]),
    ];
    let images: Vec<Value> = images
        .iter()
        .enumerate()
        .map(|(i, image)| json!({ "name": format!("image {i}"), "bufferView": b.view(image), "mimeType": "image/png" }))
        .collect();
    let mut nodes = Vec::new();
    let mut bones = serde_json::Map::new();
    let mut bone = |name: &str, place: [f32; 3], children: &[usize]| {
        bones.insert(name.into(), json!({ "node": nodes.len() }));
        let mut node = json!({ "name": format!("Bone {name}"), "translation": place });
        if !children.is_empty() {
            node["children"] = json!(children);
        }
        nodes.push(node);
    };
    bone("hips", [0.0, 1.0, 0.0], &[1, 5, 8]);
    bone("spine", [0.0, 0.1, 0.0], &[2]);
    bone("chest", [0.0, 0.1, 0.0], &[3, 11, 14]);
    bone("neck", [0.0, 0.2, 0.0], &[4]);
    bone("head", [0.0, 0.1, 0.0], &[]);
    for (side, x) in [("left", 0.1), ("right", -0.1)] {
        let next = if x > 0.0 { 6 } else { 9 };
        bone(&format!("{side}UpperLeg"), [x, 0.0, 0.0], &[next]);
        bone(&format!("{side}LowerLeg"), [0.0, -0.4, 0.0], &[next + 1]);
        bone(&format!("{side}Foot"), [0.0, -0.4, 0.0], &[]);
    }
    for (side, x) in [("left", 0.2), ("right", -0.2)] {
        let next = if x > 0.0 { 12 } else { 15 };
        bone(&format!("{side}UpperArm"), [x, 0.1, 0.0], &[next]);
        bone(&format!("{side}LowerArm"), [x, 0.0, 0.0], &[next + 1]);
        bone(&format!("{side}Hand"), [x, 0.0, 0.0], &[]);
    }
    nodes.push(json!({ "name": "Sheet", "mesh": 0, "skin": 0 }));
    let smile_bind = json!([{ "node": 17, "index": 0, "weight": 1.0 }]);
    let json = json!({
        "asset": { "version": "2.0", "copyright": "somebody" },
        "extensionsUsed": ["VRMC_vrm", "VRMC_springBone"],
        "scene": 0,
        "scenes": [{ "nodes": [0, 17] }],
        "nodes": nodes,
        "meshes": [{ "name": "Sheet", "primitives": [{
            "attributes": { "POSITION": position, "NORMAL": normal, "WEIGHTS_0": weights, "JOINTS_0": joints },
            "indices": indices,
            "material": 0,
            "targets": [{ "POSITION": smile, "NORMAL": nothing }, { "POSITION": nothing, "NORMAL": nothing }]
        }] }],
        "skins": [{ "joints": [0, 1] }],
        "materials": [
            { "name": "Skin", "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } },
              "emissiveTexture": { "index": 1 }, "normalTexture": { "index": 3 } },
            { "name": "Flat", "pbrMetallicRoughness": { "baseColorTexture": { "index": 2 } } }
        ],
        "textures": [{ "source": 0 }, { "source": 1 }, { "source": 2 }, { "source": 3 }, { "source": 4 }],
        "images": images,
        "accessors": b.accessors,
        "bufferViews": b.views,
        "buffers": [{ "byteLength": b.bin.len() }],
        "extensions": {
            "VRMC_vrm": {
                "specVersion": "1.0",
                "meta": { "name": "Test", "authors": ["A", "B"], "licenseUrl": "https://example.com/license",
                          "modification": "prohibited", "thumbnailImage": 3 },
                "humanoid": { "humanBones": bones },
                "expressions": { "preset": {
                    "relaxed": { "morphTargetBinds": smile_bind }, "happy": { "morphTargetBinds": smile_bind }
                } }
            },
            "VRMC_springBone": {
                "specVersion": "1.0",
                "colliders": [{ "node": 2, "shape": { "sphere": { "radius": 0.1 } } },
                              { "node": 0, "shape": { "sphere": { "radius": 0.2 } } }],
                "colliderGroups": [{ "colliders": [0, 1] }],
                "springs": [{ "name": "neck", "joints": [{ "node": 3 }, { "node": 4 }], "colliderGroups": [0] }]
            }
        }
    });
    (json, b.bin)
}

fn glb(json: &Value, bin: &[u8]) -> Vec<u8> {
    glb_text(&json.to_string(), bin)
}

fn glb_text(json: &str, bin: &[u8]) -> Vec<u8> {
    let (mut json, mut bin) = (json.as_bytes().to_vec(), bin.to_vec());
    json.resize(json.len().next_multiple_of(4), b' ');
    bin.resize(bin.len().next_multiple_of(4), 0);
    let word = |n: usize| (n as u32).to_le_bytes();
    let head =
        [&b"glTF"[..], &word(2), &word(28 + json.len() + bin.len()), &word(json.len()), b"JSON"].concat();
    [&head[..], &json, &word(bin.len()), b"BIN\0", &bin].concat()
}

fn parsed(file: &[u8]) -> Value {
    let length = u32::from_le_bytes(file[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&file[20..20 + length]).unwrap()
}

fn print(values: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    values.hash(&mut hasher);
    hasher.finish()
}

/// Everything that a renderer reads, through the reader of the core library.
fn contents(file: &[u8]) -> Vec<String> {
    let gltf = Gltf::from_slice(file).unwrap();
    let mut out = Vec::new();
    for primitive in gltf.json.meshes.iter().flat_map(|m| &m.primitives) {
        for (name, accessor) in primitive.attributes.iter().chain(primitive.targets.iter().flatten()) {
            let values: Vec<f32> = gltf.read_f32(*accessor).unwrap().iter().map(|v| v + 0.0).collect();
            out.push(format!(
                "{name} {} {:x}",
                values.len(),
                print(&values.iter().map(|v| v.to_bits()).collect::<Vec<_>>())
            ));
        }
        out.push(format!("{:x?}", primitive.indices.map(|i| print(&gltf.read_u32(i).unwrap()))));
    }
    let picture = |texture: usize| {
        let image = gltf.image_bytes(gltf.json.textures[texture].source.unwrap()).unwrap();
        image::load_from_memory(&image).unwrap().into_rgba8()
    };
    for material in Vrm::from_gltf(&gltf).unwrap().materials {
        for texture in [material.color_texture, material.normal_texture, material.emission_texture] {
            let picture = texture.map(|t| picture(t.texture));
            // An image of one color may have any size.
            let flat = picture.as_ref().is_some_and(|p| p.pixels().all(|q| q == p.get_pixel(0, 0)));
            out.push(match flat {
                true => format!("{:?}", picture.unwrap().get_pixel(0, 0)),
                false => format!("{:x?}", picture.map(|p| print(&p.into_raw()))),
            });
        }
    }
    out
}

#[test]
fn a_healthy_file_has_no_problems_and_stays_the_same() {
    let (json, bin) = avatar();
    let file = glb(&json, &bin);
    let report = check(&file).unwrap();
    let problems: Vec<_> = report.findings.iter().filter(|f| f.level != Level::Note).collect();
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(repair(&file).unwrap().0, file);
    let facts = report.facts;
    assert_eq!((facts.format, facts.name.as_str(), facts.triangles), ("VRM 1.0", "Test", 722));
    assert_eq!((facts.authors.len(), facts.allows_changes, facts.largest_image), (2, Some(false), 64));
}

#[test]
fn shrinking_loses_nothing() {
    let (json, bin) = avatar();
    let file = glb(&json, &bin);
    let small = shrink(&file, &Shrink::default()).unwrap();
    assert!(small.file.len() * 2 < file.len(), "{} of {}", small.file.len(), file.len());
    assert_eq!(contents(&small.file), contents(&file));
    // The avatar holds one image twice, which counts as well.
    let listed: u64 = small.savings.iter().map(|s| s.bytes).sum();
    assert_eq!(listed as usize, file.len() - small.file.len(), "{:?}", small.savings);
    let new = parsed(&small.file);
    // The unused image is gone, and the equal ones are one.
    assert_eq!(new["images"].as_array().unwrap().len(), 3);
    assert!(small.image_memory < small.report.facts.image_memory);
    assert_eq!(new["asset"], json["asset"]);
    assert_eq!(new["nodes"], json["nodes"]);
    let (new, old) = (&new["extensions"], &json["extensions"]);
    assert_eq!(new["VRMC_springBone"], old["VRMC_springBone"]);
    // Order counts as well: apps list expressions in the order of the file.
    assert_eq!(new["VRMC_vrm"]["expressions"].to_string(), old["VRMC_vrm"]["expressions"].to_string());
    for key in ["name", "authors", "licenseUrl", "modification"] {
        assert_eq!(new["VRMC_vrm"]["meta"][key], old["VRMC_vrm"]["meta"][key]);
    }
    let again = shrink(&small.file, &Shrink::default()).unwrap();
    assert_eq!(again.file, small.file, "shrinking twice changes nothing more");
}

#[test]
fn only_a_choice_changes_images() {
    let (json, bin) = avatar();
    let file = glb(&json, &bin);
    let options = Shrink { max_image_size: Some(16), jpeg_quality: Some(90) };
    let small = shrink(&file, &options).unwrap().file;
    let gltf = Gltf::from_slice(&small).unwrap();
    for i in 0..gltf.json.images.len() {
        let bytes = gltf.image_bytes(i).unwrap();
        let image = image::load_from_memory(&bytes).unwrap();
        assert!(image.width() <= 16 && image.height() <= 16);
        let jpeg = gltf.json.images[i].mime_type.as_deref() == Some("image/jpeg");
        assert!(!(jpeg && image.color().has_alpha()));
    }
    // The transparent image is also the normal map, so it must not become a JPEG.
    let vrm = Vrm::from_gltf(&gltf).unwrap();
    let normal = gltf.json.textures[vrm.materials[0].normal_texture.unwrap().texture].source.unwrap();
    assert_eq!(gltf.json.images[normal].mime_type.as_deref(), Some("image/png"));
    assert_eq!(contents(&small)[..7], contents(&file)[..7], "meshes stay");
}

#[test]
fn images_behind_an_extension_keep_their_format() {
    let options = Shrink { max_image_size: Some(16), jpeg_quality: Some(50) };
    for options in [Shrink::default(), options] {
        for flat in [true, false] {
            let (mut json, mut bin) = avatar();
            let pixel =
                |x: u32, y: u32| if flat { [9, 8, 7, 255] } else { [x as u8 * 4, y as u8 * 4, x as u8, 255] };
            let picture = image::load_from_memory(&png(64, pixel)).unwrap();
            let mut webp = std::io::Cursor::new(Vec::new());
            picture.write_to(&mut webp, image::ImageFormat::WebP).unwrap();
            let webp = webp.into_inner();
            bin.resize(bin.len().next_multiple_of(4), 0);
            let view = json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": webp.len() });
            bin.extend(&webp);
            json["buffers"][0]["byteLength"] = json!(bin.len());
            let views = json["bufferViews"].as_array_mut().unwrap();
            views.push(view);
            let view = views.len() - 1;
            json["images"][2] = json!({ "bufferView": view, "mimeType": "image/webp" });
            json["textures"][2] = json!({ "extensions": { "EXT_texture_webp": { "source": 2 } } });
            json["extensionsUsed"].as_array_mut().unwrap().push("EXT_texture_webp".into());
            let small = shrink(&glb(&json, &bin), &options).unwrap().file;
            let gltf = Gltf::from_slice(&small).unwrap();
            let image = gltf.json.images.iter().position(|i| i.mime_type.as_deref() == Some("image/webp"));
            assert_eq!(gltf.image_bytes(image.expect("the image is still WebP")).unwrap(), webp);
        }
    }
}

#[test]
fn unknown_extensions_keep_their_references() {
    let (mut json, bin) = avatar();
    json["extensions"]["ACME_stickers"] = json!({ "image": 4, "accessor": 0 });
    json["extensionsUsed"].as_array_mut().unwrap().push("ACME_stickers".into());
    let file = glb(&json, &bin);
    let small = shrink(&file, &Shrink::default()).unwrap().file;
    assert!(small.len() < file.len());
    let new = parsed(&small);
    assert_eq!(new["accessors"].as_array().unwrap().len(), json["accessors"].as_array().unwrap().len());
    assert_eq!(new["images"].as_array().unwrap().len(), 5);
    assert_eq!(contents(&small), contents(&file));
}

#[test]
fn a_file_without_images_gets_no_empty_lists() {
    let (mut json, bin) = avatar();
    let root = json.as_object_mut().unwrap();
    for key in ["textures", "images", "materials"] {
        root.remove(key);
    }
    json["meshes"][0]["primitives"][0].as_object_mut().unwrap().remove("material");
    json["extensions"]["VRMC_vrm"]["meta"].as_object_mut().unwrap().remove("thumbnailImage");
    let small = parsed(&shrink(&glb(&json, &bin), &Shrink::default()).unwrap().file);
    let mut keys: Vec<_> = small.as_object().unwrap().keys().collect();
    let mut expected: Vec<_> = json.as_object().unwrap().keys().collect();
    keys.sort();
    expected.sort();
    assert_eq!(keys, expected);
}

/// Damages the avatar, and expects one repair that leaves nothing to complain about.
fn repaired(message: &str, damage: impl FnOnce(&mut Value, &mut Vec<u8>)) -> Value {
    let (mut json, mut bin) = avatar();
    damage(&mut json, &mut bin);
    let (file, report) = repair(&glb(&json, &bin)).unwrap();
    let found = report.findings.iter().any(|f| f.repair.is_some() && f.message.contains(message));
    assert!(found, "{message:?} is not in {:?}", report.findings);
    let after = check(&file).unwrap();
    let left: Vec<_> = after.findings.iter().filter(|f| f.level != Level::Note).collect();
    assert!(left.is_empty(), "{left:?}");
    assert!(Vrm::from_slice(&file).unwrap().warnings.is_empty());
    shrink(&file, &Shrink::default()).unwrap();
    parsed(&file)
}

#[test]
fn damaged_meshes_are_repaired() {
    let start = |j: &Value, attribute: &str| {
        let accessor = j["meshes"][0]["primitives"][0]["attributes"][attribute].as_u64().unwrap() as usize;
        let view = j["accessors"][accessor]["bufferView"].as_u64().unwrap() as usize;
        j["bufferViews"][view]["byteOffset"].as_u64().unwrap() as usize
    };
    let triangles = |json: &Value| {
        let indices = json["meshes"][0]["primitives"][0]["indices"].as_u64().unwrap() as usize;
        json["accessors"][indices]["count"].as_u64().unwrap() / 3
    };
    let fixed = repaired("NaN", |j, bin| {
        let at = start(j, "POSITION");
        bin[at..at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    });
    // The corner belonged to a single triangle.
    assert_eq!(triangles(&fixed), 721);
    // The other coordinates stay, and count for the size of the mesh.
    let fixed = repaired("NaN", |j, bin| {
        let at = start(j, "POSITION");
        bin[at..at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        bin[at + 4..at + 8].copy_from_slice(&(-3.0f32).to_le_bytes());
    });
    assert_eq!(fixed["accessors"][0]["min"], json!([0.0, -3.0, 0.0]));
    let fixed = repaired("vertices that do not exist", |j, bin| {
        let view = j["accessors"][j["meshes"][0]["primitives"][0]["indices"].as_u64().unwrap() as usize]["bufferView"]
            .as_u64()
            .unwrap() as usize;
        let at = j["bufferViews"][view]["byteOffset"].as_u64().unwrap() as usize;
        bin[at..at + 4].copy_from_slice(&5000u32.to_le_bytes());
    });
    assert_eq!(triangles(&fixed), 721);
    repaired("do not add up to 1", |j, bin| {
        let at = start(j, "WEIGHTS_0");
        bin[at..at + 4].copy_from_slice(&3.0f32.to_le_bytes());
    });
    repaired("bones that the mesh does not have", |j, bin| {
        let at = start(j, "JOINTS_0");
        bin[at..at + 2].copy_from_slice(&9u16.to_le_bytes());
    });
    let fixed = repaired("without its right size", |j, _| {
        j["accessors"][0]["max"] = json!([0.1, 0.1, 0.0]);
    });
    assert_eq!(fixed["accessors"][0]["max"][0].as_f64().unwrap() as f32, 0.95);

    // Without any joints there is nothing to give the vertices to.
    let (mut json, bin) = avatar();
    json["skins"][0]["joints"] = json!([]);
    let (file, _) = repair(&glb(&json, &bin)).unwrap();
    assert!(!check(&file).unwrap().can_be_repaired());
}

#[test]
fn damaged_avatars_are_repaired() {
    let bones = |j: &Value| j["extensions"]["VRMC_vrm"]["humanoid"]["humanBones"].clone();
    let fixed = repaired("found in the skeleton: spine", |j, _| {
        let bones = j["extensions"]["VRMC_vrm"]["humanoid"]["humanBones"].as_object_mut().unwrap();
        bones.remove("spine");
    });
    assert_eq!(bones(&fixed)["spine"]["node"], 1);
    repaired("without a place", |j, _| {
        j["extensions"]["VRMC_vrm"]["humanoid"]["humanBones"]["leftEye"] = json!({ "node": 99 });
    });
    let fixed = repaired("obstacles for springs without a bone", |j, _| {
        j["extensions"]["VRMC_springBone"]["colliders"][0]["node"] = json!(-1);
    });
    // The other collider moved up, and its group follows it.
    assert_eq!(fixed["extensions"]["VRMC_springBone"]["colliderGroups"][0]["colliders"], json!([0]));
    let fixed = repaired("in the list for custom ones", |j, _| {
        j["extensions"]["VRMC_vrm"]["expressions"]["custom"] =
            json!({ "happy": {}, "angry": {}, "wink": {} });
    });
    let expressions = &fixed["extensions"]["VRMC_vrm"]["expressions"];
    assert!(expressions["preset"]["angry"].is_object());
    assert!(expressions["custom"]["happy (custom)"].is_object());
    repaired("does not say that it uses VRMC_springBone", |j, _| j["extensionsUsed"] = json!(["VRMC_vrm"]));
    repaired("written as text", |j, _| {
        j["extensions"]["VRMC_springBone"]["springs"][0]["joints"][0]["dragForce"] = json!("0.4");
    });
}

#[test]
fn damaged_references_and_images_are_repaired() {
    repaired("parts that do not exist", |j, _| j["nodes"][17]["skin"] = json!(-1));
    repaired("attached in two places", |j, _| j["nodes"][4]["children"] = json!([0]));
    repaired("without a value", |j, _| j["nodes"][4]["children"] = Value::Null);
    let fixed = repaired("decimal point", |j, _| j["nodes"][17]["mesh"] = json!(0.0));
    assert_eq!(fixed["nodes"][17]["mesh"].to_string(), "0");
    repaired("wrong kind of file", |j, _| j["images"][0]["mimeType"] = json!("image/jpeg"));
    let fixed = repaired("cannot be read", |j, bin| {
        let view = j["images"][0]["bufferView"].as_u64().unwrap() as usize;
        let at = j["bufferViews"][view]["byteOffset"].as_u64().unwrap() as usize;
        bin[at + 40..at + 60].fill(0);
    });
    assert!(fixed["materials"][0]["pbrMetallicRoughness"].get("baseColorTexture").is_none());
    assert_eq!(fixed["images"].as_array().unwrap().len(), 4);
    assert_eq!(fixed["materials"][0]["emissiveTexture"]["index"], 1);
}

#[test]
fn damaged_containers_are_repaired() {
    let (json, bin) = avatar();
    let mut wrong_length = glb(&json, &bin);
    wrong_length[8] ^= 1;
    let not_a_number = json.to_string().replacen("\"specVersion\"", "\"x\":NaN,\"specVersion\"", 1);
    for (file, message) in [
        (wrong_length, "wrong length"),
        (glb_text(&format!("\u{feff}{json}"), &bin), "byte order mark"),
        (glb_text(&not_a_number, &bin), "NaN"),
    ] {
        let (fixed, report) = repair(&file).unwrap();
        assert!(report.findings.iter().any(|f| f.message.contains(message)), "{message}");
        assert!(!check(&fixed).unwrap().can_be_repaired());
    }
    assert!(matches!(check(b"hello"), Err(Error::NotGltf)));
    assert!(matches!(check(b""), Err(Error::NotGltf)));
}

#[test]
fn what_only_the_author_knows_is_reported_and_left() {
    let (mut json, bin) = avatar();
    json["extensions"]["VRMC_vrm"].as_object_mut().unwrap().remove("meta");
    let bones = json["extensions"]["VRMC_vrm"]["humanoid"]["humanBones"].as_object_mut().unwrap();
    bones.remove("leftHand");
    let (file, report) = repair(&glb(&json, &bin)).unwrap();
    for message in ["license are missing", "refuse the avatar: leftHand"] {
        assert!(
            report.findings.iter().any(|f| f.message.contains(message) && f.repair.is_none()),
            "{message}"
        );
    }
    assert!(parsed(&file)["extensions"]["VRMC_vrm"].get("meta").is_none());
}

#[test]
fn damage_never_crashes_it() {
    let (json, bin) = avatar();
    let file = glb(&json, &bin);
    let mut random = 1u32;
    let mut next = |below: usize| {
        random = random.wrapping_mul(1664525).wrapping_add(1013904223);
        (random >> 8) as usize % below
    };
    let json_end = 20 + u32::from_le_bytes(file[12..16].try_into().unwrap()) as usize;
    for i in 0..150 {
        let mut damaged = file.clone();
        // Digits stay digits, so that the damage gets past the JSON parser.
        for _ in 0..1 + next(4) {
            let at = 20 + next(json_end - 20);
            if damaged[at].is_ascii_digit() {
                damaged[at] = b'0' + next(10) as u8;
            }
            let at = json_end + next(file.len() - json_end);
            damaged[at] = next(256) as u8;
        }
        if i % 10 == 0 {
            damaged.truncate(next(file.len()));
        }
        if let Ok((fixed, _)) = repair(&damaged) {
            check(&fixed).unwrap();
        }
    }
}

#[test]
fn the_command_line_tool_never_replaces_the_original() {
    let folder = std::env::temp_dir().join(format!("oxivrm-doctor-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let (json, bin) = avatar();
    let (file, path) = (glb(&json, &bin), folder.join("me.vrm"));
    fs::write(&path, &file).unwrap();
    let run = |arguments: &[&str]| {
        let tool =
            Command::new(env!("CARGO_BIN_EXE_oxivrm-doctor")).args(arguments).arg(&path).output().unwrap();
        tool.status.success()
    };
    let own = path.to_str().unwrap();
    assert!(run(&["check"]) && run(&[]));
    assert!(!run(&["shrink", "--force", "-o", own]));
    assert!(run(&["shrink"]));
    assert!(!run(&["shrink"]), "an earlier result is not replaced without --force");
    assert!(run(&["shrink", "--force"]));
    assert!(!run(&["shrink", "--quality", "3"]));
    assert_eq!(fs::read(&path).unwrap(), file);
    assert!(fs::read(folder.join("me.small.vrm")).unwrap().len() < file.len());
    let count = fs::read_dir(&folder).unwrap().count();
    fs::remove_dir_all(&folder).unwrap();
    assert_eq!(count, 2);
}

#[test]
fn sample_avatars_shrink_without_loss() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../avatars");
    let names = ["sample-0x.vrm", "sample-b.vrm", "sample-a.vrm"];
    // Packing images takes a minute without optimization.
    for name in names.iter().take(if cfg!(debug_assertions) { 1 } else { 3 }) {
        let Ok(file) = fs::read(folder.join(name)) else {
            assert!(
                std::env::var_os("SKIP_MISSING").is_some(),
                "run scripts/fetch-avatars.sh, see Tests in README.md"
            );
            eprintln!("skipped: run scripts/fetch-avatars.sh");
            continue;
        };
        let report = check(&file).unwrap();
        assert!(report.findings.iter().all(|f| f.level != Level::Error), "{name}: {:?}", report.findings);
        let small = shrink(&file, &Shrink::default()).unwrap();
        assert!(small.file.len() * 10 < file.len() * 9, "{name}: {} of {}", small.file.len(), file.len());
        assert!(contents(&small.file) == contents(&file), "{name}");
        let listed: u64 = small.savings.iter().map(|s| s.bytes).sum();
        assert!(
            listed.abs_diff((file.len() - small.file.len()) as u64) < 1000,
            "{name}: {:?}",
            small.savings
        );
        let [old, new] = [&file, &small.file].map(|f| Vrm::from_slice(f).unwrap());
        assert_eq!(new.warnings, old.warnings);
        assert_eq!((new.meta.name, new.meta.authors), (old.meta.name, old.meta.authors));
    }
}

#[test]
fn files_made_to_do_harm_do_not_stop_it() {
    // A chain of nodes that takes forever to walk along again and again.
    let (mut json, bin) = avatar();
    let nodes = json["nodes"].as_array_mut().unwrap();
    let first = nodes.len();
    nodes.extend((0..200_000).map(|i| json!({ "children": [first + i + 1] })));
    nodes.push(json!({ "children": [first] }));
    let report = check(&glb(&json, &bin)).unwrap();
    assert!(report.findings.iter().any(|f| f.message.contains("in a circle")), "{:?}", report.findings);

    // Thousands of parts that all use the same megabyte.
    let (mut json, mut bin) = avatar();
    bin.resize(1 << 20, 0);
    json["buffers"][0]["byteLength"] = (1 << 20).into();
    let views = json["bufferViews"].as_array_mut().unwrap();
    views.extend((0..10_000).map(|_| json!({ "buffer": 0, "byteLength": 1 << 20 })));
    assert!(matches!(check(&glb(&json, &bin)), Err(Error::Overlapping)));
}
