//! Small movements that make a still avatar look alive.

use glam::{Vec2, Vec3};

use crate::{
    humanoid::{Bone, Humanoid},
    look_at::{Gaze, LookAt},
    motion::{Ease, Random, approach, smooth},
    node::Nodes,
};

/// Breathing, shifting weight from leg to leg, and small glances, on top of
/// whatever pose or animation is playing. Every amount can go to 0, and 1 is how
/// a calm person moves.
///
/// ```no_run
/// # use oxivrm::*;
/// # fn setup(avatar: &mut Vrm) {
/// avatar.life = Some(Life::new(7));
/// avatar.expressions.blinking = Some(Blinking::new(7));
/// # }
/// ```
///
/// The avatar only shifts its weight while the pose stands still on both feet,
/// and the feet do not move. The pose in [`Humanoid`] stays as it was set.
#[derive(Debug, Clone)]
pub struct Life {
    /// How much of everything there is. Changes come in slowly, so set this to 0
    /// to stop without a jump.
    pub strength: f32,
    /// Depth of the breaths.
    pub breathing: f32,
    /// Breaths per minute. About 14 at rest, 9 asleep and 30 after running.
    pub breaths_per_minute: f32,
    /// How far the body sways and shifts its weight.
    pub swaying: f32,
    /// How far the eyes wander. If [`LookAt::gaze`] has a target, they leave it
    /// only for moments.
    pub glancing: f32,
    random: Random,
    shown: f32,
    /// How far into a breath, from 0 to 1, and how deep and long this one is.
    breath: f32,
    depth: f32,
    length: f32,
    /// Seconds, for the slow drift.
    time: f32,
    /// How much the pose stands, and where its feet were.
    standing: f32,
    feet: Option<[Vec3; 2]>,
    /// The side that carries the weight as X, and a turn of the body as Y.
    weight: Ease,
    weight_goal: Vec3,
    weight_wait: f32,
    /// Yaw and pitch in degrees of the eyes, and of the head's part.
    eyes: Ease,
    head: Ease,
    look: Vec2,
    look_wait: f32,
    away: bool,
    blink: bool,
}

impl Default for Life {
    fn default() -> Self {
        Self::new(1)
    }
}

/// What the body does in one frame.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stir {
    /// Movement of the hips, relative to the avatar and as a part of their height.
    pub shift: Vec3,
    /// Turns as axis times angle, around the axes of the posed bone, or of
    /// the shoulder for arms. Parents come before children.
    pub turns: [(Bone, Vec3); 10],
}

impl Life {
    /// The same seed moves in the same way. Give avatars that stand together
    /// different ones.
    pub fn new(seed: u64) -> Self {
        let mut random = Random::new(seed ^ 0x6C69_6665);
        let (breath, time) = (random.between(0.0, 1.0), random.between(0.0, 100.0));
        let (weight_wait, look_wait) = (random.between(1.0, 5.0), random.between(0.5, 3.0));
        Self {
            strength: 1.0,
            breathing: 1.0,
            breaths_per_minute: 14.0,
            swaying: 1.0,
            glancing: 1.0,
            random,
            shown: 0.0,
            breath,
            depth: 1.0,
            length: 1.0,
            time,
            standing: 0.0,
            feet: None,
            weight: Ease::default(),
            weight_goal: Vec3::ZERO,
            weight_wait,
            eyes: Ease::default(),
            head: Ease::default(),
            look: Vec2::ZERO,
            look_wait,
            away: false,
            blink: false,
        }
    }

    /// Whether to blink now, as people do when they look somewhere else.
    pub(crate) fn blinks(&self) -> bool {
        self.blink
    }

