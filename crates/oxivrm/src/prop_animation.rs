//! Plays the animations stored in the files of props and rooms.

use std::collections::BTreeMap;

use glam::{Quat, Vec3};

use crate::{
    Error, Gltf, Nodes, Repeat,
    animation::{Interpolation, Key, Track, track, use_keys},
    gltf::AnimationSampler,
    node::normalized,
};

impl Key for f32 {
    fn mix(self, other: Self, t: f32) -> Self {
        self + (other - self) * t
    }
    fn sum(p: [(Self, f32); 4]) -> Self {
        p.iter().map(|(value, part)| value * part).sum()
    }
}

/// What a channel moves, with the value that the file starts from.
#[derive(Debug, Clone)]
enum Moves {
    Translation(Track<Vec3>, Vec3),
    Rotation(Track<Quat>, Quat),
    Scale(Track<Vec3>, Vec3),
    /// One track for each morph target.
    Morphs(Vec<Track<f32>>, Vec<f32>),
}

/// An animation in the file of a prop, such as an opening door or a turning fan.
///
/// Each plays on its own. If two that play move the same node, the later one in
/// [`crate::Prop::animations`] wins. [`crate::Prop::animate`] moves them all.
#[derive(Debug, Clone)]
pub struct PropAnimation {
    /// The animation's name in the file.
    pub name: Option<String>,
    /// Length in seconds.
    pub duration: f32,
    channels: Vec<(usize, Moves)>,
    /// Nodes that it moves and everything below them, parents first.
    touched: Vec<usize>,
    time: f32,
    speed: f32,
    repeat: Repeat,
    playing: bool,
    /// The nodes do not show `time` yet.
    changed: bool,
}

impl PropAnimation {
    /// Plays from the current time on. A `speed` of 1 is normal, and a negative one
    /// plays backward.
    ///
    /// - [`Repeat::Loop`] starts over at the end.
    /// - [`Repeat::Hold`] stops at the end. A door that opened this way closes when
    ///   you play it again at a speed of -1, also from halfway.
    /// - [`Repeat::Once`] goes back to how the file starts, all at once.
    pub fn play(&mut self, speed: f32, repeat: Repeat) {
        self.speed = if speed.is_finite() { speed } else { 0.0 };
        self.repeat = repeat;
        self.playing = true;
        self.changed = true;
        if repeat == Repeat::Once && self.is_over() {
            self.time = self.start();
        }
    }

    /// Stops where it is.
    pub fn stop(&mut self) {
        self.playing = false;
    }

    /// Jumps to a time in seconds, whether it plays or not. The next
    /// [`crate::Prop::animate`] shows it.
    pub fn seek(&mut self, time: f32) {
        self.time = if time.is_finite() { time.clamp(0.0, self.duration) } else { 0.0 };
        self.changed = true;
    }

    /// The current time in seconds.
    pub fn time(&self) -> f32 {
        self.time
    }

    /// Whether it plays. It turns false at the end, unless the animation loops.
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    fn start(&self) -> f32 {
        if self.speed < 0.0 { self.duration } else { 0.0 }
    }

    fn is_over(&self) -> bool {
        if self.speed < 0.0 { self.time <= 0.0 } else { self.time >= self.duration }
    }

    /// Moves on, and returns whether there is something new to show.
    fn advance(&mut self, dt: f32) -> bool {
        if self.playing {
            let before = self.time;
            self.time += dt * self.speed;
            if self.repeat == Repeat::Loop {
                self.time = if self.duration > 0.0 { self.time.rem_euclid(self.duration) } else { 0.0 };
            } else {
                self.time = self.time.clamp(0.0, self.duration);
                self.playing = !self.is_over();
            }
            self.changed |= self.time != before;
        }
        std::mem::take(&mut self.changed)
    }

    fn apply(&self, nodes: &mut Nodes, morphs: &mut BTreeMap<usize, Vec<f32>>) {
        let finished = self.repeat == Repeat::Once && !self.playing && self.is_over();
        let time = (!finished).then_some(self.time);
        for (node, moves) in &self.channels {
            match moves {
                Moves::Translation(track, rest) => {
                    nodes[*node].translation = time.map_or(*rest, |t| track.sample(t));
                }
                Moves::Rotation(track, rest) => {
                    nodes[*node].rotation = time.map_or(*rest, |t| normalized(track.sample(t)));
                }
                Moves::Scale(track, rest) => {
                    nodes[*node].scale = time.map_or(*rest, |t| track.sample(t));
                }
                Moves::Morphs(tracks, rest) => {
                    let Some(weights) = morphs.get_mut(node) else { continue };
                    for ((weight, track), rest) in weights.iter_mut().zip(tracks).zip(rest) {
                        *weight = time.map_or(*rest, |t| track.sample(t));
                    }
                }
            }
        }
    }
}

/// Moves all animations on. Returns whether a node or a morph target moved.
pub(crate) fn animate(
    animations: &mut [PropAnimation],
    nodes: &mut Nodes,
    morphs: &mut BTreeMap<usize, Vec<f32>>,
    dt: f32,
) -> bool {
    let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
    let mut moved = false;
    for animation in animations {
        if animation.advance(dt) {
            animation.apply(nodes, morphs);
            animation.touched.iter().for_each(|node| nodes.update_one(*node));
            moved = true;
        }
    }
    moved
}

