//! Animations that play on any avatar, loaded from `.vrma` files or built from keys.

use glam::{EulerRot, Quat, Vec3, Vec4};
use serde_json::Value;

use crate::{
    Error,
    expression::Preset,
    gltf::Gltf,
    humanoid::Bone,
    json::{entries, index},
    node::Nodes,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Interpolation {
    Step,
    Linear,
    /// Each key holds an incoming tangent, a value and an outgoing tangent.
    Cubic,
}

pub(crate) trait Key: Copy {
    fn mix(self, other: Self, t: f32) -> Self;
    fn sum(parts: [(Self, f32); 4]) -> Self;
}

impl Key for Quat {
    fn mix(self, other: Self, t: f32) -> Self {
        self.slerp(other, t)
    }
    fn sum(p: [(Self, f32); 4]) -> Self {
        crate::node::normalized(p[0].0 * p[0].1 + p[1].0 * p[1].1 + p[2].0 * p[2].1 + p[3].0 * p[3].1)
    }
}

impl Key for Vec3 {
    fn mix(self, other: Self, t: f32) -> Self {
        self.lerp(other, t)
    }
    fn sum(p: [(Self, f32); 4]) -> Self {
        p[0].0 * p[0].1 + p[1].0 * p[1].1 + p[2].0 * p[2].1 + p[3].0 * p[3].1
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Track<T> {
    pub(crate) times: Vec<f32>,
    pub(crate) values: Vec<T>,
    pub(crate) interpolation: Interpolation,
}

impl<T: Key> Track<T> {
    pub(crate) fn sample(&self, time: f32) -> T {
        let cubic = self.interpolation == Interpolation::Cubic;
        let value = |i: usize| self.values[if cubic { i * 3 + 1 } else { i }];
        let next = self.times.partition_point(|t| *t <= time);
        if next == 0 {
            return value(0);
        }
        let last = next - 1;
        if next == self.times.len() || self.interpolation == Interpolation::Step {
            return value(last);
        }
        let span = self.times[next] - self.times[last];
        let t = (time - self.times[last]) / span;
        if !cubic {
            return value(last).mix(value(next), t);
        }
        let (t2, t3) = (t * t, t * t * t);
        T::sum([
            (value(last), 2.0 * t3 - 3.0 * t2 + 1.0),
            (self.values[last * 3 + 2], (t3 - 2.0 * t2 + t) * span),
            (value(next), 3.0 * t2 - 2.0 * t3),
            (self.values[next * 3], (t3 - t2) * span),
        ])
    }
}

/// How a value gets from one key to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Curve {
    /// In a straight line, at an even speed. Best for many keys, such as recordings.
    #[default]
    Linear,
    /// Speeds up and slows down softly, and never goes beyond a key. Best for a few
    /// keys that are set by hand. If the last key equals the first, a loop
    /// passes through it without stopping.
    Smooth,
    /// Not at all: it holds each key until the next one.
    Step,
}

/// A value that [`Curve::Smooth`] and [`Animation::thin`] can work with.
pub(crate) trait Numbers: Key {
    fn split(self) -> Vec4;
    fn join(numbers: Vec4) -> Self;
    fn distance(self, other: Self) -> f32 {
        (self.split() - other.split()).length()
    }
}

impl Numbers for Quat {
    fn split(self) -> Vec4 {
        self.into()
    }
    fn join(numbers: Vec4) -> Self {
        Quat::from_vec4(numbers)
    }
}

impl Numbers for Vec3 {
    fn split(self) -> Vec4 {
        self.extend(0.0)
    }
    fn join(numbers: Vec4) -> Self {
        numbers.truncate()
    }
}

impl<T: Numbers> Track<T> {
    /// Returns `None` if no key is usable.
    fn new(curve: Curve, keys: impl IntoIterator<Item = (f32, T)>) -> Option<Self> {
        let usable = |(time, value): &(f32, T)| *time >= 0.0 && time.is_finite() && value.split().is_finite();
        let mut keys: Vec<(f32, T)> = keys.into_iter().filter(usable).collect();
        keys.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (times, values): (Vec<f32>, Vec<T>) = keys.into_iter().unzip();
        if times.is_empty() {
            return None;
        }
        Some(match curve {
            Curve::Linear => Self { times, values, interpolation: Interpolation::Linear },
            Curve::Step => Self { times, values, interpolation: Interpolation::Step },
            Curve::Smooth => {
                let values = with_tangents(&times, &values);
                Self { times, values, interpolation: Interpolation::Cubic }
            }
        })
    }

    fn end(&self) -> f32 {
        self.times.last().copied().unwrap_or(0.0)
    }

    /// Changes every key. `turn` gets a tangent instead of a value if the flag is set.
    fn map(mut self, turn: impl Fn(T, bool) -> T) -> Self {
        let cubic = self.interpolation == Interpolation::Cubic;
        for (i, value) in self.values.iter_mut().enumerate() {
            *value = turn(*value, cubic && i % 3 != 1);
        }
        self
    }

    /// Leaves out keys that are within `most` of the line between those around them.
    fn thin(&mut self, most: f32) {
        /// Keeps long recordings fast to go through.
        const LONGEST: usize = 60;
        if self.interpolation != Interpolation::Linear || self.times.len() < 2 {
            return;
        }
        let (times, values) = (&self.times, &self.values);
        let mut keep = vec![0];
        if values.iter().any(|v| v.distance(values[0]) > most) {
            let fits = |from: usize, to: usize| {
                let span = times[to] - times[from];
                (from + 1..to).all(|i| {
                    let t = if span > 0.0 { (times[i] - times[from]) / span } else { 0.0 };
                    values[from].mix(values[to], t).distance(values[i]) <= most
                })
            };
            let mut from = 0;
            while from + 1 < times.len() {
                let mut to = from + 1;
                while to + 1 < times.len() && to - from < LONGEST && fits(from, to + 1) {
                    to += 1;
                }
                keep.push(to);
                from = to;
            }
        }
        self.values = keep.iter().map(|i| self.values[*i]).collect();
        self.times = keep.iter().map(|i| self.times[*i]).collect();
    }
}

impl<T: Numbers> Track<T> {
    /// Keeps what is between two times, and begins at 0.
    fn cut(&mut self, start: f32, end: f32) {
        let cubic = self.interpolation == Interpolation::Cubic;
        let last = self.times.len() - 1;
        // A tangent is a speed here, so a cut piece of a cubic curve is a cubic curve again. The numbers
        // of a rotation are only normalized after that, so its curve stays exactly the same.
        let key = |time: f32| -> Vec<T> {
            if !cubic {
                return vec![self.sample(time)];
            }
            let next = self.times.partition_point(|t| *t <= time);
            if next == 0 || next > last {
                let i = if next == 0 { 0 } else { last };
                let still = T::join(Vec4::ZERO);
                return vec![still, self.values[i * 3 + 1], still];
            }
            let (from, to) = (self.times[next - 1], self.times[next]);
            let (span, t) = (to - from, (time - from) / (to - from));
            let [a, out, into, b] =
                [next * 3 - 2, next * 3 - 1, next * 3, next * 3 + 1].map(|i| self.values[i].split());
            let (t2, t3) = (t * t, t * t * t);
            let value = a * (2.0 * t3 - 3.0 * t2 + 1.0)
                + out * ((t3 - 2.0 * t2 + t) * span)
                + b * (3.0 * t2 - 2.0 * t3)
                + into * ((t3 - t2) * span);
            let speed = (b - a) * (6.0 * (t - t2) / span)
                + out * (3.0 * t2 - 4.0 * t + 1.0)
                + into * (3.0 * t2 - 2.0 * t);
            vec![T::join(speed), T::join(value), T::join(speed)]
        };
        let (mut times, mut values) = (Vec::new(), Vec::new());
        // Before the first key and after the last one, nothing moves and no key is needed.
        if start >= self.times[0] || end <= self.times[0] {
            times.push(0.0);
            values.extend(key(start));
        }
        let size = if cubic { 3 } else { 1 };
        // Of a sudden change right at the end, only what is before it belongs to this piece.
        let first_at_end = self.times.iter().position(|time| *time == end);
        let is_inside = |i: usize, time: f32| {
            time > start
                && (time < end || time == end && (first_at_end == Some(i) || end == self.times[last]))
        };
        for (i, time) in self.times.iter().enumerate().filter(|(i, time)| is_inside(*i, **time)) {
            times.push(time - start);
            values.extend_from_slice(&self.values[i * size..(i + 1) * size]);
        }
        if end > self.times[0] && end < self.times[last] && first_at_end.is_none() && end > start {
            times.push(end - start);
            values.extend(key(end));
        }
        (self.times, self.values) = (times, values);
    }
}

/// Puts tangents around each value, as [`Interpolation::Cubic`] wants them. Each is
/// a mean of the speeds before and after the key that never swings past a key.
fn with_tangents<T: Numbers>(times: &[f32], values: &[T]) -> Vec<T> {
    let last = times.len() - 1;
    // The time and the speed from one key to the next.
    let step = |i: usize| {
        let span = times[i + 1] - times[i];
        let way = values[i + 1].split() - values[i].split();
        (span, if span > 0.0 { way / span } else { Vec4::ZERO })
    };
    let loops = values[last].distance(values[0]) < 1e-4;
    let mut out = Vec::with_capacity(values.len() * 3);
    for (i, value) in values.iter().enumerate() {
        let around = match i {
            _ if last == 0 => None,
            0 => loops.then(|| (step(last - 1), step(0))),
            i if i == last => loops.then(|| (step(last - 1), step(0))),
            i => Some((step(i - 1), step(i))),
        };
        let tangent = around.map_or(Vec4::ZERO, |((before, a), (after, b))| {
            let (x, y) = (2.0 * after + before, 2.0 * before + after);
            let mean = |a: f32, b: f32| if a * b > 0.0 { (x + y) / (x / a + y / b) } else { 0.0 };
            Vec4::from_array(std::array::from_fn(|k| mean(a[k], b[k])))
        });
        out.extend([T::join(tangent), *value, T::join(tangent)]);
    }
    out
}

/// A humanoid animation, independent of any avatar.
///
/// Load one from a `.vrma` file, record one with a [`crate::Recorder`], or build one
/// from keys. Play it with an [`crate::Animator`].
///
/// ```
/// use oxivrm::{Animation, Bone, Curve, Preset, glam::Quat};
///
/// let mut nod = Animation::default();
/// let down = Quat::from_rotation_x(0.3);
/// nod.set_bone(Bone::Head, Curve::Smooth, [(0.0, Quat::IDENTITY), (0.3, down), (0.8, Quat::IDENTITY)]);
/// nod.set_expression(Preset::Happy, Curve::Smooth, [(0.0, 0.0), (0.4, 1.0), (0.8, 0.0)]);
/// let file = nod.to_vrma(); // for later, or for other programs
/// # assert_eq!(Animation::from_slice(&file)?.duration, 0.8);
/// # Ok::<(), oxivrm::Error>(())
/// ```
///
/// Each key is a time in seconds and a value. The keys may come in any order. Those
/// with a negative time or with values that are not finite are left out. Setting
/// something again replaces its keys, and no keys at all leave it out of the
/// animation.
#[derive(Debug, Clone, Default)]
pub struct Animation {
    /// The animation's name in the file.
    pub name: Option<String>,
    /// Length in seconds. Later keys raise it. Raise it yourself to hold the last
    /// pose for longer.
    pub duration: f32,
    /// Data that an app stored in the file as glTF `extras`, such as the times of
    /// events. It is the data of this animation, or else that of the file. `Null`
    /// if there is none.
    pub extras: Value,
    /// Normalized rotations.
    pub(crate) bones: Vec<(Bone, Track<Quat>)>,
    /// As a multiple of the hips' height, so that tall and small avatars take steps
    /// that fit them.
    pub(crate) hips: Option<Track<Vec3>>,
    /// The X of each value is the weight.
    pub(crate) faces: Vec<(String, Track<Vec3>)>,
    pub(crate) gaze: Option<Track<Quat>>,
    /// Where bones are in the T-pose. Only for saving.
    pub(crate) skeleton: Vec<(Bone, Vec3)>,
}

/// Puts a track in place of the one with the same key.
fn put<K: PartialEq, T>(list: &mut Vec<(K, T)>, key: K, track: Option<T>) {
    let at = list.iter().position(|(k, _)| *k == key);
    match (at, track) {
        (Some(at), Some(track)) => list[at].1 = track,
        (Some(at), None) => drop(list.remove(at)),
        (None, Some(track)) => list.push((key, track)),
        (None, None) => {}
    }
}

/// Eyes move with the gaze, so the format does not allow tracks for these.
fn is_eye(bone: Bone) -> bool {
    matches!(bone, Bone::LeftEye | Bone::RightEye)
}

fn is_look(name: &str) -> bool {
    use Preset::*;
    matches!(Preset::from_name(name), Some(LookUp | LookDown | LookLeft | LookRight))
}

impl Animation {
    /// Sets the normalized rotations of a bone, as in
    /// [`crate::Humanoid::set_rotation`]. Between two keys it turns the short way.
    /// Returns `false` for the eyes, which move with [`Animation::set_gaze`].
    pub fn set_bone(
        &mut self,
        bone: Bone,
        curve: Curve,
        keys: impl IntoIterator<Item = (f32, Quat)>,
    ) -> bool {
        if is_eye(bone) {
            return false;
        }
        let mut last = Quat::IDENTITY;
        // In order first, because each key depends on the one before.
        let sorted = Track::new(Curve::Linear, keys);
        let track = sorted.and_then(|track| {
            let same_way = track.values.into_iter().map(|q| {
                let q = crate::node::normalized(q);
                // The same rotation has two signs, and only one of them is near.
                last = if q.dot(last) < 0.0 { -q } else { q };
                last
            });
            Track::new(curve, track.times.into_iter().zip(same_way))
        });
        self.lengthen(track.as_ref().map(Track::end));
        put(&mut self.bones, bone, track);
        true
    }

    /// Sets where the hips are, as a multiple of their height in the T-pose:
    /// `(0, 1, 0)` is standing, `(0, 0.5, 0)` is halfway to the floor, and Z leads
    /// forward. This way it fits avatars of every size.
    pub fn set_hips(&mut self, curve: Curve, keys: impl IntoIterator<Item = (f32, Vec3)>) {
        self.hips = Track::new(curve, keys);
        self.lengthen(self.hips.as_ref().map(Track::end));
    }

    /// Sets the weights of an expression, from 0 to 1. Takes a [`Preset`] or the
    /// name of an artist's own expression. Returns `false` for the expressions that
    /// look somewhere, which move with [`Animation::set_gaze`].
    pub fn set_expression(
        &mut self,
        name: impl AsRef<str>,
        curve: Curve,
        keys: impl IntoIterator<Item = (f32, f32)>,
    ) -> bool {
        let name = name.as_ref();
        if is_look(name) {
            return false;
        }
        let keys = keys.into_iter().map(|(time, weight)| (time, Vec3::X * weight.clamp(0.0, 1.0)));
        let track = Track::new(curve, keys);
        self.lengthen(track.as_ref().map(Track::end));
        put(&mut self.faces, name.to_owned(), track);
        true
    }

    /// Sets where the eyes look, as yaw and pitch in degrees, relative to the head.
    /// Positive yaw looks to the avatar's left, and positive pitch looks down.
    pub fn set_gaze(&mut self, curve: Curve, keys: impl IntoIterator<Item = (f32, (f32, f32))>) {
        let turn =
            |yaw: f32, pitch: f32| Quat::from_euler(EulerRot::YXZ, yaw.to_radians(), pitch.to_radians(), 0.0);
        self.gaze = Track::new(curve, keys.into_iter().map(|(time, (yaw, pitch))| (time, turn(yaw, pitch))));
        self.lengthen(self.gaze.as_ref().map(Track::end));
    }

    /// Sets where bones are in the T-pose, in meters from the floor between the
    /// feet. It changes nothing about playing. [`Animation::to_vrma`] saves it for
    /// programs that show a skeleton, and otherwise uses ordinary proportions.
    pub fn set_skeleton(&mut self, positions: impl IntoIterator<Item = (Bone, Vec3)>) {
        self.skeleton = positions.into_iter().filter(|(b, p)| !is_eye(*b) && p.is_finite()).collect();
    }

    /// Leaves out keys that make no visible difference, for less memory and smaller
    /// files. It only looks at keys with [`Curve::Linear`].
    pub fn thin(&mut self) {
        // The numbers of a rotation change by half its angle, so this is 0.06 degrees.
        self.bones.iter_mut().for_each(|(_, track)| track.thin(0.0005));
        self.gaze.iter_mut().for_each(|track| track.thin(0.001));
        self.hips.iter_mut().for_each(|track| track.thin(0.0005));
        self.faces.iter_mut().for_each(|(_, track)| track.thin(0.002));
    }

    /// The bones that it moves, or holds in a pose. Those that it leaves alone go on with
    /// what plays on a lower layer.
    pub fn bones(&self) -> impl Iterator<Item = Bone> {
        let turns = |bone: Bone| self.bones.iter().any(|(moved, _)| *moved == bone);
        let moves = move |bone: &Bone| turns(*bone) || *bone == Bone::Hips && self.hips.is_some();
        Bone::ALL.into_iter().filter(moves)
    }

    /// The names of the expressions that it moves.
    pub fn expressions(&self) -> impl Iterator<Item = &str> {
        self.faces.iter().map(|(name, _)| name.as_str())
    }

    /// Keeps only what is between two times in seconds, which then begins at 0. Times in
    /// [`Animation::extras`] stay as they are, because only the app knows them.
    pub fn cut(&mut self, start: f32, end: f32) {
        let within = |time: f32| if time.is_nan() { 0.0 } else { time.clamp(0.0, self.duration) };
        let start = within(start);
        let end = within(end).max(start);
        self.bones.iter_mut().for_each(|(_, track)| track.cut(start, end));
        self.gaze.iter_mut().for_each(|track| track.cut(start, end));
        self.hips.iter_mut().for_each(|track| track.cut(start, end));
        self.faces.iter_mut().for_each(|(_, track)| track.cut(start, end));
        self.duration = end - start;
    }

    /// Keeps the hips above one place on the floor, for walks and dances that would leave
    /// it. They still go up and down, and turn.
    ///
    /// With `sway`, only the straight way from the first to the last key is taken out. That
    /// keeps the weight going from foot to foot, and suits walks that go straight at an
    /// even speed. What wanders around still does.
    pub fn stay_in_place(&mut self, sway: bool) {
        let Some(track) = &mut self.hips else { return };
        let cubic = track.interpolation == Interpolation::Cubic;
        let size = if cubic { 3 } else { 1 };
        let value = |i: usize| track.values[if cubic { i * 3 + 1 } else { i }];
        let last = track.times.len() - 1;
        let (first, begin) = (value(0), track.times[0]);
        let span = track.times[last] - begin;
        let speed = if span > 0.0 { (value(last) - first) / span } else { Vec3::ZERO };
        for (i, value) in track.values.iter_mut().enumerate() {
            let is_tangent = cubic && i % 3 != 1;
            let line = match is_tangent {
                true => speed,
                false => first + speed * (track.times[i / size] - begin),
            };
            let kept = if sway { *value - line } else { Vec3::ZERO };
            *value = Vec3::new(kept.x, value.y, kept.z);
        }
    }

    fn lengthen(&mut self, end: Option<f32>) {
        self.duration = self.duration.max(end.unwrap_or(0.0));
    }

    /// Loads the first animation of a `.vrma` file.
    pub fn from_slice(bytes: &[u8]) -> Result<Self, Error> {
        Self::load_all(&Gltf::from_slice(bytes)?)?.into_iter().next().ok_or(Error::NotVrmAnimation)
    }

    /// Loads every animation of a parsed `.vrma` file.
    pub fn load_all(gltf: &Gltf) -> Result<Vec<Self>, Error> {
        let root = gltf.json.extensions.get("VRMC_vrm_animation").ok_or(Error::NotVrmAnimation)?;
        let nodes = Nodes::new(gltf, false);
        let mut targets = vec![Target::None; nodes.len()];
        let node = |value: &Value| index(&value["node"], nodes.len());
        for (name, bone) in entries(&root["humanoid"]["humanBones"]) {
            let named = Bone::from_name(name).filter(|b| !is_eye(*b));
            if let (Some(bone), Some(node)) = (named, node(bone)) {
                targets[node] = Target::Bone(bone);
            }
        }
        for group in ["preset", "custom"] {
            for (name, expression) in entries(&root["expressions"][group]) {
                if let Some(node) = node(expression).filter(|_| !is_look(name)) {
                    targets[node] = Target::Expression(name);
                }
            }
        }
        if let Some(node) = node(&root["lookAt"]) {
            targets[node] = Target::Gaze;
        }
        let mut left = gltf.most_keys();
        gltf.json.animations.iter().map(|a| Self::load(gltf, a, &nodes, &targets, &mut left)).collect()
    }

    fn load(
        gltf: &Gltf,
        source: &crate::gltf::Animation,
        nodes: &Nodes,
        targets: &[Target],
        left: &mut usize,
    ) -> Result<Self, Error> {
        let mut animation = Self {
            name: source.name.clone(),
            duration: 0.0,
            extras: [&source.extras, &gltf.json.extras, &gltf.json.asset.extras]
                .into_iter()
                .find(|extras| !extras.is_null())
                .cloned()
                .unwrap_or_default(),
            ..Self::default()
        };
        for (node, target) in targets.iter().enumerate() {
            if let Target::Bone(bone) = target {
                animation.skeleton.push((*bone, nodes.position(node)));
            }
        }
        for channel in &source.channels {
            let Some(node) = channel.target.node.filter(|n| *n < nodes.len()) else { continue };
            let sampler = source.samplers.get(channel.sampler);
            let sampler = sampler.ok_or_else(|| Error::Malformed("missing animation sampler".into()))?;
            let mut positions = || track(gltf, sampler, left, |v: [f32; 3]| Vec3::from(v));
            match (&targets[node], channel.target.path.as_str()) {
                (Target::Bone(bone), "rotation") => {
                    let before = nodes.parent_world(node).1;
                    let after = nodes[node].world_rotation().inverse();
                    let track =
                        track(gltf, sampler, left, Quat::from_array)?.map(|key, _| before * key * after);
                    animation.lengthen(Some(track.end()));
                    animation.bones.push((*bone, track));
                }
                (Target::Bone(Bone::Hips), "translation") => {
                    let track = positions()?;
                    animation.lengthen(Some(track.end()));
                    let (above, height) = (nodes.parent_world(node).0, nodes.position(node).y);
                    let place = |key, is_tangent| match is_tangent {
                        true => above.transform_vector3(key) / height,
                        false => above.transform_point3(key) / height,
                    };
                    animation.hips = (height > 1e-3).then(|| track.map(place));
                }
                (Target::Expression(name), "translation") => {
                    let track = positions()?;
                    animation.lengthen(Some(track.end()));
                    animation.faces.push(((*name).to_owned(), track));
                }
                (Target::Gaze, "rotation") => {
                    let track = track(gltf, sampler, left, Quat::from_array)?;
                    animation.lengthen(Some(track.end()));
                    animation.gaze = Some(track);
                }
                _ => {}
            }
        }
        Ok(animation)
    }

    pub(crate) fn rotations(&self, time: f32) -> impl Iterator<Item = (Bone, Quat)> {
        self.bones.iter().map(move |(bone, track)| (*bone, crate::node::normalized(track.sample(time))))
    }

    /// Hips position as a multiple of the hips' height.
    pub(crate) fn hips(&self, time: f32) -> Option<Vec3> {
        self.hips.as_ref().map(|track| track.sample(time))
    }

    pub(crate) fn faces(&self, time: f32) -> impl Iterator<Item = (&str, f32)> {
        self.faces.iter().map(move |(name, track)| (name.as_str(), track.sample(time).x.clamp(0.0, 1.0)))
    }

    /// Yaw and pitch in degrees.
    pub(crate) fn gaze(&self, time: f32) -> Option<(f32, f32)> {
        let rotation = crate::node::normalized(self.gaze.as_ref()?.sample(time));
        let (yaw, pitch, _) = rotation.to_euler(EulerRot::YXZ);
        Some((yaw.to_degrees(), pitch.to_degrees()))
    }
}

#[derive(Clone)]
enum Target<'a> {
    None,
    Bone(Bone),
    Expression(&'a String),
    Gaze,
}

/// `left` is how many more keys the file may have.
pub(crate) fn track<T, const N: usize>(
    gltf: &Gltf,
    sampler: &crate::gltf::AnimationSampler,
    left: &mut usize,
    convert: impl Fn([f32; N]) -> T,
) -> Result<Track<T>, Error> {
    let interpolation = match sampler.interpolation.as_deref() {
        Some("STEP") => Interpolation::Step,
        Some("CUBICSPLINE") => Interpolation::Cubic,
        _ => Interpolation::Linear,
    };
    let times = gltf.read_f32(sampler.input)?;
    use_keys(left, times.len())?;
    let values = gltf.read_f32(sampler.output)?;
    let per_key = if interpolation == Interpolation::Cubic { 3 } else { 1 };
    // Two keys at the same time are a sudden change.
    let sorted = times.windows(2).all(|t| t[0] <= t[1]);
    let finite = times.iter().chain(&values).all(|v| v.is_finite());
    if times.is_empty() || !sorted || !finite || values.len() != times.len() * per_key * N {
        return Err(Error::Malformed("animation keys are empty, unordered or incomplete".into()));
    }
    let keys = values.chunks_exact(N).map(|v| convert(std::array::from_fn(|i| v[i])));
    Ok(Track { times, values: keys.collect(), interpolation })
}

pub(crate) fn use_keys(left: &mut usize, count: usize) -> Result<(), Error> {
    let after = left.checked_sub(count);
    *left = after.ok_or_else(|| Error::Malformed("the animations use the same keys too often".into()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_interpolate() {
        let track = |interpolation, values: &[f32]| Track {
            times: vec![1.0, 3.0],
            values: values.iter().map(|x| Vec3::X * *x).collect(),
            interpolation,
        };
        let linear = track(Interpolation::Linear, &[0.0, 4.0]);
        assert_eq!([0.0, 1.5, 9.0].map(|t| linear.sample(t).x), [0.0, 1.0, 4.0]);
        assert_eq!(track(Interpolation::Step, &[0.0, 4.0]).sample(2.9).x, 0.0);
        // With both tangents equal to the slope, a cubic spline is a straight line.
        let cubic = track(Interpolation::Cubic, &[2.0, 0.0, 2.0, 2.0, 4.0, 2.0]);
        assert!((cubic.sample(1.5).x - 1.0).abs() < 1e-6);
    }
}