    /// Returns the movement of the body, and yaw and pitch to add to the gaze.
    /// The nodes must be in the pose, with current world transforms.
    pub(crate) fn update(
        &mut self,
        nodes: &Nodes,
        humanoid: &Humanoid,
        look_at: Option<&LookAt>,
        dt: f32,
    ) -> (Stir, Vec2) {
        let amount = |value: f32| if value.is_finite() { value.clamp(0.0, 3.0) } else { 0.0 };
        self.shown = approach(self.shown, amount(self.strength), 1.2, dt);
        let (breathing, swaying) = (amount(self.breathing) * self.shown, amount(self.swaying) * self.shown);
        let glancing = amount(self.glancing) * self.shown;

        let breath = self.breathe(dt) * breathing;
        let (side, twist, drift) = self.sway(dt);
        let stands = f32::from(self.stands(nodes, humanoid, dt));
        self.standing = approach(self.standing, stands, 1.0, dt);
        let stand = smooth(self.standing) * swaying;
        let (eyes, head) = self.glance(look_at, glancing, dt);
        // The eyes or `Follow` do it all if the head is not ours to turn.
        let head = if humanoid.apply_pose { head } else { Vec2::ZERO };
        let focused = look_at.is_some_and(|look_at| look_at.gaze != Gaze::Free);
        // With a target, the gaze is measured from the turned head already.
        let glance = if focused { eyes } else { eyes - head };

        // Short legs far apart would have to bend a lot for the same tilt.
        let rest = |bone| humanoid.rest_position(bone).unwrap_or_default();
        let (hip, foot) = (rest(Bone::LeftUpperLeg), rest(Bone::LeftFoot));
        let tip = (0.12 * (hip.y - foot.y) / hip.x.abs().max(1e-4)).clamp(0.0, 1.0);

        let back = [Bone::Spine, Bone::Chest, Bone::UpperChest];
        let count = back.iter().filter(|bone| humanoid.node(**bone).is_some()).count().max(1) as f32;
        // In degrees: X leans forward, Y turns to the left, Z tips to the right.
        let hips = Vec3::new(0.0, 1.6 * twist, 1.8 * side * tip) * stand;
        let sway = Vec3::new(0.35 * drift.x, 0.3 * drift.y, 0.5 * drift.x) * swaying;
        let spine = Vec3::new(-2.0 * breath, 0.0, 0.0) + sway + hips * Vec3::new(1.0, -0.5, -1.35);
        // The head stays nearly level and keeps facing the same way.
        let neck = Vec3::new(1.6 * breath, 0.0, 0.0) - (hips + spine) * Vec3::new(0.0, 0.8, 0.8);
        let neck = neck + Vec3::new(head.y, head.x, 0.0);
        let (neck, head) = match humanoid.node(Bone::Neck) {
            Some(_) => (neck * 0.5, neck * 0.5),
            None => (Vec3::ZERO, neck),
        };
        // The shoulders rise, and the arms keep hanging down.
        let shoulder = Vec3::Z * 1.8 * breath;
        let arm = -shoulder - Vec3::X * spine.x * 0.5;
        let has_shoulder = |bone| f32::from(humanoid.node(bone).is_some());
        let (left, right) = (has_shoulder(Bone::LeftShoulder), has_shoulder(Bone::RightShoulder));
        let turns = [
            (Bone::Hips, hips),
            (back[0], spine / count),
            (back[1], spine / count),
            (back[2], spine / count),
            (Bone::Neck, neck),
            (Bone::Head, head),
            (Bone::LeftShoulder, shoulder),
            (Bone::LeftUpperArm, arm * left),
            (Bone::RightShoulder, -shoulder),
            (Bone::RightUpperArm, arm * Vec3::new(1.0, 1.0, -1.0) * right),
        ];
        // A little lower, as knees that lock and unlock would snap.
        let shift = Vec3::new(0.024 * side + 0.003 * drift.x, -0.006, 0.004 * drift.y) * stand;
        (Stir { shift, turns: turns.map(|(bone, turn)| (bone, turn * 1f32.to_radians())) }, glance)
    }

    /// How full the lungs are, from about 0 to 1.
    fn breathe(&mut self, dt: f32) -> f32 {
        let rate = self.breaths_per_minute;
        let rate = if rate.is_finite() { rate.clamp(0.0, 120.0) / 60.0 } else { 0.0 };
        self.breath += dt * rate / self.length;
        if self.breath >= 1.0 {
            // No two breaths are the same. The lungs are empty here, so nothing jumps.
            self.breath = self.breath.fract();
            self.depth = self.random.between(0.8, 1.2);
            self.length = self.random.between(0.88, 1.14);
        }
        let fill = if self.breath < 0.4 { self.breath / 0.4 } else { 1.0 - (self.breath - 0.4) / 0.5 };
        smooth(fill) * self.depth
    }

