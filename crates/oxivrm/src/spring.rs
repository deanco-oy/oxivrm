//! Spring bones: hair, clothes and accessories that swing.
//!
//! The simulation follows the `VRMC_springBone` reference algorithm, with two
//! changes. Every joint is retuned to the length of the step, so the motion is
//! nearly the same at any frame rate and equals the reference at 60 fps. And it
//! scales with the avatar's [`crate::Placement`], so a resized avatar moves the
//! same way.
//!
//! Constraints that follow a swinging node are applied here too, in one order
//! with the joints, so that nothing is a frame late.

use std::collections::HashMap;

use glam::{Mat4, Quat, Vec3};

use crate::constraint::Constraints;
use crate::node::{Nodes, Placement, dependency_order, normalized};

mod view;
pub use view::{Line, PhysicsView};

/// The step that the reference algorithm was tuned for. Longer ones are split.
const REFERENCE_STEP: f32 = 1.0 / 60.0;
/// After a longer pause, the simulation continues as if this much time passed.
const LONGEST_STEP: f32 = 0.25;
/// Bones shorter than this, in meters, have no meaningful direction to swing in.
const SHORTEST_BONE: f32 = 1e-4;
/// Shorter steps are collected until they add up to this.
const SHORTEST_STEP: f32 = 0.001;
/// After this many seconds without motion, the springs rest until something changes.
const SLEEP_AFTER: f32 = 0.5;
/// Slower than this, in meters per second, counts as no motion.
const SLEEP_SPEED: f32 = 1e-4;

/// A collider shape, in the space of its node.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(missing_docs)]
pub enum Shape {
    /// `inside` keeps joints in the sphere instead of out of it.
    Sphere { offset: Vec3, radius: f32, inside: bool },
    /// `inside` keeps joints in the capsule instead of out of it.
    Capsule { offset: Vec3, tail: Vec3, radius: f32, inside: bool },
    /// Keeps joints on the side the normal points to.
    Plane { offset: Vec3, normal: Vec3 },
}

/// Something hair and clothes bump into.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collider {
    /// The node it is attached to.
    pub node: usize,
    /// Its shape.
    pub shape: Shape,
}

/// A shape with its current place in the world.
#[derive(Debug, Clone, Copy)]
enum Placed {
    /// A sphere if both ends are the same.
    Round {
        start: Vec3,
        axis: Vec3,
        radius: f32,
        inside: bool,
    },
    Plane {
        center: Vec3,
        normal: Vec3,
    },
}

impl Shape {
    fn place(&self, world: Mat4, rotation: Quat, scale: f32) -> Placed {
        match *self {
            Shape::Sphere { offset, radius, inside } => {
                let start = world.transform_point3(offset);
                Placed::Round { start, axis: Vec3::ZERO, radius: radius * scale, inside }
            }
            Shape::Capsule { offset, tail, radius, inside } => {
                let start = world.transform_point3(offset);
                let axis = world.transform_point3(tail) - start;
                Placed::Round { start, axis, radius: radius * scale, inside }
            }
            Shape::Plane { offset, normal } => Placed::Plane {
                center: world.transform_point3(offset),
                normal: (rotation * normal).normalize_or_zero(),
            },
        }
    }

    /// The shape on its way from `old`, if it is still the same kind of shape.
    fn between(&self, old: &Shape, t: f32) -> Shape {
        let mut shape = *self;
        match (&mut shape, old) {
            (Shape::Sphere { offset, .. }, Shape::Sphere { offset: old, .. }) => {
                *offset = old.lerp(*offset, t)
            }
            (
                Shape::Capsule { offset, tail, .. },
                Shape::Capsule { offset: old_offset, tail: old_tail, .. },
            ) => (*offset, *tail) = (old_offset.lerp(*offset, t), old_tail.lerp(*tail, t)),
            (Shape::Plane { offset, .. }, Shape::Plane { offset: old, .. }) => *offset = old.lerp(*offset, t),
            _ => {}
        }
        shape
    }
}

impl Collider {
    fn place(&self, nodes: &Nodes) -> Placed {
        let node = &nodes[self.node];
        self.shape.place(node.world(), node.world_rotation(), nodes.placement.scale)
    }
}

impl Placed {
    /// How far to move the end of a bone to push it out, if they touch.
    fn push(&self, tail: Vec3, joint_radius: f32) -> Option<Vec3> {
        match *self {
            Placed::Round { start, axis, radius, inside } => {
                let along = (tail - start).dot(axis) / axis.length_squared().max(1e-12);
                let delta = tail - start - axis * along.clamp(0.0, 1.0);
                let length = delta.length();
                if inside {
                    let depth = length + joint_radius - radius;
                    return (depth > 0.0).then(|| -delta.normalize_or_zero() * depth);
                }
                let depth = radius + joint_radius - length;
                // From the exact center, any way out is as good as another.
                let away = || {
                    delta
                        .try_normalize()
                        .unwrap_or_else(|| axis.normalize_or(Vec3::Z).any_orthonormal_vector())
                };
                (depth > 0.0).then(|| away() * depth)
            }
            Placed::Plane { center, normal } => {
                let depth = joint_radius - (tail - center).dot(normal);
                (depth > 0.0).then_some(normal * depth)
            }
        }
    }

