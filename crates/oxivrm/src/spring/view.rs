//! Shows what the springs do, as lines.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::{Mat4, Quat, Vec3};

use super::{Joint, Limit, Placed, SpringBones};
use crate::node::Nodes;

/// Closer than this, in meters, counts as touching.
const TOUCH: f32 = 5e-4;
/// Half the width of the square that stands for an endless plane, in meters.
const PLANE: f32 = 0.25;

/// A line in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(missing_docs)]
pub struct Line {
    pub from: Vec3,
    pub to: Vec3,
    /// Linear red, green and blue.
    pub color: [f32; 3],
}

/// Shows spring bones, colliders and limits as lines, to find out why hair or
/// clothes move the way they do. Each part has a color, or `None` to hide it.
///
/// ```no_run
/// # use oxivrm::*;
/// # fn frame(avatar: &Vrm, lines: &mut Vec<Line>) {
/// // After Vrm::update:
/// lines.clear();
/// PhysicsView::default().lines(&avatar.springs, &avatar.nodes, lines);
/// // Then draw the lines on top of the avatar.
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsView {
    /// The swinging bones, each from its head to its end.
    pub bones: Option<[f32; 3]>,
    /// The balls at the ends of the bones, which are what collides.
    pub ends: Option<[f32; 3]>,
    /// Colliders that keep the ends out.
    pub colliders: Option<[f32; 3]>,
    /// Colliders that keep the ends in.
    pub inside_colliders: Option<[f32; 3]>,
    /// [`SpringBones::obstacles`].
    pub obstacles: Option<[f32; 3]>,
    /// Takes the place of the other colors on ends, colliders and obstacles that
    /// touch each other.
    pub touching: Option<[f32; 3]>,
    /// How far a bone can bend, drawn where its end can be.
    pub limits: Option<[f32; 3]>,
}

impl Default for PhysicsView {
    fn default() -> Self {
        Self {
            bones: Some([1.0, 0.8, 0.1]),
            ends: Some([0.9, 0.35, 0.05]),
            colliders: Some([0.05, 0.5, 1.0]),
            inside_colliders: Some([0.4, 0.15, 1.0]),
            obstacles: Some([0.4, 0.4, 0.4]),
            touching: Some([1.0, 0.02, 0.05]),
            limits: Some([0.05, 0.8, 0.2]),
        }
    }
}

impl PhysicsView {
    /// Adds the lines for the avatar's current pose. Call it after
    /// [`crate::Vrm::update`].
    pub fn lines(&self, springs: &SpringBones, nodes: &Nodes, lines: &mut Vec<Line>) {
        let scale = nodes.placement.scale.abs();
        let own = springs.colliders.len();
        let mut shapes: Vec<Placed> = springs.colliders.iter().map(|c| c.place(nodes)).collect();
        shapes.extend(springs.obstacles.iter().map(|o| o.place(Mat4::IDENTITY, Quat::IDENTITY, 1.0)));
        let mut touched = vec![false; shapes.len()];

        for joint in &springs.joints {
            let world = nodes[joint.node].world();
            let (head, end) = (world.w_axis.truncate(), world.transform_point3(joint.end));
            if let Some(color) = self.bones {
                lines.push(Line { from: head, to: end, color });
            }
            let radius = joint.settings.hit_radius * scale;
            let mut touches = false;
            for i in joint.colliders.iter().copied().chain(own..shapes.len()) {
                let Some(shape) = shapes.get(i) else { continue };
                if shape.push(end, radius + TOUCH * scale).is_some() {
                    (touched[i], touches) = (true, true);
                }
            }
            if let Some(color) = self.color(self.ends, touches) {
                ball(&mut Pen { lines, color }, end, Vec3::ZERO, radius, 12);
            }
            if let (Some(limit), Some(color)) = (&joint.settings.limit, self.limits) {
                limited(&mut Pen { lines, color }, joint, limit, nodes, head, head.distance(end));
            }
        }
        for (i, (shape, touches)) in shapes.iter().zip(touched).enumerate() {
            let color = match shape {
                _ if i >= own => self.obstacles,
                Placed::Round { inside: true, .. } => self.inside_colliders,
                _ => self.colliders,
            };
            let Some(color) = self.color(color, touches) else { continue };
            let pen = &mut Pen { lines, color };
            match *shape {
                Placed::Round { start, axis, radius, .. } => ball(pen, start, axis, radius, 24),
                Placed::Plane { center, normal } => plane(pen, center, normal, PLANE * scale),
            }
        }
    }

