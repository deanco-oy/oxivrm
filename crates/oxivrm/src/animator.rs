//! Plays animations: transitions, layers and body-part masks.

use std::{collections::BTreeMap, sync::Arc};

use glam::{Quat, Vec3};

use crate::{
    Vrm,
    animation::Animation,
    humanoid::Bone,
    motion::{approach, decay, per_second, rate},
};

const FACE: usize = Bone::COUNT;
const GAZE: usize = Bone::COUNT + 1;

/// Parts of the avatar that an animation may move, and how strongly. Combine
/// masks with `|`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mask([f32; Bone::COUNT + 2]);

impl Mask {
    /// Everything.
    pub const ALL: Self = Self([1.0; Bone::COUNT + 2]);
    /// Nothing.
    pub const NONE: Self = Self([0.0; Bone::COUNT + 2]);
    /// Expressions.
    pub const FACE: Self = Self::NONE.set(FACE, 1.0);
    /// Eye direction.
    pub const GAZE: Self = Self::NONE.set(GAZE, 1.0);
    /// Spine and everything above it, without expressions and gaze. It eases in
    /// along the spine, so that the waist does not crease.
    pub const UPPER_BODY: Self = Self::below(Bone::Spine).with(Bone::Spine, 0.35).with(Bone::Chest, 0.7);
    /// Neck and head.
    pub const HEAD: Self = Self::below(Bone::Neck);
    /// Left shoulder, arm and hand.
    pub const LEFT_ARM: Self = Self::below(Bone::LeftShoulder);
    /// Right shoulder, arm and hand.
    pub const RIGHT_ARM: Self = Self::below(Bone::RightShoulder);
    /// Hips and legs.
    pub const LOWER_BODY: Self = {
        let mut mask = Self::below(Bone::Hips);
        let upper = Self::below(Bone::Spine);
        let mut i = 0;
        while i < Bone::COUNT {
            mask.0[i] -= upper.0[i];
            i += 1;
        }
        mask
    };

    /// A bone and everything that hangs from it.
    pub const fn below(bone: Bone) -> Self {
        let mut mask = Self::NONE.set(bone as usize, 1.0);
        let mut i = bone as usize + 1;
        // Parents come before their children, so one pass finds them all.
        while i < Bone::COUNT {
            if let Some(parent) = Bone::ALL[i].parent() {
                mask.0[i] = mask.0[parent as usize];
            }
            i += 1;
        }
        mask
    }

    /// Changes how strongly one bone is affected, from 0 to 1.
    pub const fn with(self, bone: Bone, strength: f32) -> Self {
        self.set(bone as usize, strength)
    }

    const fn set(mut self, i: usize, strength: f32) -> Self {
        self.0[i] = if strength > 0.0 { strength.min(1.0) } else { 0.0 };
        self
    }

    /// How strongly the mask includes a bone, from 0 to 1.
    pub const fn strength(&self, bone: Bone) -> f32 {
        self.0[bone as usize]
    }

    /// Whether the mask includes a bone at all.
    pub const fn contains(&self, bone: Bone) -> bool {
        self.strength(bone) > 0.0
    }
}

impl From<Bone> for Mask {
    fn from(bone: Bone) -> Self {
        Self::NONE.with(bone, 1.0)
    }
}

impl std::ops::BitOr for Mask {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i].max(other.0[i])))
    }
}

/// What happens when an animation reaches its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Repeat {
    /// Starts over. If the end does not meet the start, `Play::fade` smooths it.
    #[default]
    Loop,
    /// Keeps the last pose.
    Hold,
    /// Fades out over the last moments, giving way to the layers below.
    Once,
}

/// How an animation combines with the layers below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Blend {
    /// Takes the place of what is below.
    #[default]
    Replace,
    /// Adds its movement, measured from its first frame, to what is below. Good
    /// for breathing or a nod on top of any pose.
    Add,
}

/// How to play an animation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Play {
    /// Seconds to move over from what the layer shows now. With
    /// [`Repeat::Once`] also the time to fade out, and then at most half of the
    /// animation, so that a short one still shows.
    pub fade: f32,
    /// Playback speed. 1 is normal, and a negative speed plays from the end.
    pub speed: f32,
    /// What happens at the end.
    pub repeat: Repeat,
    /// The parts it may move.
    pub mask: Mask,
    /// How it combines with the layers below.
    pub blend: Blend,
}