    /// Where the whole bone, not only its end, is deepest in the shape: the
    /// depth, the way out, and how far along the bone.
    fn overlap(&self, head: Vec3, tail: Vec3, joint_radius: f32) -> Option<(f32, Vec3, f32)> {
        let Placed::Round { start, axis, radius, inside: false } = *self else { return None };
        let (bone, gap) = (tail - head, head - start);
        let (aa, ee) = (bone.length_squared().max(1e-12), axis.length_squared());
        let (ab, ag, eg) = (bone.dot(axis), bone.dot(gap), axis.dot(gap));
        let on_bone = |t: f32| ((ab * t - ag) / aa).clamp(0.0, 1.0);
        let (s, t) = if ee < 1e-12 {
            (on_bone(0.0), 0.0)
        } else {
            let spread = aa * ee - ab * ab;
            let s = if spread > 1e-12 { ((ab * eg - ag * ee) / spread).clamp(0.0, 1.0) } else { 0.0 };
            let t = ((ab * s + eg) / ee).clamp(0.0, 1.0);
            (on_bone(t), t)
        };
        let delta = head + bone * s - start - axis * t;
        let depth = radius + joint_radius - delta.length();
        let away =
            || delta.try_normalize().unwrap_or_else(|| bone.normalize_or(Vec3::Z).any_orthonormal_vector());
        (depth > 0.0).then(|| (depth, away(), s))
    }
}

/// Limits how far a joint can bend (`VRMC_springBone_limit`). Angles are radians.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(missing_docs)]
pub enum Limit {
    Cone { angle: f32, rotation: Quat },
    Hinge { angle: f32, rotation: Quat },
    Spherical { pitch: f32, yaw: f32, rotation: Quat },
}

impl Limit {
    /// The space in which +Y is the middle of the limit. `rest` is the joint's
    /// rest rotation in the world.
    fn space(&self, rest: Quat, axis: Vec3) -> Quat {
        let (Limit::Cone { rotation, .. }
        | Limit::Hinge { rotation, .. }
        | Limit::Spherical { rotation, .. }) = *self;
        let to_axis = match axis == Vec3::NEG_Y {
            true => Quat::from_rotation_x(std::f32::consts::PI),
            false => Quat::from_rotation_arc(Vec3::Y, axis),
        };
        rest * to_axis * rotation
    }

    /// Constrains a direction.
    fn apply(&self, direction: Vec3, rest: Quat, axis: Vec3) -> Vec3 {
        const EDGE: f32 = 3.5e-4;
        let space = self.space(rest, axis);
        let d = space.inverse() * direction;
        let limited = match *self {
            Limit::Cone { angle, .. } if d.y < angle.cos() => {
                let side = Vec3::new(d.x, 0.0, d.z);
                let side = if side.length() < EDGE { Vec3::Z } else { side.normalize() };
                side * angle.sin() + Vec3::Y * angle.cos()
            }
            Limit::Cone { .. } => d,
            Limit::Hinge { angle, .. } => match d.y.hypot(d.z) {
                l if l < EDGE => Vec3::Y,
                l if d.y / l < angle.cos() => {
                    Vec3::new(0.0, angle.cos(), if d.z < 0.0 { -angle.sin() } else { angle.sin() })
                }
                l => Vec3::new(0.0, d.y / l, d.z / l),
            },
            Limit::Spherical { pitch, yaw, .. } => {
                let p = match () {
                    _ if d.y < EDGE - 1.0 => std::f32::consts::PI,
                    _ if d.y.hypot(d.z) < EDGE => 0.0,
                    _ => d.z.atan2(d.y),
                };
                let (p, y) = (p.clamp(-pitch, pitch), d.x.clamp(-1.0, 1.0).asin().clamp(-yaw, yaw));
                Vec3::new(y.sin(), y.cos() * p.cos(), y.cos() * p.sin())
            }
        };
        (space * limited).normalize_or(direction)
    }
}

/// Settings of a swinging joint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JointSettings {
    /// How strongly it returns to its rest direction.
    pub stiffness: f32,
    /// Strength of gravity.
    pub gravity_power: f32,
    /// Direction of gravity in the world.
    pub gravity_direction: Vec3,
    /// How fast it slows down, from 0 to 1.
    pub drag: f32,
    /// Collision radius in meters.
    pub hit_radius: f32,
    /// Optional limit on how far it bends.
    pub limit: Option<Limit>,
    /// The local rotation that it returns to, if not the one in the file. Set it
    /// every frame to play an animation on hair or clothes and let it swing.
    pub pose: Option<Quat>,
    /// How much of the swinging shows, from 0 for only `pose` to 1. The
    /// simulation goes on at 0, so fading back in does not jump.
    pub weight: f32,
}