    fn color(&self, color: Option<[f32; 3]>, touches: bool) -> Option<[f32; 3]> {
        color.map(|color| if touches { self.touching.unwrap_or(color) } else { color })
    }
}

struct Pen<'a> {
    lines: &'a mut Vec<Line>,
    color: [f32; 3],
}

impl Pen<'_> {
    fn line(&mut self, from: Vec3, to: Vec3) {
        self.lines.push(Line { from, to, color: self.color });
    }

    /// Connects the points for `t` from 0 to 1.
    fn curve(&mut self, steps: usize, at: impl Fn(f32) -> Vec3) {
        let mut from = at(0.0);
        for i in 1..=steps {
            let to = at(i as f32 / steps as f32);
            self.line(from, to);
            from = to;
        }
    }

    /// Part of a circle from `x` over `y`.
    fn arc(&mut self, steps: usize, center: Vec3, x: Vec3, y: Vec3, angle: f32) {
        self.curve(steps, |t| {
            let (sin, cos) = (t * angle).sin_cos();
            center + x * cos + y * sin
        });
    }
}

/// A sphere, or a capsule if `axis` has a length. `steps` is per full circle.
fn ball(pen: &mut Pen, start: Vec3, axis: Vec3, radius: f32, steps: usize) {
    if radius <= 0.0 {
        return;
    }
    let along = axis.normalize_or_zero();
    if along == Vec3::ZERO {
        for (x, y) in [(Vec3::X, Vec3::Y), (Vec3::Y, Vec3::Z), (Vec3::Z, Vec3::X)] {
            pen.arc(steps, start, x * radius, y * radius, TAU);
        }
        return;
    }
    let (x, y) = along.any_orthonormal_pair();
    let (x, y, along) = (x * radius, y * radius, along * radius);
    pen.arc(steps, start, x, y, TAU);
    pen.arc(steps, start + axis, x, y, TAU);
    for side in [x, y] {
        pen.arc(steps / 2, start, side, -along, PI);
        pen.arc(steps / 2, start + axis, side, along, PI);
        pen.line(start + side, start + axis + side);
        pen.line(start - side, start + axis - side);
    }
}

/// A square with a cross, and a line to the side that the ends are kept on.
fn plane(pen: &mut Pen, center: Vec3, normal: Vec3, size: f32) {
    let Some(normal) = normal.try_normalize() else { return };
    let (x, y) = normal.any_orthonormal_pair();
    let corners = [x + y, y - x, -x - y, x - y].map(|corner| center + corner * size);
    for i in 0..4 {
        pen.line(corners[i], corners[(i + 1) % 4]);
    }
    pen.line(corners[0], corners[2]);
    pen.line(corners[1], corners[3]);
    pen.line(center, center + normal * size * 0.5);
}

/// The edge of what a limit allows, with lines to it from the head.
fn limited(pen: &mut Pen, joint: &Joint, limit: &Limit, nodes: &Nodes, head: Vec3, length: f32) {
    let space = limit.space(nodes.parent_world(joint.node).1 * joint.rest, joint.axis);
    let at = |pitch: f32, yaw: f32| {
        let (sin, cos) = pitch.sin_cos();
        head + space * Vec3::new(yaw.sin(), yaw.cos() * cos, yaw.cos() * sin) * length
    };
    match *limit {
        Limit::Cone { angle, .. } => {
            let (sin, cos) = angle.clamp(0.0, PI).sin_cos();
            let round = |t: f32| {
                let (x, z) = (t * TAU).sin_cos();
                head + space * Vec3::new(x * sin, cos, z * sin) * length
            };
            pen.curve(24, round);
            (0..4).for_each(|i| pen.line(head, round(i as f32 / 4.0)));
        }
        Limit::Hinge { angle, .. } => {
            let angle = angle.clamp(0.0, PI);
            pen.curve(24, |t| at(angle * (2.0 * t - 1.0), 0.0));
            pen.line(head, at(-angle, 0.0));
            pen.line(head, at(angle, 0.0));
        }
        Limit::Spherical { pitch, yaw, .. } => {
            let (p, y) = (pitch.clamp(0.0, PI), yaw.clamp(0.0, FRAC_PI_2));
            for side in [-1.0, 1.0] {
                pen.curve(16, |t| at(p * (2.0 * t - 1.0), y * side));
                pen.curve(16, |t| at(p * side, y * (2.0 * t - 1.0)));
                pen.line(head, at(p * side, y));
                pen.line(head, at(p * side, -y));
            }
        }
    }
}