impl Default for Play {
    fn default() -> Self {
        Self { fade: 0.25, speed: 1.0, repeat: Repeat::Loop, mask: Mask::ALL, blend: Blend::Replace }
    }
}

/// Something that happened during [`Animator::update`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The animation on this layer started over.
    Looped(u8),
    /// The animation on this layer reached its end, or with [`Repeat::Once`]
    /// began to fade out.
    Ended(u8),
}

/// A value that can be blended. Differences are vectors, so that they can fade.
trait Value: Copy + PartialEq {
    const NONE: Self;
    fn mix(self, other: Self, t: f32) -> Self;
    /// The way from `other` to this.
    fn from(self, other: Self) -> Vec3;
    fn moved(self, way: Vec3) -> Self;
    /// This, with `other` as its starting point.
    fn relative_to(self, other: Self) -> Self;
    fn plus(self, relative: Self) -> Self;
    /// A part of this, as a difference.
    fn part(self, t: f32) -> Self {
        Self::NONE.mix(self, t)
    }
}

impl Value for Quat {
    const NONE: Self = Quat::IDENTITY;
    fn mix(self, other: Self, t: f32) -> Self {
        // Most layers show fully or not at all, which needs no arithmetic.
        match t {
            t if t >= 1.0 => other,
            t if t <= 0.0 => self,
            t => self.slerp(other, t).normalize(),
        }
    }
    fn from(self, other: Self) -> Vec3 {
        let turn = self * other.conjugate();
        (if turn.w < 0.0 { -turn } else { turn }).to_scaled_axis()
    }
    fn moved(self, way: Vec3) -> Self {
        (Quat::from_scaled_axis(way) * self).normalize()
    }
    fn relative_to(self, other: Self) -> Self {
        other.conjugate() * self
    }
    fn plus(self, relative: Self) -> Self {
        (self * relative).normalize()
    }
}

impl Value for Vec3 {
    const NONE: Self = Vec3::ZERO;
    fn mix(self, other: Self, t: f32) -> Self {
        self.lerp(other, t)
    }
    fn from(self, other: Self) -> Vec3 {
        self - other
    }
    fn moved(self, way: Vec3) -> Self {
        self + way
    }
    fn relative_to(self, other: Self) -> Self {
        self - other
    }
    fn plus(self, relative: Self) -> Self {
        self + relative
    }
}

/// A value and how strongly it is meant, from 0 to 1.
#[derive(Debug, Clone, Copy)]
struct Channel<T> {
    value: T,
    weight: f32,
}

impl<T: Value> Channel<T> {
    const NONE: Self = Self { value: T::NONE, weight: 0.0 };

    /// Puts this on top of `under`.
    fn over(self, under: &mut Self, strength: f32) {
        let above = self.weight * strength;
        let weight = above + under.weight * (1.0 - above);
        if above > 0.0 {
            under.value = under.value.mix(self.value, (above / weight).min(1.0));
        }
        under.weight = weight;
    }
}

/// One value for everything that animations can move. Gaze is yaw and pitch in
/// degrees, and a face is a weight, both kept in the first numbers of a vector.
#[derive(Debug, Clone)]
struct Set<B, V> {
    bones: [B; Bone::COUNT],
    hips: V,
    gaze: V,
    /// In the order of the avatar's expressions.
    faces: Vec<V>,
}

type Pose = Set<Channel<Quat>, Channel<Vec3>>;
/// What layers add on top of a [`Pose`].
type Added = Set<Quat, Vec3>;

impl<B: Copy, V: Copy> Set<B, V> {
    fn new(bone: B, value: V) -> Self {
        Self { bones: [bone; Bone::COUNT], hips: value, gaze: value, faces: Vec::new() }
    }

    fn fill(&mut self, bone: B, value: V, faces: usize) {
        self.bones.fill(bone);
        (self.hips, self.gaze) = (value, value);
        self.faces.clear();
        self.faces.resize(faces, value);
    }
}

impl Pose {
    fn none() -> Self {
        Self::new(Channel::NONE, Channel::NONE)
    }
}