impl Default for JointSettings {
    fn default() -> Self {
        Self {
            stiffness: 1.0,
            gravity_power: 0.0,
            gravity_direction: Vec3::NEG_Y,
            drag: 0.5,
            hit_radius: 0.0,
            limit: None,
            pose: None,
            weight: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Forces {
    wind: Vec3,
    gusts: f32,
    gravity_scale: f32,
    stiffness_scale: f32,
    whole_bones: bool,
}

impl Forces {
    /// Gusts depend only on time and place, so every frame rate gets the same.
    fn wind_at(&self, place: Vec3, time: f64) -> Vec3 {
        if self.gusts == 0.0 || self.wind == Vec3::ZERO {
            return self.wind;
        }
        let along = f64::from(place.dot(self.wind.normalize_or_zero())) * 2.0;
        let wave = |speed: f64, start: f64| (std::f64::consts::TAU * speed * time - along + start).sin();
        let gust = 0.5 * wave(0.31, 0.0) + 0.3 * wave(0.83, 1.7) + 0.2 * wave(1.9, 4.1);
        self.wind * (1.0 + self.gusts * gust as f32).max(0.0)
    }
}

/// How a joint moves during one step.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tuning {
    /// Part of the velocity that is kept.
    keep: f32,
    /// Factor on the forces.
    push: f32,
    /// How much of the rest pose's own motion the joint takes over directly.
    follow: f32,
}

impl Tuning {
    /// Close to rest, and with bones of length 1, the reference moves a joint by
    /// `(1 + k) x'' - (1 + u) x' + u x = 0` from frame to frame, where `u` is
    /// `1 - drag` and `k` is `pull`. This finds the `u` and `k` for a step of
    /// another length that pass through the same points, by raising the roots of
    /// that equation to the power of `step / REFERENCE_STEP`. `follow` then
    /// keeps the lag behind a steadily moving body the same.
    fn new(drag: f32, pull: f32, step: f32) -> Self {
        let frames = f64::from(step / REFERENCE_STEP);
        let (u, k) = (f64::from(1.0 - drag.clamp(0.0, 1.0)), f64::from(pull));
        if (frames - 1.0).abs() < 1e-4 {
            return Self { keep: u as f32, push: 1.0, follow: 0.0 };
        }
        let (keep, push) = if k < 1e-9 {
            let keep = u.powf(frames);
            (keep, if u < 1.0 { (1.0 - keep) / (1.0 - u) * frames } else { frames * frames })
        } else {
            let (half_sum, product) = ((1.0 + u) / (1.0 + k) / 2.0, u / (1.0 + k));
            let discriminant = half_sum * half_sum - product;
            let root = discriminant.abs().sqrt();
            let (sum, product) = if discriminant >= 0.0 {
                let a = (half_sum + root).powf(frames);
                let b = (half_sum - root).max(0.0).powf(frames);
                (a + b, a * b)
            } else {
                let angle = root.atan2(half_sum) * frames;
                (2.0 * product.powf(frames / 2.0) * angle.cos(), product.powf(frames))
            };
            let grown = 1.0 / (sum - product);
            (product * grown, (grown - 1.0) / k)
        };
        let follow = 1.0 - keep - (1.0 - u) * push / frames;
        Self { keep: keep as f32, push: push as f32, follow: follow as f32 }
    }
}

/// A node that swings.
#[derive(Debug, Clone)]
pub struct Joint {
    /// The node that is rotated.
    pub node: usize,
    /// Its settings.
    pub settings: JointSettings,
    /// Indices into [`SpringBones::colliders`].
    pub colliders: Vec<usize>,
    /// Motion is measured relative to this node instead of the world.
    center: Option<usize>,
    rest: Quat,
    /// Where the bone ends, in the joint's own space.
    end: Vec3,
    axis: Vec3,
    /// In center space.
    tail: Vec3,
    /// In center space, per second.
    velocity: Vec3,
    /// Where the tail would be at rest, in center space.
    goal: Vec3,
    /// Where a grab wants the tail to be, in the world.
    held: Option<Vec3>,
    /// A push in world meters per second, and for how much longer it lasts. It
    /// acts like a very short wind, so that it also moves joints with full drag
    /// and does the same at every frame rate.
    shove: Vec3,
    shove_left: f32,
    /// How deep the bone is in each of `colliders` at rest, in meters.
    allowed: Vec<f32>,
}

impl Joint {
    /// `nodes` must be at rest. Gives `None` for a joint without length.
    pub(crate) fn new(
        nodes: &Nodes,
        node: usize,
        end: Vec3,
        settings: JointSettings,
        colliders: Vec<usize>,
        center: Option<usize>,
    ) -> Option<Self> {
        let length = nodes[node].world().transform_vector3(end).length();
        let axis = end.try_normalize().filter(|_| length > SHORTEST_BONE)?;
        let rest = nodes[node].rotation;
        Some(Self {
            node,
            settings,
            colliders,
            center,
            rest,
            end,
            axis,
            tail: Vec3::ZERO,
            velocity: Vec3::ZERO,
            goal: Vec3::ZERO,
            held: None,
            shove: Vec3::ZERO,
            shove_left: 0.0,
            allowed: Vec::new(),
        })
    }

    /// The node that motion is measured against, if not the world.
    pub fn center(&self) -> Option<usize> {
        self.center
    }

    fn center_world(&self, nodes: &Nodes) -> Mat4 {
        self.center.map_or(Mat4::IDENTITY, |center| nodes[center].world())
    }

    fn pose(&self) -> Quat {
        self.settings.pose.map_or(self.rest, normalized)
    }

    fn reset(&mut self, nodes: &mut Nodes) {
        nodes[self.node].rotation = self.pose();
        nodes.update_one(self.node);
        self.hold_still(nodes);
    }

    /// Stops the motion, and keeps the direction the bone has now.
    fn hold_still(&mut self, nodes: &Nodes) {
        let tail = nodes[self.node].world().transform_point3(self.end);
        self.tail = inverse(self.center_world(nodes)).transform_point3(tail);
        let rest = nodes.parent_world(self.node).1 * self.pose() * self.axis;
        let head = nodes.position(self.node);
        self.goal = inverse(self.center_world(nodes)).transform_point3(head + rest * head.distance(tail));
        (self.velocity, self.shove_left) = (Vec3::ZERO, 0.0);
    }

    /// Moves the state along with something, in center space.
    fn carry(&mut self, shift: Mat4) {
        self.tail = shift.transform_point3(self.tail);
        self.goal = shift.transform_point3(self.goal);
        self.velocity = shift.transform_vector3(self.velocity);
    }

    fn step(&mut self, nodes: &mut Nodes, contacts: &Contacts, world: &Forces, time: f64, dt: f32) {
        let settings = self.settings;
        let scale = nodes.placement.scale;
        let parent = nodes.parent_world(self.node).1;
        let pose = self.pose();
        let rest = parent * pose;
        let head = nodes.position(self.node);
        let length = nodes[self.node].world().transform_vector3(self.end).length();

        let axis = rest * self.axis;
        let gravity = settings.gravity_direction * settings.gravity_power * world.gravity_scale;
        let stiffness = settings.stiffness * world.stiffness_scale;
        let mut force = (axis * stiffness + gravity + world.wind_at(head, time)) * scale;
        if self.shove_left > 0.0 {
            force += self.shove * (self.shove_left / dt).min(1.0);
            self.shove_left -= dt;
        }
        let tuning = Tuning::new(settings.drag, force.length() / length.max(1e-9) * REFERENCE_STEP, dt);

        let center = self.center_world(nodes);
        let goal = head + axis * length;
        let tail = center.transform_point3(self.tail + self.velocity * tuning.keep * dt)
            + (goal - center.transform_point3(self.goal)) * tuning.follow
            + force * tuning.push * REFERENCE_STEP;

        let aim = |tail: Vec3| {
            let direction = (tail - head).normalize_or(axis);
            settings.limit.map_or(direction, |limit| limit.apply(direction, parent * self.rest, self.axis))
        };
        let mut direction = aim(self.held.unwrap_or(tail));
        let free = head + direction * length;
        let radius = settings.hit_radius * scale;
        let own = self.colliders.iter().enumerate().filter_map(|(i, collider)| {
            Some((contacts.colliders.get(*collider)?, self.allowed.get(i).map_or(0.0, |depth| depth * scale)))
        });
        for (shape, allowed) in own.chain(contacts.obstacles.iter().map(|shape| (shape, 0.0))) {
            if let Some(push) = shape.push(head + direction * length, radius) {
                direction = aim(head + direction * length + push);
            }
            if world.whole_bones {
                let tail = head + direction * length;
                if let Some((depth, away, along)) = shape.overlap(head, tail, radius) {
                    if depth > allowed && along < 0.999 {
                        direction = aim(tail + away * (depth - allowed) / along.max(0.2));
                    }
                }
            }
        }
        let to_center = inverse(center);
        let tail = to_center.transform_point3(head + direction * length);
        if !tail.is_finite() {
            return self.reset(nodes);
        }
        let free = to_center.transform_point3(free);
        self.velocity = (free - self.tail) / dt;
        let pushed = tail - free;
        if let Some(way) = pushed.try_normalize() {
            // Shorter steps must not turn the same push into more speed, but
            // the push must stop the motion into the collider.
            let stop = -self.velocity.dot(way);
            self.velocity += way * (pushed.length() / dt).min((pushed.length() / REFERENCE_STEP).max(stop));
        }
        self.tail = tail;
        self.goal = to_center.transform_point3(goal);
        let turn = Quat::from_rotation_arc(self.axis, (rest.inverse() * direction).normalize());
        let shown = match settings.weight {
            w if w >= 1.0 => pose * turn,
            w => pose * Quat::IDENTITY.slerp(turn, w.max(0.0)),
        };
        nodes[self.node].rotation = normalized(shown);
        nodes.update_one(self.node);
    }
}

/// What the joints can bump into during one step.
struct Contacts<'a> {
    colliders: &'a [Placed],
    obstacles: &'a [Placed],
}

fn inverse(matrix: Mat4) -> Mat4 {
    match matrix.determinant() {
        d if d.abs() > 1e-20 => matrix.inverse(),
        _ => Mat4::IDENTITY,
    }
}

/// A node that moves with the springs, in the order of [`SpringBones::live`].
#[derive(Debug, Clone)]
struct Live {
    node: usize,
    /// Index in [`SpringBones::joints`].
    joint: Option<usize>,
    /// Whether a constraint sets this node.
    constrained: bool,
    /// Colliders on this node.
    colliders: Vec<usize>,
}

/// Joints that hang on the same node, and so are dragged along together.
#[derive(Debug, Clone)]
struct Chain {
    /// The closest node above the joints that is not live.
    node: usize,
    center: Option<usize>,
    /// Indices in [`SpringBones::joints`].
    joints: Vec<usize>,
    /// Where `node` was in the last step, in center space.
    world: Mat4,
    rotation: Quat,
}

impl Chain {
    fn place(&self, nodes: &Nodes) -> (Mat4, Quat) {
        let (world, rotation) = (nodes[self.node].world, nodes[self.node].world_rotation);
        self.center.map_or((world, rotation), |center| {
            let center = &nodes[center];
            (inverse(center.world) * world, normalized(center.world_rotation.inverse() * rotation))
        })
    }