    /// The side with the weight, a turn of the body, and a slow drift, each
    /// from about -1 to 1.
    fn sway(&mut self, dt: f32) -> (f32, f32, Vec2) {
        self.weight_wait -= dt;
        if self.weight_wait <= 0.0 {
            self.weight_wait = self.random.between(5.0, 13.0);
            // Mostly to the other side, and sometimes to the middle.
            let side = if self.weight_goal.x > 0.0 { -1.0 } else { 1.0 };
            let middle = self.weight_goal.x != 0.0 && self.random.between(0.0, 1.0) < 0.25;
            let far = if middle { 0.0 } else { self.random.between(0.6, 1.0) };
            self.weight_goal = Vec3::new(side * far, self.random.between(-1.0, 1.0), 0.0);
        }
        let weight = self.weight.toward(self.weight_goal, 2.2, dt);
        // Repeats after 2000 seconds, as whole turns of every wave fit into that.
        self.time = (self.time + dt) % 2000.0;
        let wave = |turns: f32, start: f32| {
            ((self.time * turns / 2000.0).fract() * std::f32::consts::TAU + start).sin()
        };
        let drift = Vec2::new(
            0.6 * wave(253.0, 0.0) + 0.4 * wave(419.0, 1.0),
            0.6 * wave(211.0, 2.0) + 0.4 * wave(367.0, 3.0),
        );
        (weight.x, weight.y, drift)
    }

    /// Whether the pose stands on both feet and does not walk.
    fn stands(&mut self, nodes: &Nodes, humanoid: &Humanoid, dt: f32) -> bool {
        let into_body = nodes.root().inverse();
        let turned = nodes.placement.rotation.inverse() * humanoid.world_rotation(Bone::Hips, nodes);
        let place = |bone| {
            let node = humanoid.node(bone)?;
            // `root` holds the half turn of old avatars, so only lengths and
            // heights are used.
            Some((into_body.transform_point3(nodes.position(node)), humanoid.rest_position(bone)?))
        };
        let (Some(hips), Some(left), Some(right)) =
            (place(Bone::Hips), place(Bone::LeftFoot), place(Bone::RightFoot))
        else {
            return false;
        };
        let size = hips.1.y.abs().max(1e-3);
        let feet = [left.0, right.0];
        let before = self.feet.replace(feet).unwrap_or(feet);
        let slow = |i: usize| feet[i].distance(before[i]) <= 0.12 * size * dt;
        let low = |(now, rest): (Vec3, Vec3)| (now.y - rest.y).abs() < 0.05 * size;
        hips.0.y > 0.85 * size
            && (turned * Vec3::Y).y > 0.9
            && low(left)
            && low(right)
            && (dt <= 0.0 || slow(0) && slow(1))
    }

    /// Yaw and pitch in degrees of the eyes, and of the head's part of it.
    fn glance(&mut self, look_at: Option<&LookAt>, glancing: f32, dt: f32) -> (Vec2, Vec2) {
        let focused = look_at.is_some_and(|look_at| look_at.gaze != Gaze::Free);
        let free = 1.0 - look_at.map_or(0.0, |look_at| look_at.animated().clamp(0.0, 1.0));
        self.look_wait -= dt;
        self.blink = false;
        if self.look_wait <= 0.0 {
            let before = self.look;
            let random = &mut self.random;
            // Tiny jumps around a point, and now and then a look at something else.
            self.away = !self.away && random.between(0.0, 1.0) < if focused { 0.12 } else { 0.55 };
            let reach = match (self.away, focused) {
                (true, true) => Vec2::new(14.0, 7.0),
                (true, false) => Vec2::new(26.0, 9.0),
                (false, _) => Vec2::new(1.4, 0.9),
            };
            let side = if random.between(0.0, 1.0) < 0.5 { -1.0 } else { 1.0 };
            let part = if self.away { random.between(0.4, 1.0) } else { random.between(0.0, 1.0) };
            self.look = reach * Vec2::new(side * part, random.between(-0.6, 1.0));
            self.look_wait = match (self.away, focused) {
                (true, true) => random.between(0.4, 1.0),
                (true, false) => random.between(0.8, 2.8),
                (false, _) => random.between(0.5, 2.2),
            };
            self.blink = glancing > 0.3 && free > 0.5 && (self.look - before).length() > 14.0;
        }
        let look = self.look * glancing * free;
        let eyes = self.eyes.toward(look.extend(0.0), 0.1, dt).truncate();
        // The head joins for wider looks, unless `Follow` already turns it.
        let follows = look_at.is_some_and(|look_at| look_at.follow.is_some());
        let share = if follows || !self.away { 0.0 } else { 0.35 };
        let head = self.head.toward((look * share).extend(0.0), 0.8, dt).truncate();
        (eyes, head)
    }
}
