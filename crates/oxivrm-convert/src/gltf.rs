//! glTF animations of any skeleton.

use std::rc::Rc;

use oxivrm::{
    Gltf,
    glam::{Mat4, Quat, Vec3, Vec4},
};

use crate::{
    Error,
    scene::{Clip, Local, Node, Scene, rate},
};

struct Track {
    times: Vec<f64>,
    /// With cubic interpolation, three per key.
    values: Vec<Vec4>,
    step: bool,
    cubic: bool,
    turns: bool,
}

impl Track {
    fn sample(&self, time: f64) -> Vec4 {
        let value = |i: usize| self.values[if self.cubic { i * 3 + 1 } else { i }];
        let next = self.times.partition_point(|t| *t <= time);
        if next == 0 {
            return value(0);
        }
        let last = next - 1;
        if next == self.times.len() || self.step {
            return value(last);
        }
        let span = self.times[next] - self.times[last];
        let t = ((time - self.times[last]) / span) as f32;
        let (a, b) = (value(last), value(next));
        if self.cubic {
            let (span, t2, t3) = (span as f32, t * t, t * t * t);
            let (leave, arrive) = (self.values[last * 3 + 2], self.values[next * 3]);
            a * (2.0 * t3 - 3.0 * t2 + 1.0)
                + leave * ((t3 - 2.0 * t2 + t) * span)
                + b * (3.0 * t2 - 2.0 * t3)
                + arrive * ((t3 - t2) * span)
        } else if self.turns {
            turn(a).slerp(turn(b), t).into()
        } else {
            a.lerp(b, t)
        }
    }
}

fn turn(v: Vec4) -> Quat {
    v.try_normalize().map_or(Quat::IDENTITY, Quat::from_vec4)
}

pub fn read(bytes: &[u8]) -> Result<Scene, Error> {
    let gltf = Gltf::from_slice(bytes)?;
    let mut nodes: Vec<Node> = gltf.json.nodes.iter().map(node).collect();
    for (i, node) in gltf.json.nodes.iter().enumerate() {
        for &child in &node.children {
            if child < nodes.len() {
                nodes[child].parent = Some(i);
            }
        }
    }
    // Skins may be in spaces of their own, so take the one that says most.
    if let Some(skin) = gltf.json.skins.iter().max_by_key(|s| s.joints.len()) {
        let matrices = skin.inverse_bind_matrices.and_then(|m| gltf.read_f32(m).ok()).unwrap_or_default();
        for (joint, matrix) in skin.joints.iter().zip(matrices.chunks_exact(16)) {
            let matrix = Mat4::from_cols_slice(matrix);
            if let Some(node) = nodes.get_mut(*joint).filter(|_| matrix.determinant().abs() > 1e-20) {
                node.bind = Some(matrix.inverse());
            }
        }
    }
    let mut clips = Vec::new();
    // A small file must not fill all memory by using the same keys again and again.
    let mut left = bytes.len().max(1 << 22);
    for source in &gltf.json.animations {
        let mut tracks: Vec<[Option<Track>; 3]> = nodes.iter().map(|_| [const { None }; 3]).collect();
        let mut warnings = Vec::new();
        for channel in &source.channels {
            let Some(node) = channel.target.node.filter(|n| *n < nodes.len()) else { continue };
            let kind = match channel.target.path.as_str() {
                "translation" => 0,
                "rotation" => 1,
                "scale" => 2,
                _ => continue,
            };
            let track =
                source.samplers.get(channel.sampler).and_then(|s| track(&gltf, s, kind == 1, &mut left));
            if track.is_none() {
                warnings.push(format!("a track of {} is broken and was left out", nodes[node].name));
            }
            tracks[node][kind] = track;
        }
        let all = || tracks.iter().flatten().flatten();
        let start = all().map(|t| t.times[0]).fold(f64::INFINITY, f64::min);
        let end = all().map(|t| t.times[t.times.len() - 1]).fold(f64::NEG_INFINITY, f64::max);
        if end < start {
            continue;
        }
        let rests: Vec<Local> = nodes.iter().map(|n| n.rest).collect();
        let rate = rate(all().map(|t| &t.times[..]));
        let keyed = tracks.iter().map(|t| t.iter().any(Option::is_some)).collect();
        let tracks = Rc::new(tracks);
        clips.push(Clip {
            name: source.name.clone().unwrap_or_default(),
            duration: end - start,
            rate,
            keyed,
            faces: Vec::new(),
            warnings,
            sample: Box::new(move |node, time| {
                let [t, r, s] = &tracks[node];
                let (rest, time) = (rests[node], start + time);
                Local {
                    translation: t.as_ref().map_or(rest.translation, |t| t.sample(time).truncate()),
                    rotation: r.as_ref().map_or(rest.rotation, |r| turn(r.sample(time))),
                    scale: s.as_ref().map_or(rest.scale, |s| s.sample(time).truncate()),
                }
            }),
        });
    }
    Ok(Scene { nodes, bones: None, up: Some(Vec3::Y), clips })
}

fn node(node: &oxivrm::gltf::Node) -> Node {
    let (scale, rotation, translation) = node
        .matrix
        .map(|m| Mat4::from_cols_array(&m).to_scale_rotation_translation())
        .filter(|(s, r, t)| s.is_finite() && r.is_finite() && t.is_finite())
        .unwrap_or((Vec3::ONE, Quat::IDENTITY, Vec3::ZERO));
    let rest = Local {
        translation: node.translation.map_or(translation, Vec3::from),
        rotation: node.rotation.map_or(rotation, |r| turn(r.into())),
        scale: node.scale.map_or(scale, Vec3::from),
    };
    Node { name: node.name.clone().unwrap_or_default(), parent: None, rest, bind: None }
}

fn track(
    gltf: &Gltf,
    sampler: &oxivrm::gltf::AnimationSampler,
    turns: bool,
    left: &mut usize,
) -> Option<Track> {
    let times: Vec<f64> = gltf.read_f32(sampler.input).ok()?.into_iter().map(f64::from).collect();
    *left = left.checked_sub(times.len())?;
    let values = gltf.read_f32(sampler.output).ok()?;
    let mode = sampler.interpolation.as_deref();
    let (cubic, width) = (mode == Some("CUBICSPLINE"), if turns { 4 } else { 3 });
    let sorted = times.windows(2).all(|t| t[0] <= t[1]) && times.iter().all(|t| t.is_finite());
    let complete = values.len() == times.len() * width * if cubic { 3 } else { 1 };
    if times.is_empty() || !sorted || !complete || !values.iter().all(|v| v.is_finite()) {
        return None;
    }
    let values = values.chunks_exact(width).map(|v| Vec4::new(v[0], v[1], v[2], *v.get(3).unwrap_or(&0.0)));
    Some(Track { times, values: values.collect(), step: mode == Some("STEP"), cubic, turns })
}