    /// Moves the joints along with the part of the node's motion that is over
    /// `most`, in world meters.
    fn follow(&mut self, joints: &mut [Joint], nodes: &Nodes, most: f32) {
        let (old, old_rotation) = (self.world, self.rotation);
        let (now, rotation) = self.place(nodes);
        (self.world, self.rotation) = (now, rotation);
        if most.is_infinite() || old == now {
            return;
        }
        // How far the motion takes the tail that it moves the most.
        let motion = now * inverse(old);
        let center = self.center.map_or(Mat4::IDENTITY, |center| nodes[center].world);
        let distance = |i: &usize| {
            let tail = joints[*i].tail;
            center.transform_vector3(motion.transform_point3(tail) - tail).length()
        };
        let distance = self.joints.iter().map(distance).fold(0.0, f32::max);
        if distance <= most {
            return;
        }
        let felt = most / distance;
        let start = normalized(rotation.slerp(old_rotation, felt));
        let mut from = Mat4::from_quat(start * rotation.inverse()) * now;
        from.w_axis = now.w_axis.lerp(old.w_axis, felt);
        let shift = from * inverse(old);
        if shift.is_finite() {
            self.joints.iter().for_each(|i| joints[*i].carry(shift));
        }
    }
}

/// A push that waits for the next update.
#[derive(Debug, Clone, Copy)]
struct Push {
    point: Vec3,
    radius: f32,
    velocity: Vec3,
}

/// A joint whose end is held at a point.
#[derive(Debug, Clone, Copy)]
struct Grab {
    joint: usize,
    point: Vec3,
    before: Vec3,
}

/// What the springs saw when they fell asleep. Any change wakes them.
#[derive(Debug, Clone, PartialEq)]
struct Asleep {
    world: Forces,
    settings: Vec<JointSettings>,
    colliders: Vec<Collider>,
}

/// All spring bones of the avatar.
#[derive(Debug, Clone)]
pub struct SpringBones {
    /// Turn off to freeze hair and clothes in their current shape. They go on
    /// from there without a jump.
    pub enabled: bool,
    /// Push on every joint, in the world, in the same unit as
    /// [`JointSettings::gravity_power`]. A light breeze is about 0.1.
    pub wind: Vec3,
    /// How much the wind changes over time, from 0 for steady to 1.
    pub gusts: f32,
    /// Multiplies every joint's gravity.
    pub gravity_scale: f32,
    /// Multiplies every joint's stiffness. Above 1 is stiffer.
    pub stiffness_scale: f32,
    /// How much of the motion of [`Nodes::placement`] the springs feel, from 0
    /// to 1. For motion of the avatar's own bones, see
    /// [`SpringBones::max_body_speed`].
    pub influence: f32,
    /// The fastest that [`Nodes::placement`] can drag the springs along, in
    /// meters per second at the avatar's original size. Infinite by default.
    /// About 1.5 keeps hair calm while a user drags the avatar around.
    pub max_speed: f32,
    /// If [`Nodes::placement`] moves further than this in one update, the
    /// springs move along and keep their shape. In meters at the avatar's
    /// original size, 1 by default.
    pub teleport_distance: f32,
    /// The fastest that the avatar's own bones can drag the springs along, in
    /// meters per second at the avatar's original size. Infinite by default, as
    /// in the standard.
    pub max_body_speed: f32,
    /// The same limit while an [`crate::Animator`] moves over from one animation
    /// to another, 0.5 by default. A short fade into a very different pose is
    /// faster than any real movement, and would throw hair and skirts up. Raise
    /// it if they should swing more.
    pub max_fade_speed: f32,
    /// Lets the whole length of each bone collide, not only its end. That stops
    /// things from passing through long bones, but it can change how an avatar
    /// looks, as avatars are made for the standard behavior. Off by default.
    pub whole_bones: bool,
    /// The colliders that joints refer to.
    pub colliders: Vec<Collider>,
    /// Shapes in the world that every joint bumps into, such as a hand, a floor
    /// or furniture. Change them at any time. To move one, keep its index.
    pub obstacles: Vec<Shape>,
    joints: Vec<Joint>,
    /// Set by the animator for the next update.
    pub(crate) fading: bool,
    live: Vec<Live>,
    chains: Vec<Chain>,
    /// Other nodes that the live ones look at, with where they were last time.
    anchors: Vec<(usize, Mat4, Quat)>,
    waiting: f32,
    time: f64,
    placement: Placement,
    obstacles_before: Vec<Shape>,
    pushes: Vec<Push>,
    grabs: Vec<Grab>,
    paused: bool,
    /// Whether the next update starts at rest.
    settling: bool,
    still: f32,
    asleep: Option<Box<Asleep>>,
    placed: Vec<Placed>,
}

impl SpringBones {
    /// Also returns whether some nodes depend on each other in a loop.
    pub(crate) fn new(
        nodes: &mut Nodes,
        joints: Vec<Joint>,
        colliders: Vec<Collider>,
        constraints: &Constraints,
    ) -> (Self, bool) {
        let mut by_node = vec![None; nodes.len()];
        for (i, joint) in joints.iter().enumerate() {
            by_node[joint.node] = Some(i);
        }
        let needs = |node: usize, deps: &mut Vec<usize>| {
            deps.extend(nodes[node].parent());
            deps.extend(constraints.waits_for(node, |source| by_node[source].is_some()));
            if let Some(joint) = by_node[node].map(|i: usize| &joints[i]) {
                deps.extend(joint.center);
                deps.extend(joint.colliders.iter().map(|c| colliders[*c].node));
            }
        };
        let (order, looped) = dependency_order(nodes.len(), needs);
        // Live is what swings, what hangs on it, and what follows it.
        let mut is_live: Vec<bool> = by_node.iter().map(Option::is_some).collect();
        let mut found = Vec::new();
        for &node in &order {
            found.extend(nodes[node].parent());
            found.extend(constraints.waits_for(node, |source| by_node[source].is_some()));
            is_live[node] |= found.drain(..).any(|n| is_live[n]);
        }
        let mut anchors = Vec::new();
        for &node in order.iter().filter(|n| is_live[**n]) {
            needs(node, &mut anchors);
        }
        anchors.retain(|n| !is_live[*n]);
        anchors.sort_unstable();
        anchors.dedup();
        let mut chains: Vec<Chain> = Vec::new();
        let still = nodes.closest_above(|n| !is_live[n]);
        let mut known = HashMap::new();
        for (i, joint) in joints.iter().enumerate() {
            let Some(node) = still[joint.node] else { continue };
            let chain = *known.entry((node, joint.center)).or_insert_with(|| {
                let (world, rotation) = (Mat4::IDENTITY, Quat::IDENTITY);
                chains.push(Chain { node, center: joint.center, joints: Vec::new(), world, rotation });
                chains.len() - 1
            });
            chains[chain].joints.push(i);
        }
        let mut on_node: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, collider) in colliders.iter().enumerate() {
            on_node.entry(collider.node).or_default().push(i);
        }
        let anchors = anchors.into_iter().map(|n| (n, Mat4::IDENTITY, Quat::IDENTITY)).collect();
        let live = order.into_iter().filter(|n| is_live[*n]).map(|node| Live {
            node,
            joint: by_node[node],
            constrained: constraints.on(node).is_some(),
            colliders: on_node.remove(&node).unwrap_or_default(),
        });
        let mut springs = Self {
            enabled: true,
            wind: Vec3::ZERO,
            gusts: 0.0,
            gravity_scale: 1.0,
            stiffness_scale: 1.0,
            influence: 1.0,
            max_speed: f32::INFINITY,
            teleport_distance: 1.0,
            max_body_speed: f32::INFINITY,
            max_fade_speed: 0.5,
            fading: false,
            whole_bones: false,
            live: live.collect(),
            chains,
            colliders,
            obstacles: Vec::new(),
            joints,
            anchors,
            waiting: 0.0,
            time: 0.0,
            placement: nodes.placement,
            obstacles_before: Vec::new(),
            pushes: Vec::new(),
            grabs: Vec::new(),
            paused: false,
            settling: false,
            still: 0.0,
            asleep: None,
            placed: Vec::new(),
        };
        springs.reset(nodes, constraints);
        for joint in &mut springs.joints {
            let world = nodes[joint.node].world();
            let (head, tail) = (world.transform_point3(Vec3::ZERO), world.transform_point3(joint.end));
            let depth = |c: &usize| {
                let shape = springs.colliders[*c].place(nodes);
                shape.overlap(head, tail, joint.settings.hit_radius).map_or(0.0, |(depth, ..)| depth)
            };
            joint.allowed = joint.colliders.iter().map(depth).collect();
        }
        (springs, looped)
    }

