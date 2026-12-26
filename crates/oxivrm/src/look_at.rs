//! Eye gaze.

use glam::{EulerRot, Quat, Vec2, Vec3};

use crate::{
    expression::Expressions,
    humanoid::{Bone, Humanoid},
    motion::{decay, rate},
    node::Nodes,
};

/// Turns a gaze angle into an eye angle or an expression weight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeMap {
    /// Gaze angle in degrees at which the output stops growing.
    pub input_max: f32,
    /// Output at that angle: degrees for bones, weight for expressions.
    pub output_scale: f32,
}

impl RangeMap {
    fn map(&self, degrees: f32) -> f32 {
        self.output_scale * (degrees.abs() / self.input_max.max(0.001)).min(1.0)
    }
}

/// How the avatar's eyes move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookAtKind {
    /// The eye bones turn.
    Bone,
    /// The `lookUp`, `lookDown`, `lookLeft` and `lookRight` expressions play.
    Expression,
}

/// What the avatar looks at.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Gaze {
    /// Nothing in particular. An animation may move the eyes, and otherwise the
    /// library leaves them alone.
    #[default]
    Free,
    /// A point in the world.
    Point(Vec3),
    /// A direction relative to the head, in degrees.
    Angles {
        /// Positive looks to the avatar's left.
        yaw: f32,
        /// Positive looks down.
        pitch: f32,
    },
}

/// Lets the eyes lead and the head follow, instead of only turning the eyes at
/// once. Angles are in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Follow {
    /// The head stays still while the target is within this angle.
    pub eyes_only: f32,
    /// How far the head turns to each side.
    pub head_yaw: f32,
    /// How far the head turns up and down.
    pub head_pitch: f32,
    /// Seconds the eyes take to reach a new target.
    pub eye_seconds: f32,
    /// Seconds the head takes.
    pub head_seconds: f32,
    /// Looks ahead again when the target is further to the side than this, and
    /// back at it once it is 15 degrees nearer.
    pub give_up: f32,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            eyes_only: 12.0,
            head_yaw: 55.0,
            head_pitch: 30.0,
            eye_seconds: 0.12,
            head_seconds: 0.7,
            give_up: 110.0,
        }
    }
}

/// What the gaze remembers between frames. Angles are yaw and pitch in degrees.
#[derive(Debug, Clone, Default)]
pub(crate) struct State {
    active: bool,
    /// From animations, and how strongly.
    animated: (Vec2, f32),
    gaze: Turning,
    head: Turning,
    gave_up: bool,
    /// Where the eyes look, after the head took its share.
    eyes: Vec2,
}

#[derive(Debug, Clone, Copy, Default)]
struct Turning {
    angles: Vec2,
    speed: Vec2,
}

impl Turning {
    fn toward(&mut self, goal: Vec2, seconds: f32, dt: f32) {
        let (mut way, mut speed) = ((self.angles - goal).extend(0.0), self.speed.extend(0.0));
        decay(&mut way, &mut speed, rate(seconds), dt);
        (self.angles, self.speed) = (goal + way.truncate(), speed.truncate());
    }
}

/// Gaze settings and target.
#[derive(Debug, Clone)]
pub struct LookAt {
    /// What to look at.
    pub gaze: Gaze,
    /// How much `gaze` counts when an animation also moves the eyes: 1 follows
    /// only `gaze`, 0 only the animation.
    pub strength: f32,
    /// Moves eyes and head smoothly if set. Off by default, which turns only the
    /// eyes, exactly and at once.
    pub follow: Option<Follow>,
    /// How the eyes move.
    pub kind: LookAtKind,
    /// The point between the eyes, relative to the head bone.
    pub offset_from_head: Vec3,
    /// Limits for an eye turning toward the nose.
    pub inner: RangeMap,
    /// Limits for an eye turning away from the nose, and for expressions.
    pub outer: RangeMap,
    /// Limits for looking down.
    pub down: RangeMap,
    /// Limits for looking up.
    pub up: RangeMap,
    pub(crate) head_rest: Quat,
    pub(crate) state: State,
}

impl LookAt {
    /// Yaw and pitch in degrees from the head to a point in the world.
    pub fn angles_to(&self, point: Vec3, nodes: &Nodes, humanoid: &Humanoid) -> (f32, f32) {
        let Some(head) = humanoid.node(Bone::Head) else { return (0.0, 0.0) };
        let eyes = nodes[head].world().transform_point3(self.offset_from_head);
        let way = self.head_rest * nodes[head].world_rotation().inverse() * (point - eyes);
        let angles = angles_of(way);
        (angles.x, angles.y)
    }

    /// Takes the gaze of animations: yaw, pitch, and how strongly it is meant.
    pub(crate) fn animate(&mut self, (yaw, pitch): (f32, f32), weight: f32) {
        self.state.animated = (Vec2::new(yaw, pitch), weight);
    }

    /// Whether there is anything to do in this frame.
    pub(crate) fn is_active(&self) -> bool {
        self.gaze != Gaze::Free || self.state.animated.1 > 0.0 || self.state.active
    }

    /// Where the eyes look relative to the head: yaw and pitch in degrees.
    pub(crate) fn eyes(&self) -> Vec2 {
        self.state.eyes
    }

    /// How strongly an animation moves the eyes.
    #[cfg(feature = "limbs")]
    pub(crate) fn animated(&self) -> f32 {
        self.state.animated.1
    }

