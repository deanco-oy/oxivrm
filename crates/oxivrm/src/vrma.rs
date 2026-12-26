//! Writes `.vrma` files.

use glam::Vec3;
use serde_json::{Map, Value, json};

use crate::{
    animation::{Animation, Interpolation, Track},
    expression::Preset,
    humanoid::Bone,
};

impl Animation {
    /// The content of a `.vrma` file with this animation, which other programs can
    /// read too. Keys, name and `extras` stay as they are.
    pub fn to_vrma(&self) -> Vec<u8> {
        let places = self.places();
        let height = places[Bone::Hips as usize].map_or(1.0, |hips| hips.y);
        // The format wants all bones that every avatar has, moving or not.
        let bones: Vec<(Bone, Vec3)> =
            Bone::ALL.into_iter().filter_map(|b| Some((b, places[b as usize]?))).collect();
        let place = |bone: Bone| bones.iter().position(|(b, _)| *b == bone);
        let parent = |bone: Bone| std::iter::successors(bone.parent(), |b| b.parent()).find_map(place);
        let mut nodes: Vec<Value> = Vec::new();
        let mut names = Map::new();
        for (i, (bone, position)) in bones.iter().enumerate() {
            let offset = *position - parent(*bone).map_or(Vec3::ZERO, |p| bones[p].1);
            let mut node = json!({ "name": bone.name(), "translation": offset.to_array() });
            let children: Vec<_> = (0..bones.len()).filter(|c| parent(bones[*c].0) == Some(i)).collect();
            if !children.is_empty() {
                node["children"] = json!(children);
            }
            nodes.push(node);
            names.insert(bone.name().into(), json!({ "node": i }));
        }

        let mut file = File { duration: self.duration, ..File::default() };
        let ends = self.bones.iter().map(|(_, t)| t.times.last());
        let ends = ends.chain(self.faces.iter().map(|(_, t)| t.times.last()));
        let ends = ends.chain([self.hips.as_ref().and_then(|t| t.times.last())]);
        let ends = ends.chain([self.gaze.as_ref().and_then(|t| t.times.last())]);
        // One track has to say how long the animation is.
        file.is_long_enough = self.duration <= 0.0 || ends.flatten().any(|end| *end >= self.duration);
        for (bone, track) in &self.bones {
            if let Some(node) = place(*bone) {
                file.track(node, "rotation", track, |q| q.to_array());
            }
        }
        if let Some(track) = &self.hips {
            file.track(0, "translation", track, |p| (p * height).to_array());
        }
        let mut roots = vec![0];
        let mut root = |nodes: &mut Vec<Value>, name: &str| {
            roots.push(nodes.len());
            nodes.push(json!({ "name": name }));
            nodes.len() - 1
        };
        let (mut presets, mut customs) = (Map::new(), Map::new());
        for (name, track) in &self.faces {
            let node = root(&mut nodes, name);
            file.track(node, "translation", track, |w| w.to_array());
            let group = if Preset::from_name(name).is_some() { &mut presets } else { &mut customs };
            group.insert(name.clone(), json!({ "node": node }));
        }
        let mut extension = json!({ "specVersion": "1.0", "humanoid": { "humanBones": names } });
        for (group, faces) in [("preset", presets), ("custom", customs)] {
            if !faces.is_empty() {
                extension["expressions"][group] = Value::Object(faces);
            }
        }
        if let Some(track) = &self.gaze {
            let node = root(&mut nodes, "lookAt");
            file.track(node, "rotation", track, |q| q.to_array());
            extension["lookAt"] = json!({ "node": node, "offsetFromHeadBone": [0.0, 0.06, 0.0] });
        }
        if file.channels.is_empty() {
            // glTF does not allow an animation without channels, so this moves nothing.
            let still =
                Track { times: vec![0.0], values: vec![Vec3::ZERO], interpolation: Interpolation::Step };
            let node = root(&mut nodes, "empty");
            file.track(node, "translation", &still, |p| p.to_array());
        }

        let mut animation = json!({ "samplers": file.samplers, "channels": file.channels });
        if let Some(name) = &self.name {
            animation["name"] = json!(name);
        }
        if !self.extras.is_null() {
            animation["extras"] = self.extras.clone();
        }
        let json = json!({
            "asset": { "version": "2.0", "generator": concat!("oxivrm ", env!("CARGO_PKG_VERSION")) },
            "scene": 0,
            "scenes": [{ "nodes": roots }],
            "nodes": nodes,
            "accessors": file.accessors,
            "bufferViews": file.views,
            "buffers": [{ "byteLength": file.bytes.len() }],
            "animations": [animation],
            "extensionsUsed": ["VRMC_vrm_animation"],
            "extensions": { "VRMC_vrm_animation": extension },
        });
        let mut text = json.to_string().into_bytes();
        text.resize(text.len().next_multiple_of(4), b' ');
        let mut out = b"glTF\x02\0\0\0".to_vec();
        out.extend((28 + text.len() as u32 + file.bytes.len() as u32).to_le_bytes());
        for (kind, chunk) in [(b"JSON", &text), (b"BIN\0", &file.bytes)] {
            out.extend((chunk.len() as u32).to_le_bytes());
            out.extend(kind);
            out.extend(chunk);
        }
        out
    }