/// The morph weights that a node starts with.
fn rest_weights(gltf: &Gltf, node: usize) -> Vec<f32> {
    let node = &gltf.json.nodes[node];
    let Some(mesh) = node.mesh.and_then(|m| gltf.json.meshes.get(m)) else { return Vec::new() };
    let count = mesh.primitives.iter().map(|p| p.targets.len()).max().unwrap_or(0);
    let mut weights = node.weights.as_ref().or(mesh.weights.as_ref()).cloned().unwrap_or_default();
    weights.resize(count, 0.0);
    weights
}

/// The time of the last key.
fn end<T>(track: &Track<T>) -> f32 {
    track.times.last().copied().unwrap_or(0.0)
}

/// Splits a track that holds the weights of all morph targets at once.
fn morph_tracks(
    gltf: &Gltf,
    sampler: &AnimationSampler,
    left: &mut usize,
    count: usize,
) -> Result<Vec<Track<f32>>, Error> {
    // Reading the times as if they were values checks them.
    let of_times = AnimationSampler { output: sampler.input, interpolation: None, input: sampler.input };
    let times = track(gltf, &of_times, left, |[time]: [f32; 1]| time)?.times;
    let interpolation = match sampler.interpolation.as_deref() {
        Some("STEP") => Interpolation::Step,
        Some("CUBICSPLINE") => Interpolation::Cubic,
        _ => Interpolation::Linear,
    };
    let parts = if interpolation == Interpolation::Cubic { 3 } else { 1 };
    let all = gltf.read_f32(sampler.output)?;
    if all.len() != times.len() * parts * count || all.iter().any(|v| !v.is_finite()) {
        return Err(Error::Malformed("the weights of an animation are incomplete".into()));
    }
    use_keys(left, times.len() * (count - 1))?;
    let one = |target: usize| Track {
        times: times.clone(),
        values: all.iter().skip(target).step_by(count).copied().collect(),
        interpolation,
    };
    Ok((0..count).map(one).collect())
}

/// Reads the animations of a file, and the weights of all morph targets that they move.
pub(crate) fn load(
    gltf: &Gltf,
    nodes: &Nodes,
    warnings: &mut Vec<String>,
) -> (Vec<PropAnimation>, BTreeMap<usize, Vec<f32>>) {
    let mut morphs = BTreeMap::new();
    let mut left = gltf.most_keys();
    let mut animations = Vec::with_capacity(gltf.json.animations.len());
    for (index, source) in gltf.json.animations.iter().enumerate() {
        let mut channels = Vec::with_capacity(source.channels.len());
        let mut duration = 0.0_f32;
        let mut problem = None;
        for channel in &source.channels {
            let node = channel.target.node.filter(|n| *n < nodes.len());
            let (Some(node), Some(sampler)) = (node, source.samplers.get(channel.sampler)) else {
                problem = Some("a channel moves nothing that this library knows".to_owned());
                continue;
            };
            let rest = &nodes[node];
            let mut vectors = || track(gltf, sampler, &mut left, |v: [f32; 3]| Vec3::from(v));
            let moves = match channel.target.path.as_str() {
                "translation" => vectors().map(|t| Moves::Translation(t, rest.translation)),
                "rotation" => track(gltf, sampler, &mut left, Quat::from_array)
                    .map(|t| Moves::Rotation(t, rest.rotation)),
                "scale" => vectors().map(|t| Moves::Scale(t, rest.scale)),
                "weights" => {
                    let rest = rest_weights(gltf, node);
                    if rest.is_empty() {
                        continue;
                    }
                    morph_tracks(gltf, sampler, &mut left, rest.len()).map(|t| Moves::Morphs(t, rest))
                }
                other => Err(Error::Malformed(format!("{other:?} cannot be animated"))),
            };
            match moves {
                Ok(moves) => {
                    let end = match &moves {
                        Moves::Translation(t, _) | Moves::Scale(t, _) => end(t),
                        Moves::Rotation(t, _) => end(t),
                        Moves::Morphs(t, rest) => {
                            morphs.insert(node, rest.clone());
                            t.first().map_or(0.0, end)
                        }
                    };
                    duration = duration.max(end);
                    channels.push((node, moves));
                }
                Err(error) => problem = Some(error.to_string()),
            }
        }
        if let Some(problem) = problem {
            let name = source.name.as_deref().unwrap_or("unnamed");
            warnings.push(format!("a part of animation {index} ({name}) is left out: {problem}"));
        }
        let moved = channels.iter().filter(|(_, m)| !matches!(m, Moves::Morphs(..))).map(|(node, _)| *node);
        animations.push(PropAnimation {
            name: source.name.clone(),
            duration,
            touched: nodes.below(moved),
            channels,
            time: 0.0,
            speed: 1.0,
            repeat: Repeat::Loop,
            playing: false,
            changed: false,
        });
    }
    (animations, morphs)
}

impl PropAnimation {
    /// Whether it moves this node or one above it.
    pub(crate) fn moves(&self, node: usize) -> bool {
        self.touched.contains(&node)
    }
}
