//! Test avatars are not part of the repository, as each has its own license.
//! `scripts/fetch-avatars.sh` downloads them; tests fail without them, or
//! are skipped if `SKIP_MISSING` is set.
#![allow(dead_code)]

use std::path::PathBuf;

/// VRM 1.0. Its eyes move with expressions.
pub const SAMPLE_A: &str = "sample-a.vrm";
/// VRM 1.0, with constraints. Its eyes are bones.
pub const SAMPLE_B: &str = "sample-b.vrm";
/// VRM 0.x: sample B, converted by `older.rs`.
pub const SAMPLE_0X: &str = "sample-0x.vrm";
pub const MOTION: &str = "sample.vrma";

pub fn avatar(name: &str) -> Option<Vec<u8>> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../avatars");
    let bytes = std::fs::read(folder.join(name)).ok();
    if bytes.is_none() {
        let skip = std::env::var_os("SKIP_MISSING").is_some();
        assert!(skip, "{name} is missing: run scripts/fetch-avatars.sh, see Tests in README.md");
        eprintln!("skipped: {name} is missing; run scripts/fetch-avatars.sh");
    }
    bytes
}

/// Builds `.vrma` files, so that tests can use motions made for them.
#[derive(Default)]
pub struct Motion {
    /// Bone, and its rotation as XYZ Euler angles in degrees at each key.
    pub bones: Vec<(&'static str, Vec<[f32; 3]>)>,
    /// Hips position at each key, with the hips at rest 1 m up.
    pub hips: Vec<[f32; 3]>,
    pub faces: Vec<(&'static str, Vec<f32>)>,
    /// Yaw in degrees at each key.
    pub gaze: Vec<f32>,
    pub seconds: f32,
    /// The time of each key. Spread evenly over `seconds` if empty.
    pub times: Vec<f32>,
    /// Extras of the animation and of the file.
    pub extras: [serde_json::Value; 2],
}

impl Motion {
    pub fn load(&self) -> std::sync::Arc<oxivrm::Animation> {
        std::sync::Arc::new(oxivrm::Animation::from_slice(&self.bytes()).unwrap())
    }

    pub fn bytes(&self) -> Vec<u8> {
        use oxivrm::{Bone, glam::*};
        use serde_json::{Value, json};
        let (mut bin, mut views, mut accessors) = (Vec::<u8>::new(), Vec::new(), Vec::new());
        let (mut samplers, mut channels) = (Vec::new(), Vec::new());
        let mut channel = |node: usize, path: &str, keys: Vec<Vec<f32>>| {
            let step = self.seconds / (keys.len().max(2) - 1) as f32;
            let times = match self.times.is_empty() {
                true => (0..keys.len()).map(|i| i as f32 * step).collect(),
                false => self.times.clone(),
            };
            let kind = if path == "rotation" { "VEC4" } else { "VEC3" };
            for (numbers, kind) in [(times, "SCALAR"), (keys.concat(), kind)] {
                let bytes: Vec<u8> = numbers.iter().flat_map(|v| v.to_le_bytes()).collect();
                views.push(json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len() }));
                accessors.push(json!({ "bufferView": views.len() - 1, "componentType": 5126, "count": keys.len(), "type": kind }));
                bin.extend(bytes);
            }
            samplers.push(json!({ "input": accessors.len() - 2, "output": accessors.len() - 1 }));
            channels.push(json!({ "sampler": samplers.len() - 1, "target": { "node": node, "path": path } }));
        };
        let turn = |[x, y, z]: [f32; 3]| {
            let [x, y, z] = [x, y, z].map(f32::to_radians);
            Quat::from_euler(EulerRot::XYZ, x, y, z).to_array().to_vec()
        };
        // Bones hang below each other as in the full humanoid, without rest rotations.
        let mut nodes: Vec<Value> = Vec::new();
        let mut names = serde_json::Map::new();
        for bone in Bone::ALL {
            let children: Vec<_> =
                Bone::ALL.iter().filter(|b| b.parent() == Some(bone)).map(|b| *b as usize).collect();
            let y = if bone == Bone::Hips { 1.0 } else { 0.1 };
            let mut node = json!({ "translation": [0.0, y, 0.0] });
            if !children.is_empty() {
                node["children"] = json!(children);
            }
            nodes.push(node);
            names.insert(bone.name().into(), json!({ "node": bone as usize }));
        }
        for (bone, keys) in &self.bones {
            let node = Bone::from_name(bone).unwrap() as usize;
            channel(node, "rotation", keys.iter().map(|k| turn(*k)).collect());
        }
        if !self.hips.is_empty() {
            channel(0, "translation", self.hips.iter().map(|k| k.to_vec()).collect());
        }
        let mut faces = serde_json::Map::new();
        for (name, keys) in &self.faces {
            faces.insert((*name).into(), json!({ "node": nodes.len() }));
            channel(nodes.len(), "translation", keys.iter().map(|w| vec![*w, 0.0, 0.0]).collect());
            nodes.push(json!({}));
        }
        let mut extension = json!({ "specVersion": "1.0", "humanoid": { "humanBones": names }, "expressions": { "preset": faces } });
        if !self.gaze.is_empty() {
            extension["lookAt"] = json!({ "node": nodes.len() });
            channel(nodes.len(), "rotation", self.gaze.iter().map(|yaw| turn([0.0, *yaw, 0.0])).collect());
            nodes.push(json!({}));
        }
        let mut json = serde_json::to_vec(&json!({
            "asset": { "version": "2.0" }, "nodes": nodes, "accessors": accessors, "bufferViews": views,
            "buffers": [{ "byteLength": bin.len() }], "extensionsUsed": ["VRMC_vrm_animation"],
            "animations": [{ "samplers": samplers, "channels": channels, "extras": self.extras[0] }], "extras": self.extras[1],
            "extensions": { "VRMC_vrm_animation": extension },
        }))
        .unwrap();
        json.resize(json.len().next_multiple_of(4), b' ');
        let mut glb = b"glTF".to_vec();
        glb.extend(2u32.to_le_bytes());
        glb.extend((28 + json.len() as u32 + bin.len() as u32).to_le_bytes());
        for (kind, chunk) in [(b"JSON", &json), (b"BIN\0", &bin)] {
            glb.extend((chunk.len() as u32).to_le_bytes());
            glb.extend(kind);
            glb.extend(chunk);
        }
        glb
    }
}