    /// Where the bones go that the file needs. Those that nobody placed get
    /// ordinary proportions.
    fn places(&self) -> [Option<Vec3>; Bone::COUNT] {
        let known = |bone: Bone| self.skeleton.iter().find(|(b, _)| *b == bone).map(|(_, p)| *p);
        let height = known(Bone::Hips).map(|hips| hips.y).filter(|height| *height > 1e-3);
        let known = |bone: Bone| height.and_then(|_| known(bone));
        let mut places = [Vec3::ZERO; Bone::COUNT];
        for bone in Bone::ALL {
            let above = bone.parent().map_or(Vec3::ZERO, |p| places[p as usize]);
            places[bone as usize] =
                known(bone).unwrap_or_else(|| above + offset(bone) * height.unwrap_or(1.0));
        }
        std::array::from_fn(|i| {
            let bone = Bone::ALL[i];
            let needed = Bone::REQUIRED.contains(&bone)
                || known(bone).is_some()
                || self.bones.iter().any(|(b, _)| *b == bone);
            needed.then_some(places[i])
        })
    }
}

/// From the parent to the bone in a T-pose, for hips at a height of 1.
fn offset(bone: Bone) -> Vec3 {
    use Bone::*;
    let left = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    let right = |x: f32, y: f32, z: f32| Vec3::new(-x, y, z);
    match bone {
        Hips => Vec3::Y,
        Spine => Vec3::Y * 0.1,
        Chest | UpperChest => Vec3::Y * 0.12,
        Neck => Vec3::Y * 0.16,
        Head => Vec3::Y * 0.09,
        Jaw => Vec3::new(0.0, 0.02, 0.03),
        LeftEye => left(0.03, 0.07, 0.08),
        RightEye => right(0.03, 0.07, 0.08),
        LeftUpperLeg => left(0.09, -0.05, 0.0),
        RightUpperLeg => right(0.09, -0.05, 0.0),
        LeftLowerLeg | RightLowerLeg | LeftFoot | RightFoot => Vec3::Y * -0.43,
        LeftToes | RightToes => Vec3::new(0.0, -0.07, 0.13),
        LeftShoulder => left(0.03, 0.1, 0.0),
        RightShoulder => right(0.03, 0.1, 0.0),
        LeftUpperArm => left(0.13, 0.0, 0.0),
        RightUpperArm => right(0.13, 0.0, 0.0),
        LeftLowerArm => left(0.28, 0.0, 0.0),
        RightLowerArm => right(0.28, 0.0, 0.0),
        LeftHand => left(0.25, 0.0, 0.0),
        RightHand => right(0.25, 0.0, 0.0),
        LeftThumbMetacarpal => left(0.03, -0.01, 0.025),
        RightThumbMetacarpal => right(0.03, -0.01, 0.025),
        LeftIndexProximal => left(0.09, 0.0, 0.025),
        RightIndexProximal => right(0.09, 0.0, 0.025),
        LeftMiddleProximal => left(0.09, 0.0, 0.005),
        RightMiddleProximal => right(0.09, 0.0, 0.005),
        LeftRingProximal => left(0.09, 0.0, -0.015),
        RightRingProximal => right(0.09, 0.0, -0.015),
        LeftLittleProximal => left(0.08, 0.0, -0.035),
        RightLittleProximal => right(0.08, 0.0, -0.035),
        LeftThumbProximal | LeftThumbDistal => left(0.025, 0.0, 0.025),
        RightThumbProximal | RightThumbDistal => right(0.025, 0.0, 0.025),
        LeftIndexIntermediate
        | LeftMiddleIntermediate
        | LeftRingIntermediate
        | LeftLittleIntermediate
        | LeftIndexDistal
        | LeftMiddleDistal
        | LeftRingDistal
        | LeftLittleDistal => left(0.03, 0.0, 0.0),
        RightIndexIntermediate
        | RightMiddleIntermediate
        | RightRingIntermediate
        | RightLittleIntermediate
        | RightIndexDistal
        | RightMiddleDistal
        | RightRingDistal
        | RightLittleDistal => right(0.03, 0.0, 0.0),
    }
}