    /// `glance` is added to the gaze: yaw and pitch in degrees.
    pub(crate) fn update(
        &mut self,
        nodes: &mut Nodes,
        humanoid: &mut Humanoid,
        faces: &mut Expressions,
        glance: Option<Vec2>,
        dt: f32,
    ) {
        let (animated, weight) = self.state.animated;
        // The head has only been posed so far, so this is measured before it follows.
        let wanted = match self.gaze {
            Gaze::Point(point) => Some(Vec2::from(self.angles_to(point, nodes, humanoid))),
            Gaze::Angles { yaw, pitch } => Some(Vec2::new(yaw, pitch)),
            Gaze::Free => None,
        };
        let goal = match wanted {
            Some(wanted) => {
                (animated * weight).lerp(wanted, 1.0 - weight * (1.0 - self.strength.clamp(0.0, 1.0)))
            }
            None => animated * weight,
        } + glance.unwrap_or_default();
        let idle = wanted.is_none() && weight <= 0.0 && glance.is_none();
        let angles = match self.follow {
            Some(follow) => self.follow(follow, goal, nodes, humanoid, dt),
            None => {
                let turning = Turning { angles: goal, speed: Vec2::ZERO };
                (self.state.gaze, self.state.head) = (turning, Turning::default());
                goal
            }
        };
        // Bring the eyes back to the middle, then keep out of the way.
        let still = |t: Turning| t.angles.length() < 0.05 && t.speed.length() < 0.05;
        self.state.active = !(idle && still(self.state.gaze) && still(self.state.head));
        if !self.state.active {
            (self.state.gaze, self.state.head) = Default::default();
        }
        self.state.eyes = if self.state.active { angles } else { Vec2::ZERO };
        self.turn_eyes(self.state.eyes, nodes, humanoid, faces);
    }

    /// Turns the head part of the way and returns what is left for the eyes.
    fn follow(
        &mut self,
        follow: Follow,
        goal: Vec2,
        nodes: &mut Nodes,
        humanoid: &mut Humanoid,
        dt: f32,
    ) -> Vec2 {
        let state = &mut self.state;
        let limit = if state.gave_up { follow.give_up - 15.0 } else { follow.give_up };
        state.gave_up = goal.x.abs() > limit;
        let goal = if state.gave_up { Vec2::ZERO } else { goal };
        let most = Vec2::new(follow.head_yaw, follow.head_pitch).max(Vec2::ZERO);
        let beyond = (goal.abs() - Vec2::splat(follow.eyes_only)).clamp(Vec2::ZERO, most);
        state.gaze.toward(goal, follow.eye_seconds, dt);
        state.head.toward(beyond * goal.signum(), follow.head_seconds, dt);
        // The app poses the bones itself, so the head is not ours to turn.
        if !humanoid.apply_pose {
            return state.gaze.angles;
        }
        let turn = rotation(state.head.angles);
        let neck = humanoid.node(Bone::Neck).is_some();
        let share = if neck { Quat::IDENTITY.slerp(turn, 0.5) } else { turn };
        let head = humanoid.rotation(Bone::Head);
        // `head * share` turns the head around its own axes. The neck does its
        // half in front of the head's pose, turned so that both halves add up.
        for (bone, extra) in [(Bone::Neck, head * share * head.inverse()), (Bone::Head, share)] {
            if bone == Bone::Head || neck {
                // Only the nodes turn. The pose stays as it was set.
                let pose = humanoid.rotation(bone);
                humanoid.set_rotation(bone, pose * extra);
                humanoid.apply_bone(bone, nodes);
                humanoid.set_rotation(bone, pose);
            }
        }
        angles_of(turn.inverse() * rotation(state.gaze.angles) * Vec3::Z)
    }

    fn turn_eyes(&self, angles: Vec2, nodes: &mut Nodes, humanoid: &mut Humanoid, faces: &mut Expressions) {
        let Vec2 { x: yaw, y: pitch } = angles;
        let vertical = if pitch > 0.0 { self.down } else { self.up }.map(pitch);
        match self.kind {
            LookAtKind::Bone => {
                let (left, right) = match yaw > 0.0 {
                    true => (self.outer, self.inner),
                    false => (self.inner, self.outer),
                };
                for (bone, map) in [(Bone::LeftEye, left), (Bone::RightEye, right)] {
                    let eye = Vec2::new(map.map(yaw).copysign(yaw), vertical.copysign(pitch));
                    humanoid.set_rotation(bone, rotation(eye));
                    humanoid.apply_bone(bone, nodes);
                }
            }
            LookAtKind::Expression => {
                let side = self.outer.map(yaw);
                let (left, right) = if yaw > 0.0 { (side, 0.0) } else { (0.0, side) };
                let (up, down) = if pitch > 0.0 { (0.0, vertical) } else { (vertical, 0.0) };
                faces.look(self.state.active.then_some([up, down, left, right]));
            }
        }
    }
}

fn rotation(angles: Vec2) -> Quat {
    Quat::from_euler(EulerRot::YXZ, angles.x.to_radians(), angles.y.to_radians(), 0.0)
}

/// Yaw and pitch in degrees of a direction, where +Z is straight ahead.
fn angles_of(way: Vec3) -> Vec2 {
    if !way.is_finite() || way.length_squared() < 1e-12 {
        return Vec2::ZERO;
    }
    Vec2::new(way.x.atan2(way.z).to_degrees(), (-way.y).atan2(way.x.hypot(way.z)).to_degrees())
}