/// Runs the same code for every bone, the hips' position, the gaze and each face.
macro_rules! each {
    ($($name:ident in $set:expr),+; $body:block) => {{
        for i in 0..Bone::COUNT {
            $(let $name = &mut $set.bones[i];)+
            $body
        }
        { $(let $name = &mut $set.hips;)+ $body }
        { $(let $name = &mut $set.gaze;)+ $body }
        let count = [$($set.faces.len()),+].into_iter().min().unwrap_or(0);
        for i in 0..count {
            $(let $name = &mut $set.faces[i];)+
            $body
        }
    }};
}

/// What is left of the difference between the pose that was shown and the
/// animation that took over.
#[derive(Debug, Clone, Copy, Default)]
struct Drift {
    way: Vec3,
    speed: Vec3,
    /// Way and speed of the channel's weight, as X.
    weight: Vec3,
    weight_speed: Vec3,
}

/// A transition does not carry on turning faster than this, in radians per second.
const FASTEST: f32 = 12.0;

#[derive(Debug, Clone)]
struct Layer {
    index: u8,
    animation: Arc<Animation>,
    options: Play,
    time: f32,
    /// Grows and shrinks evenly between 0 and 1.
    weight: f32,
    /// Change of `weight` per second.
    fading: f32,
    /// Set by the user.
    strength: f32,
    /// Another animation took the layer over and this one only fades out.
    replaced: bool,
    ended: bool,
    /// It has been shown at least once.
    posed: bool,
    /// The next frame starts a transition from what is shown.
    take_over: bool,
    /// The last frame was not a movement, so it says nothing about speed.
    jumped: bool,
    drifts: Set<Drift, Drift>,
    /// Seconds until the drifts are over.
    drifting: f32,
    /// The first frame, for [`Blend::Add`].
    start: Option<Box<Pose>>,
    shown: Pose,
    before: Pose,
    last_dt: f32,
}

/// Plays animations on an avatar.
///
/// Each layer plays one animation. Starting another there moves over to it from
/// whatever the layer shows, at the speed it is moving, so you can change your
/// mind at any time. Higher layers go on top of lower ones, so a wave on layer 1
/// with [`Mask::RIGHT_ARM`] leaves the idle animation on layer 0 running.
///
/// ```no_run
/// # use std::sync::Arc; use oxivrm::*;
/// # fn frame(avatar: &mut Vrm, idle: Arc<Animation>, wave: Arc<Animation>) {
/// let mut animator = Animator::new();
/// animator.play(0, idle, Play::default());
/// animator.play(1, wave, Play { repeat: Repeat::Once, mask: Mask::RIGHT_ARM, ..Play::default() });
/// // Each frame:
/// animator.update(1.0 / 60.0, avatar);
/// avatar.update(1.0 / 60.0);
/// # }
/// ```
///
/// Bones that no animation moves stay under your control. To adjust one that is
/// animated, change it between the two calls. For the face, see
/// [`crate::Expressions`].
#[derive(Debug, Clone)]
pub struct Animator {
    /// From bottom to top.
    layers: Vec<Layer>,
    base: BTreeMap<Bone, Quat>,
    events: Vec<Event>,
    pose: Pose,
    added: Added,
    /// The bones, then the hips' position, that were moved in the last frame.
    moved: [bool; Bone::COUNT + 1],
    /// Kept between frames so that updating does not allocate.
    scratch: Pose,
    ahead: Pose,
}

impl Default for Animator {
    fn default() -> Self {
        Self {
            layers: Vec::new(),
            base: BTreeMap::new(),
            events: Vec::new(),
            pose: Pose::none(),
            added: Added::new(Quat::IDENTITY, Vec3::ZERO),
            moved: [false; Bone::COUNT + 1],
            scratch: Pose::none(),
            ahead: Pose::none(),
        }
    }
}

impl Animator {
    /// Creates an animator that plays nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the rotation a bone returns to when animations let go of it. The
    /// default is the T-pose, so you may want to lower the arms.
    pub fn set_base_rotation(&mut self, bone: Bone, rotation: Quat) {
        self.base.insert(bone, rotation);
    }