#[derive(Default)]
struct File {
    bytes: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    samplers: Vec<Value>,
    channels: Vec<Value>,
    duration: f32,
    is_long_enough: bool,
}

impl File {
    fn numbers(&mut self, numbers: impl Iterator<Item = f32>) {
        let start = self.bytes.len();
        numbers.for_each(|v| self.bytes.extend(v.to_le_bytes()));
        self.views.push(json!({ "buffer": 0, "byteOffset": start, "byteLength": self.bytes.len() - start }));
    }

    fn track<T: Copy, const N: usize>(
        &mut self,
        node: usize,
        path: &str,
        track: &Track<T>,
        array: impl Fn(T) -> [f32; N],
    ) {
        let mut times = track.times.clone();
        let mut values: Vec<[f32; N]> = track.values.iter().map(|v| array(*v)).collect();
        let cubic = track.interpolation == Interpolation::Cubic;
        if !std::mem::replace(&mut self.is_long_enough, true) {
            // Hold the last key until the end.
            times.push(self.duration);
            match values[..] {
                [.., value, _] if cubic => {
                    *values.last_mut().unwrap() = [0.0; N];
                    values.extend([[0.0; N], value, [0.0; N]]);
                }
                [.., value] => values.push(value),
                [] => {}
            }
        }
        // Two keys at the same time are a sudden change here, but glTF wants every
        // key to be later than the one before, if only by the smallest step.
        for i in 1..times.len() {
            times[i] = times[i].max(f32::from_bits(times[i - 1].to_bits() + 1));
        }
        self.numbers(times.iter().copied());
        self.numbers(values.iter().flatten().copied());
        let (view, accessor) = (self.views.len() - 2, self.accessors.len());
        // Players need the range of the times.
        self.accessors.push(json!({ "bufferView": view, "componentType": 5126, "count": times.len(),
            "type": "SCALAR", "min": [times[0]], "max": [times[times.len() - 1]] }));
        self.accessors.push(json!({ "bufferView": view + 1, "componentType": 5126, "count": values.len(),
            "type": if N == 4 { "VEC4" } else { "VEC3" } }));
        let interpolation = match track.interpolation {
            Interpolation::Step => "STEP",
            Interpolation::Linear => "LINEAR",
            Interpolation::Cubic => "CUBICSPLINE",
        };
        self.channels
            .push(json!({ "sampler": self.samplers.len(), "target": { "node": node, "path": path } }));
        self.samplers
            .push(json!({ "input": accessor, "output": accessor + 1, "interpolation": interpolation }));
    }
}