    /// The swinging joints.
    pub fn joints(&self) -> &[Joint] {
        &self.joints
    }

    /// The settings of every joint, to change them while running. In the same
    /// order as [`SpringBones::joints`].
    pub fn settings_mut(&mut self) -> impl Iterator<Item = &mut JointSettings> {
        self.joints.iter_mut().map(|joint| &mut joint.settings)
    }

    /// The joint whose bone ends closest to a point in the world, and how far
    /// away that is.
    pub fn nearest_joint(&self, nodes: &Nodes, point: Vec3) -> Option<(usize, f32)> {
        self.nearest_joint_among(nodes, point, |_| true)
    }

    /// Like [`SpringBones::nearest_joint`], but only looks at the joints that `among`
    /// accepts. It gets their places in [`SpringBones::joints`].
    pub fn nearest_joint_among(
        &self,
        nodes: &Nodes,
        point: Vec3,
        among: impl Fn(usize) -> bool,
    ) -> Option<(usize, f32)> {
        let distance = |joint: &Joint| nodes[joint.node].world().transform_point3(joint.end).distance(point);
        let joints = self.joints.iter().enumerate().filter(|(i, _)| among(*i));
        joints.map(|(i, joint)| (i, distance(joint))).min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Changes the speed of joints near a point, for a poke, a pat or a blast.
    /// `velocity` is in meters per second and fades out toward `radius`.
    pub fn push(&mut self, point: Vec3, radius: f32, velocity: Vec3) {
        if point.is_finite() && velocity.is_finite() && radius > 0.0 {
            self.pushes.push(Push { point, radius, velocity });
        }
    }

    /// Pulls the end of a joint to a point in the world, and the bones above it
    /// along, until [`SpringBones::release`]. Call it again to move the point.
    /// Find a joint with [`SpringBones::nearest_joint`].
    pub fn grab(&mut self, joint: usize, point: Vec3) {
        if joint >= self.joints.len() || !point.is_finite() {
            return;
        }
        match self.grabs.iter_mut().find(|g| g.joint == joint) {
            Some(grab) => grab.point = point,
            None => self.grabs.push(Grab { joint, point, before: point }),
        }
    }

    /// Lets go of a joint, which then swings back.
    pub fn release(&mut self, joint: usize) {
        self.grabs.retain(|g| g.joint != joint);
        self.wake();
    }

    /// Lets hair and clothes hang still in the next [`crate::Vrm::update`], as if
    /// the avatar had been in its new pose and place for a while. For an avatar that
    /// was moved or posed while nobody saw it. It takes the time of up to 180 updates.
    pub fn settle(&mut self) {
        self.settling = true;
    }

    fn wake(&mut self) {
        (self.still, self.asleep) = (0.0, None);
    }

    /// Whether nothing has moved for a while. The springs then cost almost
    /// nothing, until something changes.
    pub fn is_asleep(&self) -> bool {
        self.asleep.is_some()
    }

    /// Puts every joint back to rest, without any motion. `nodes` must have
    /// current world transforms, and keeps them current.
    pub(crate) fn reset(&mut self, nodes: &mut Nodes, constraints: &Constraints) {
        self.waiting = 0.0;
        self.pushes.clear();
        for live in &self.live {
            nodes.update_one(live.node);
            if live.constrained {
                constraints.apply(live.node, nodes);
            }
            if let Some(joint) = live.joint {
                self.joints[joint].reset(nodes);
            }
        }
        self.remember(nodes);
        self.wake();
    }

    fn remember(&mut self, nodes: &Nodes) {
        for (node, world, rotation) in &mut self.anchors {
            (*world, *rotation) = (nodes[*node].world, nodes[*node].world_rotation);
        }
        for chain in &mut self.chains {
            (chain.world, chain.rotation) = chain.place(nodes);
        }
        self.placement = nodes.placement;
        self.obstacles_before.clone_from(&self.obstacles);
        self.grabs.iter_mut().for_each(|g| g.before = g.point);
    }

    /// Moves the springs along with the part of the avatar's motion that they
    /// should not feel, and with any change of its size.
    fn carry(&mut self, nodes: &Nodes, dt: f32) {
        let (old, new) = (self.placement, nodes.placement);
        if old == new {
            return;
        }
        let distance = old.translation.distance(new.translation) / new.scale.abs().max(1e-9);
        let felt = match distance {
            d if d > self.teleport_distance => 0.0,
            d if d > 0.0 => self.influence.clamp(0.0, 1.0).min(self.max_speed * dt / d),
            _ => self.influence.clamp(0.0, 1.0),
        };
        let matrix = |p: Placement| {
            Mat4::from_scale_rotation_translation(Vec3::splat(p.scale), p.rotation, p.translation)
        };
        let start = Placement {
            translation: new.translation.lerp(old.translation, felt),
            rotation: normalized(new.rotation.slerp(old.rotation, felt)),
            scale: new.scale,
        };
        let shift = matrix(start) * inverse(matrix(old));
        let turn = start.rotation * old.rotation.inverse();
        if !shift.is_finite() || !turn.is_finite() {
            return;
        }
        for (_, world, rotation) in &mut self.anchors {
            (*world, *rotation) = (shift * *world, normalized(turn * *rotation));
        }
        // With a center, the state is already relative to a node of the avatar.
        for joint in self.joints.iter_mut().filter(|j| j.center.is_none()) {
            joint.carry(shift);
        }
        for chain in self.chains.iter_mut().filter(|chain| chain.center.is_none()) {
            (chain.world, chain.rotation) = (shift * chain.world, normalized(turn * chain.rotation));
        }
    }

    /// `nodes` must have current world transforms, and keeps them current.
    pub(crate) fn update(&mut self, nodes: &mut Nodes, constraints: &Constraints, dt: f32) {
        if !self.enabled {
            self.paused = true;
            return;
        }
        if self.joints.is_empty() {
            return;
        }
        if std::mem::take(&mut self.settling) {
            self.reset(nodes, constraints);
            (self.paused, self.fading) = (false, false);
            for _ in 0..180 {
                self.update(nodes, constraints, REFERENCE_STEP);
                if self.is_asleep() {
                    break;
                }
            }
            return;
        }
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        if std::mem::take(&mut self.paused) {
            self.joints.iter_mut().for_each(|joint| joint.hold_still(nodes));
            self.remember(nodes);
        }
        self.waiting += dt;
        if self.waiting < SHORTEST_STEP {
            return;
        }
        let dt = std::mem::take(&mut self.waiting).min(LONGEST_STEP);
        let world = Forces {
            wind: self.wind,
            gusts: self.gusts,
            gravity_scale: self.gravity_scale,
            stiffness_scale: self.stiffness_scale,
            whole_bones: self.whole_bones,
        };
        if self.sleeps(nodes, &world, dt) {
            return;
        }
        self.carry(nodes, dt);
        for push in std::mem::take(&mut self.pushes) {
            for joint in &mut self.joints {
                let tail = joint.center_world(nodes).transform_point3(joint.tail);
                let near = 1.0 - tail.distance(push.point) / push.radius;
                if near > 0.0 {
                    let before = if joint.shove_left > 0.0 { joint.shove } else { Vec3::ZERO };
                    (joint.shove, joint.shove_left) = (before + push.velocity * near, REFERENCE_STEP);
                }
            }
        }
        // Frame times jitter, so a step may be a little longer than the reference.
        let steps = (dt / REFERENCE_STEP - 0.1).ceil().max(1.0);
        if steps > 1.0 {
            let now: Vec<_> =
                self.anchors.iter().map(|(n, ..)| (nodes[*n].world, nodes[*n].world_rotation)).collect();
            for step in 1..steps as u32 {
                let t = step as f32 / steps;
                for ((node, old, old_rotation), (new, rotation)) in self.anchors.iter().zip(&now) {
                    let between = normalized(old_rotation.lerp(*rotation, t));
                    let turn = Mat4::from_quat(between * rotation.inverse());
                    let mut world = turn * *new;
                    world.w_axis = old.w_axis.lerp(new.w_axis, t);
                    (nodes[*node].world, nodes[*node].world_rotation) = (world, between);
                }
                self.step(nodes, constraints, &world, t, dt / steps);
            }
            for ((node, ..), (matrix, rotation)) in self.anchors.iter().zip(now) {
                (nodes[*node].world, nodes[*node].world_rotation) = (matrix, rotation);
            }
        }
        self.step(nodes, constraints, &world, 1.0, dt / steps);
        self.remember(nodes);
        self.fading = false;
    }

    /// Whether this update can be skipped because nothing moves.
    fn sleeps(&mut self, nodes: &Nodes, world: &Forces, dt: f32) -> bool {
        let same = |(node, matrix, _): &(usize, Mat4, Quat)| nodes[*node].world == *matrix;
        let calm = self.pushes.is_empty()
            && self.grabs.is_empty()
            && (world.gusts == 0.0 || world.wind == Vec3::ZERO)
            && self.placement == nodes.placement
            && self.obstacles == self.obstacles_before
            && self.anchors.iter().all(same);
        if !calm {
            self.wake();
            return false;
        }
        if let Some(asleep) = &self.asleep {
            let settings = self.joints.iter().map(|joint| &joint.settings);
            if asleep.world == *world
                && asleep.colliders == self.colliders
                && asleep.settings.iter().eq(settings)
            {
                return true;
            }
            self.wake();
            return false;
        }
        let limit = (SLEEP_SPEED * nodes.placement.scale).powi(2);
        let quiet = self.joints.iter().all(|joint| joint.velocity.length_squared() < limit);
        self.still = if quiet { self.still + dt } else { 0.0 };
        if self.still > SLEEP_AFTER {
            self.asleep = Some(Box::new(Asleep {
                world: *world,
                settings: self.joints.iter().map(|joint| joint.settings).collect(),
                colliders: self.colliders.clone(),
            }));
        }
        false
    }

    /// `t` is how far this step is between the last update and this one.
    fn step(&mut self, nodes: &mut Nodes, constraints: &Constraints, world: &Forces, t: f32, dt: f32) {
        self.time += f64::from(dt);
        self.reach(nodes, t);
        let speed =
            if self.fading { self.max_body_speed.min(self.max_fade_speed) } else { self.max_body_speed };
        let most = speed.max(0.0) * dt * nodes.placement.scale.abs();
        for chain in &mut self.chains {
            chain.follow(&mut self.joints, nodes, most);
        }
        let mut placed = std::mem::take(&mut self.placed);
        placed.clear();
        placed.extend(self.colliders.iter().map(|c| c.place(nodes)));
        let count = placed.len();
        placed.extend(self.obstacles.iter().enumerate().map(|(i, shape)| {
            let shape = self.obstacles_before.get(i).map_or(*shape, |old| shape.between(old, t));
            shape.place(Mat4::IDENTITY, Quat::IDENTITY, 1.0)
        }));
        for live in &self.live {
            nodes.update_one(live.node);
            if live.constrained {
                constraints.apply(live.node, nodes);
            }
            if let Some(joint) = live.joint {
                let (colliders, obstacles) = placed.split_at(count);
                self.joints[joint].step(nodes, &Contacts { colliders, obstacles }, world, self.time, dt);
            }
            for &i in &live.colliders {
                if let Some(collider) = self.colliders.get(i) {
                    placed[i] = collider.place(nodes);
                }
            }
        }
        self.placed = placed;
    }

    /// Works out where each grabbed joint, and those above it, should point.
    fn reach(&mut self, nodes: &Nodes, t: f32) {
        self.joints.iter_mut().for_each(|joint| joint.held = None);
        for grab in &self.grabs {
            let end = |joint: &Joint| nodes[joint.node].world().transform_point3(joint.end);
            // Bones that end where the next one starts, from the grabbed one up.
            let mut chain = vec![grab.joint];
            let mut points = vec![end(&self.joints[grab.joint])];
            loop {
                let node = self.joints[*chain.last().unwrap()].node;
                let head = nodes.position(node);
                points.push(head);
                let above = std::iter::successors(nodes[node].parent(), |n| nodes[*n].parent())
                    .find_map(|n| self.joints.iter().position(|joint| joint.node == n));
                let near = 1e-3 * nodes.placement.scale;
                match above.filter(|i| end(&self.joints[*i]).distance(head) < near && !chain.contains(i)) {
                    Some(i) => chain.push(i),
                    None => break,
                }
            }
            // FABRIK: walk from the point up, then from the fixed top down.
            let top = {
                let node = self.joints[*chain.last().unwrap()].node;
                nodes.parent_world(node).0.transform_point3(nodes[node].translation)
            };
            let lengths: Vec<f32> = points.windows(2).map(|p| p[0].distance(p[1])).collect();
            let along =
                |from: Vec3, to: Vec3, length: f32| from + (to - from).normalize_or(Vec3::NEG_Y) * length;
            let last = points.len() - 1;
            for _ in 0..8 {
                points[0] = grab.before.lerp(grab.point, t);
                for i in 1..=last {
                    points[i] = along(points[i - 1], points[i], lengths[i - 1]);
                }
                points[last] = top;
                for i in (0..last).rev() {
                    points[i] = along(points[i + 1], points[i], lengths[i]);
                }
            }
            for (joint, point) in chain.into_iter().zip(points) {
                self.joints[joint].held = Some(point);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limited(limit: Limit, direction: Vec3) -> Vec3 {
        limit.apply(direction.normalize(), Quat::IDENTITY, Vec3::Y)
    }

    /// Without collisions, a joint near rest is a linear recurrence. Retuned to
    /// other steps it must reach the same place.
    #[test]
    fn tuning_passes_through_the_same_points() {
        for (drag, pull) in [(0.4, 0.05), (0.1, 0.001), (0.9, 0.3), (0.5, 0.0)] {
            let run = |step: f32, count: u32| {
                let tuning = Tuning::new(drag, pull, step);
                let (mut x, mut moved) = (1.0f32, 0.0);
                for _ in 0..count {
                    // Renormalizing the length turns a push into an implicit one.
                    let next = (x + moved * tuning.keep) / (1.0 + pull * tuning.push);
                    (moved, x) = (next - x, next);
                }
                x
            };
            // Both start at rest, but the first step differs, so compare the decay.
            let ratio = |step, count| run(step, count * 2) / run(step, count);
            let expected = ratio(REFERENCE_STEP, 12);
            for (step, count) in [(REFERENCE_STEP / 2.0, 24), (REFERENCE_STEP / 4.0, 48)] {
                let found = ratio(step, count);
                assert!((found - expected).abs() < 0.05, "{drag} {pull} {step}: {found} {expected}");
            }
        }
    }

    #[test]
    fn limits_follow_the_specification() {
        let rotation = Quat::IDENTITY;
        let (s, c) = 0.5f32.sin_cos();
        let cone = Limit::Cone { angle: 0.5, rotation };
        assert!(limited(cone, Vec3::X).abs_diff_eq(Vec3::new(s, c, 0.0), 1e-5));
        assert!(limited(cone, Vec3::NEG_Y).abs_diff_eq(Vec3::new(0.0, c, s), 1e-5));
        assert!(limited(cone, Vec3::Y).abs_diff_eq(Vec3::Y, 1e-5));
        let hinge = Limit::Hinge { angle: 0.5, rotation };
        assert!(limited(hinge, Vec3::X).abs_diff_eq(Vec3::Y, 1e-5));
        assert!(limited(hinge, Vec3::NEG_Y).abs_diff_eq(Vec3::new(0.0, c, s), 1e-5));
        assert!(limited(hinge, Vec3::new(1.0, 0.1, -1.0)).abs_diff_eq(Vec3::new(0.0, c, -s), 1e-5));
        let spherical = Limit::Spherical { pitch: 0.5, yaw: 0.5, rotation };
        assert!(limited(spherical, Vec3::X).abs_diff_eq(Vec3::new(s, c, 0.0), 1e-5));
        assert!(limited(spherical, Vec3::NEG_Y).abs_diff_eq(Vec3::new(0.0, c, s), 1e-5));
    }
}