    fn layer(&mut self, index: u8) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.index == index && !l.replaced)
    }

    /// Plays an animation on a layer, moving over from what it shows now.
    pub fn play(&mut self, layer: u8, animation: Arc<Animation>, mut options: Play) {
        if options.repeat == Repeat::Once {
            options.fade = options.fade.min(animation.duration / options.speed.abs() / 2.0);
        }
        let time = if options.speed < 0.0 { animation.duration } else { 0.0 };
        let mut strength = 1.0;
        if let Some(playing) = self.layer(layer) {
            if playing.options.blend == options.blend {
                playing.take_over = options.fade > 0.0;
                if !playing.take_over {
                    (playing.drifting, playing.jumped) = (0.0, true);
                }
                (playing.animation, playing.options, playing.time) = (animation, options, time);
                (playing.start, playing.ended) = (None, false);
                playing.fading = per_second(options.fade);
                return;
            }
            // Added movement and whole poses cannot turn into each other, so one
            // fades out while the other fades in.
            (playing.replaced, playing.fading) = (true, -per_second(options.fade));
            strength = playing.strength;
        }
        let new = Layer {
            index: layer,
            animation,
            options,
            time,
            weight: 0.0,
            fading: per_second(options.fade),
            strength,
            replaced: false,
            ended: false,
            posed: false,
            take_over: false,
            jumped: true,
            drifts: Set::new(Drift::default(), Drift::default()),
            drifting: 0.0,
            start: None,
            shown: Pose::none(),
            before: Pose::none(),
            last_dt: 0.0,
        };
        let at = self.layers.partition_point(|l| l.index <= layer);
        self.layers.insert(at, new);
    }

    /// Fades a layer out over `fade` seconds.
    pub fn stop(&mut self, layer: u8, fade: f32) {
        if let Some(layer) = self.layer(layer) {
            layer.fading = -per_second(fade);
        }
    }

    /// How strongly a layer shows, from 0 to 1. Lasts until the layer ends.
    pub fn set_strength(&mut self, layer: u8, strength: f32) {
        if let Some(layer) = self.layer(layer) {
            layer.strength = if strength > 0.0 { strength.min(1.0) } else { 0.0 };
        }
    }

    /// Changes the speed of what plays on a layer. 0 pauses it.
    pub fn set_speed(&mut self, layer: u8, speed: f32) {
        if let Some(layer) = self.layer(layer) {
            layer.options.speed = speed;
        }
    }

    /// Jumps to a time in seconds.
    pub fn seek(&mut self, layer: u8, time: f32) {
        if let Some(layer) = self.layer(layer) {
            layer.time = time.clamp(0.0, layer.animation.duration);
            if layer.ended && layer.options.repeat == Repeat::Once {
                // It was fading out.
                layer.fading = per_second(layer.options.fade);
            }
            (layer.ended, layer.jumped) = (false, true);
        }
    }

    /// Time in seconds of what plays on a layer. `None` once it has ended.
    pub fn time(&self, layer: u8) -> Option<f32> {
        self.layers.iter().find(|l| l.index == layer && !l.replaced).map(|l| l.time)
    }

    /// What happened during the last [`Animator::update`].
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// Advances by `dt` seconds and poses the avatar. Call it before
    /// [`Vrm::update`].
    pub fn update(&mut self, dt: f32, vrm: &mut Vrm) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let faces = vrm.expressions.list().len();
        self.events.clear();
        self.pose.fill(Channel::NONE, Channel::NONE, faces);
        self.added.fill(Quat::IDENTITY, Vec3::ZERO, faces);
        let events = &mut self.events;
        self.layers.retain_mut(|layer| layer.advance(dt, events));
        for layer in &mut self.layers {
            layer.pose(dt, vrm, &mut self.scratch, &mut self.ahead);
            // An even fade would start and stop abruptly.
            let strength = layer.strength * layer.weight * layer.weight * (3.0 - 2.0 * layer.weight);
            match layer.options.blend {
                Blend::Replace => each!(top in layer.shown, under in self.pose, added in self.added; {
                    top.over(under, strength);
                    if *added != Value::NONE {
                        *added = added.part(1.0 - top.weight * strength);
                    }
                }),
                Blend::Add => each!(top in layer.shown, added in self.added; {
                    *added = added.plus(top.value.part(top.weight * strength));
                }),
            }
        }
        // Drifts go on for twice the fade, but the second half hardly moves anything.
        let fading = |layer: &Layer| {
            layer.drifting > layer.options.fade || (layer.weight < 1.0 && layer.fading != 0.0)
        };
        vrm.springs.fading |= self.layers.iter().any(fading);
        self.apply(vrm);
    }

    fn apply(&mut self, vrm: &mut Vrm) {
        // What was moved last time but no longer is goes back to base.
        for bone in Bone::ALL {
            let (channel, added) = (self.pose.bones[bone as usize], self.added.bones[bone as usize]);
            let moves = channel.weight > 0.0 || added != Quat::IDENTITY;
            if std::mem::replace(&mut self.moved[bone as usize], moves) || moves {
                let base = self.base.get(&bone).copied().unwrap_or_default();
                let rotation = base.mix(channel.value, channel.weight);
                let same = added == Quat::IDENTITY;
                vrm.humanoid.set_rotation(bone, if same { rotation } else { rotation.plus(added) });
            }
        }
        let (hips, added) = (self.pose.hips, self.added.hips);
        let moves = hips.weight > 0.0 || added != Vec3::ZERO;
        if std::mem::replace(&mut self.moved[Bone::COUNT], moves) || moves {
            let rest = vrm.humanoid.rest_position(Bone::Hips).unwrap_or_default();
            vrm.humanoid.set_hips_position(rest.lerp(hips.value * rest.y, hips.weight) + added * rest.y);
        }
        let faces = self.pose.faces.iter().zip(&self.added.faces);
        vrm.expressions.animate(faces.map(|(face, added)| face.value.x * face.weight + added.x));
        if let Some(look_at) = &mut vrm.look_at {
            let gaze = self.pose.gaze.value + self.added.gaze;
            look_at.animate((gaze.x, gaze.y), self.pose.gaze.weight);
        }
    }
}

impl Layer {
    /// Returns whether the layer still shows anything.
    fn advance(&mut self, dt: f32, events: &mut Vec<Event>) -> bool {
        let Play { speed, fade, repeat, .. } = self.options;
        let duration = self.animation.duration;
        self.time += dt * speed;
        let past = self.time >= duration || self.time < 0.0;
        if repeat == Repeat::Loop && duration > 0.0 {
            if past {
                self.time = self.time.rem_euclid(duration);
                (self.take_over, self.jumped) = (fade > 0.0, self.jumped || fade <= 0.0);
                if !self.replaced {
                    events.push(Event::Looped(self.index));
                }
            }
        } else {
            self.time = self.time.clamp(0.0, duration);
            let way = if speed < 0.0 { self.time } else { duration - self.time };
            let last_moments = repeat == Repeat::Once && way <= fade * speed.abs();
            if repeat != Repeat::Loop && !self.ended && speed != 0.0 && (way <= 0.0 || last_moments) {
                self.ended = true;
                if repeat == Repeat::Once {
                    self.fading = -per_second(fade);
                }
                if !self.replaced {
                    events.push(Event::Ended(self.index));
                }
            }
        }
        let goal = f32::from(self.fading > 0.0);
        self.weight = approach(self.weight, goal, self.fading.abs(), dt);
        self.weight > 0.0 || self.fading > 0.0
    }

    /// Works out what the layer shows in this frame.
    fn pose(&mut self, dt: f32, vrm: &Vrm, next: &mut Pose, ahead: &mut Pose) {
        // The app may have added expressions since then.
        let known = |start: &Pose| start.faces.len() == vrm.expressions.list().len();
        if self.options.blend == Blend::Add && !self.start.as_deref().is_some_and(known) {
            let mut start = Pose::none();
            sample(&self.animation, 0.0, &self.options.mask, vrm, &mut start);
            self.start = Some(Box::new(start));
        }
        self.sample(self.time, vrm, next);
        if std::mem::take(&mut self.take_over) && self.posed {
            self.begin_transition(dt, vrm, next, ahead);
        }
        if self.drifting > 0.0 {
            let rate = rate(self.options.fade);
            each!(to in next, drift in self.drifts, shown in self.shown; {
                if to.weight <= 0.0 {
                    // The new animation leaves this alone, so it stays put while it fades.
                    to.value = shown.value;
                } else {
                    decay(&mut drift.way, &mut drift.speed, rate, dt);
                    to.value = to.value.moved(drift.way);
                }
                decay(&mut drift.weight, &mut drift.weight_speed, rate, dt);
                to.weight = (to.weight + drift.weight.x).clamp(0.0, 1.0);
            });
            self.drifting -= dt;
        }
        std::mem::swap(&mut self.before, &mut self.shown);
        std::mem::swap(&mut self.shown, next);
        if std::mem::take(&mut self.jumped) {
            self.before.clone_from(&self.shown);
        }
        (self.last_dt, self.posed) = (dt, true);
    }

    fn begin_transition(&mut self, dt: f32, vrm: &Vrm, next: &mut Pose, ahead: &mut Pose) {
        const STEP: f32 = 1.0 / 120.0;
        let time = self.time + STEP * self.options.speed;
        let ends = time < 0.0 || time > self.animation.duration;
        self.sample(if ends { self.time } else { time }, vrm, ahead);
        let last_dt = self.last_dt;
        self.drifts.fill(Drift::default(), Drift::default(), next.faces.len());
        each!(to in next, drift in self.drifts, soon in ahead, shown in self.shown, before in self.before; {
            if shown.weight > 0.0 && to.weight > 0.0 {
                let speed = |way: Vec3, dt: f32| if dt > 0.0 { way / dt } else { Vec3::ZERO };
                let shown_speed = speed(shown.value.from(before.value), last_dt);
                let goal_speed = speed(soon.value.from(to.value), STEP);
                // Compared at the last frame, so that this frame is the first step.
                drift.way = shown.value.from(to.value.moved(goal_speed * -dt));
                drift.speed = shown_speed - goal_speed;
            }
            drift.weight.x = shown.weight - to.weight;
        });
        for drift in &mut self.drifts.bones {
            drift.speed = drift.speed.clamp_length_max(FASTEST);
        }
        self.drifting = self.options.fade * 2.0;
    }

    fn sample(&mut self, time: f32, vrm: &Vrm, out: &mut Pose) {
        sample(&self.animation, time, &self.options.mask, vrm, out);
        if let Some(start) = &mut self.start {
            each!(value in out, first in start; { value.value = value.value.relative_to(first.value); });
        }
    }
}

/// The animation's pose at one moment, as far as the mask lets it through.
fn sample(animation: &Animation, time: f32, mask: &Mask, vrm: &Vrm, out: &mut Pose) {
    out.fill(Channel::NONE, Channel::NONE, vrm.expressions.list().len());
    for (bone, value) in animation.rotations(time) {
        out.bones[bone as usize] = Channel { value, weight: 1.0 };
    }
    // An avatar may lack a bone that is animated, such as the upper chest.
    // Its children then take over the rotation, so the pose still looks right.
    for bone in Bone::ALL {
        let Some(parent) = bone.parent().filter(|p| vrm.humanoid.node(*p).is_none()) else { continue };
        let above = out.bones[parent as usize];
        // Only as much of it as the mask would have let through on the bone itself.
        let strength = above.weight * mask.strength(parent);
        if strength > 0.0 {
            let own = out.bones[bone as usize].value;
            let value = above.value.part(strength) * own;
            out.bones[bone as usize] = Channel { value, weight: 1.0 };
        }
    }
    if let Some(value) = animation.hips(time) {
        out.hips = Channel { value, weight: 1.0 };
    }
    if let Some((yaw, pitch)) = animation.gaze(time) {
        out.gaze = Channel { value: Vec3::new(yaw, pitch, 0.0), weight: mask.0[GAZE] };
    }
    for (name, weight) in animation.faces(time) {
        if let Some(i) = vrm.expressions.index(name) {
            out.faces[i] = Channel { value: Vec3::X * weight, weight: mask.0[FACE] };
        }
    }
    for (channel, strength) in out.bones.iter_mut().zip(mask.0) {
        channel.weight *= strength;
    }
    out.hips.weight *= mask.strength(Bone::Hips);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_follow_the_skeleton() {
        assert!(Mask::UPPER_BODY.contains(Bone::RightLittleDistal));
        assert!(!Mask::UPPER_BODY.contains(Bone::Hips));
        assert!(Mask::UPPER_BODY.strength(Bone::Spine) < Mask::UPPER_BODY.strength(Bone::Neck));
        assert!(Mask::LOWER_BODY.contains(Bone::Hips) && Mask::LOWER_BODY.contains(Bone::LeftToes));
        assert!(!Mask::LOWER_BODY.contains(Bone::Head));
        assert!(!Mask::RIGHT_ARM.contains(Bone::LeftHand));
        assert_eq!((Mask::HEAD | Mask::FACE).0[FACE], 1.0);
    }
}
