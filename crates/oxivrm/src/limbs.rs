//! Feet that stay where they stand, and hands that reach for things.

use glam::{Mat3, Quat, Vec2, Vec3};

use crate::{
    humanoid::{Bone, Humanoid},
    life::Stir,
    motion::{approach, decay, per_second, rate, smooth},
    node::{Nodes, normalized},
};

/// A hand or a foot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub enum Limb {
    LeftHand,
    RightHand,
    LeftFoot,
    RightFoot,
}

impl Limb {
    const HANDS: [Self; 2] = [Self::LeftHand, Self::RightHand];
    const FEET: [Self; 2] = [Self::LeftFoot, Self::RightFoot];

    fn is_foot(self) -> bool {
        matches!(self, Self::LeftFoot | Self::RightFoot)
    }

    /// 1 on the avatar's left, which is +X.
    fn side(self) -> f32 {
        if matches!(self, Self::LeftHand | Self::LeftFoot) { 1.0 } else { -1.0 }
    }

    /// The upper and lower bone, and the hand or foot.
    fn bones(self) -> [Bone; 3] {
        match self {
            Self::LeftHand => [Bone::LeftUpperArm, Bone::LeftLowerArm, Bone::LeftHand],
            Self::RightHand => [Bone::RightUpperArm, Bone::RightLowerArm, Bone::RightHand],
            Self::LeftFoot => [Bone::LeftUpperLeg, Bone::LeftLowerLeg, Bone::LeftFoot],
            Self::RightFoot => [Bone::RightUpperLeg, Bone::RightLowerLeg, Bone::RightFoot],
        }
    }

    fn toes(self) -> Bone {
        if self.side() > 0.0 { Bone::LeftToes } else { Bone::RightToes }
    }
}

/// The part of a hand or foot that goes to the goal. Its place is worked out
/// from the avatar's own proportions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Touch {
    /// The wrist or ankle.
    Joint,
    /// The palm, or the middle of the sole.
    #[default]
    Palm,
    /// The tip of the index finger, or the toes. On a hand that is longer than the
    /// forearm, it is a point further back.
    Tip,
}

/// Where a hand or foot should go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Goal {
    /// The point to touch, in the world.
    pub position: Vec3,
    /// The hand's rotation in the world, if it matters. The identity is how the
    /// hand is held in the T-pose of an avatar that faces +Z: palm down, with the
    /// fingers pointing away from the body.
    pub rotation: Option<Quat>,
    /// What touches it.
    pub touch: Touch,
    /// A point in the world that the elbow or knee should lean toward.
    pub bend_toward: Option<Vec3>,
}

impl Goal {
    /// Touches a point with the palm or sole, turned however it comes.
    pub fn at(position: Vec3) -> Self {
        Self { position, rotation: None, touch: Touch::Palm, bend_toward: None }
    }

    /// Lays the palm or sole flat on a surface, such as a table, a wall or a knee,
    /// with the fingers or toes pointing along `fingers`. `normal` points away from
    /// the surface.
    pub fn on(limb: Limb, position: Vec3, normal: Vec3, fingers: Vec3) -> Self {
        let up = normal.normalize_or(Vec3::Y);
        let along = fingers.reject_from_normalized(up).normalize_or(up.any_orthonormal_vector());
        // The direction of +Z, which is ahead for toes and the thumb's side for fingers.
        let ahead = if limb.is_foot() { along } else { (along * limb.side()).cross(up) };
        let rotation = Quat::from_mat3(&Mat3::from_cols(up.cross(ahead), up, ahead));
        Self { rotation: Some(rotation), ..Self::at(position) }
    }
}

/// The ground under a foot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ground {
    /// A point on it, in the world.
    pub point: Vec3,
    /// The direction away from it.
    pub normal: Vec3,
}

/// Keeps the feet from sliding and puts them on uneven ground. Distances are
/// parts of the height of the avatar's hips, so they fit every size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Feet {
    /// How far a standing foot may be from where the animation wants it before
    /// it takes a step.
    pub slack: f32,
    /// Seconds a step takes.
    pub step: f32,
    /// How far the body may sink so that both feet reach the ground. Set it to 0
    /// when the avatar sits, and feet that do not reach the floor will dangle.
    pub sink: f32,
}

impl Default for Feet {
    fn default() -> Self {
        Self { slack: 0.16, step: 0.3, sink: 0.35 }
    }
}

/// Moves hands and feet to where they should be, on top of the pose.
///
/// ```no_run
/// # use oxivrm::*; use oxivrm::glam::Vec3;
/// # fn frame(avatar: &mut Vrm, cup: Vec3) {
/// avatar.limbs.feet = Some(Feet::default());
/// avatar.limbs.reach(Limb::RightHand, Goal::at(cup), 0.5);
/// // Each frame, if the cup moves:
/// avatar.limbs.follow(Limb::RightHand, Goal::at(cup));
/// avatar.update(1.0 / 60.0);
/// # }
/// ```
///
/// The pose in [`Humanoid`] stays as it was set. Only the nodes move, so turning
/// [`Humanoid::apply_pose`] off also turns this off.
#[derive(Debug, Clone)]
pub struct Limbs {
    /// Plants the feet if set. Off by default.
    pub feet: Option<Feet>,
    /// How far the back bends, in degrees, for what the arms alone do not reach.
    pub lean: f32,
    /// Moves the body, in meters in the world, while planted feet and reaching
    /// hands stay in place. Use it to put the hips on a seat.
    pub shift: Vec3,
    reaches: [Reach; 4],
    steps: [Step; 2],
    /// Whether the feet were planted in the last frame. `None` before the first.
    planted: Option<bool>,
    /// How far the body was raised for the ground, and what is left to smooth
    /// after the planting was switched on or off.
    raised: f32,
    raise: Rest,
    /// The same for the bend of the back, as a turn relative to the placement.
    leaned: Vec3,
    leaning: Rest,
    /// The time that both have to settle, and what is left of it.
    settle: f32,
    settling: f32,
}

impl Default for Limbs {
    fn default() -> Self {
        Self {
            feet: None,
            lean: 30.0,
            shift: Vec3::ZERO,
            reaches: Default::default(),
            steps: Default::default(),
            planted: None,
            raised: 0.0,
            raise: Rest::default(),
            leaned: Vec3::ZERO,
            leaning: Rest::default(),
            settle: 0.0,
            settling: 0.0,
        }
    }
}

/// Position and rotation of a hand or foot in the world. The rotation is that of
/// the normalized skeleton.
#[derive(Debug, Clone, Copy, Default)]
struct Place {
    position: Vec3,
    rotation: Quat,
}

/// A distance that shrinks to nothing.
#[derive(Debug, Clone, Copy, Default)]
struct Rest {
    way: Vec3,
    speed: Vec3,
}

impl Rest {
    fn decay(&mut self, seconds: f32, dt: f32) -> Vec3 {
        decay(&mut self.way, &mut self.speed, rate(seconds), dt);
        self.way
    }
}

#[derive(Debug, Clone, Default)]
struct Reach {
    goal: Option<Goal>,
    seconds: f32,
    /// The next frame starts moving from what is shown.
    start: bool,
    /// Seconds until the way that is left counts as nothing.
    moving: f32,
    way: Rest,
    turn: Rest,
    /// How much `bend_toward` counts.
    bend: f32,
    bend_toward: Vec3,
    /// The last two frames, relative to the avatar's placement.
    shown: Option<Place>,
    before: Option<Place>,
    last_dt: f32,
    distance: f32,
}

/// What a foot remembers about standing and stepping.
#[derive(Debug, Clone, Default)]
struct Step {
    /// Where the foot stands, as position and heading.
    standing: Option<(Vec3, f32)>,
    /// What is left of the way back to the animation: X and Y on the ground,
    /// and Z the heading.
    way: Rest,
    /// Seconds into a step, and how high it goes.
    stepping: Option<(f32, f32)>,
    /// Height of the ground, as X.
    height: Rest,
    ground: Option<f32>,
    normal: Vec3,
    /// Position and heading in the animation in the last frame, and the position
    /// relative to the placement.
    last: Option<(Vec3, f32, Vec3)>,
}

/// The nodes of one arm or leg.
#[derive(Clone, Copy)]
struct Chain {
    limb: Limb,
    nodes: [usize; 3],
    points: [Vec3; 3],
}

impl Chain {
    fn new(limb: Limb, nodes: &Nodes, humanoid: &Humanoid) -> Option<Self> {
        let [Some(a), Some(b), Some(c)] = limb.bones().map(|bone| humanoid.node(bone)) else { return None };
        let nested = nodes.is_ancestor(a, b) && nodes.is_ancestor(b, c);
        let chain = Self { limb, nodes: [a, b, c], points: [a, b, c].map(|n| nodes.position(n)) };
        let sound = chain.points.iter().all(|p| p.is_finite()) && chain.lengths().min_element() > 1e-5;
        (nested && sound).then_some(chain)
    }

    fn lengths(&self) -> Vec2 {
        let [a, b, c] = self.points;
        Vec2::new(a.distance(b), b.distance(c))
    }

    /// The distance the limb bridges when it is straight. What the pose already
    /// bridges is always allowed, so that starting to reach changes nothing.
    fn length(&self) -> f32 {
        (self.lengths().element_sum() * 0.998).max(self.points[0].distance(self.points[2]))
    }

    fn end(&self, nodes: &Nodes, humanoid: &Humanoid) -> Place {
        let bone = self.limb.bones()[2];
        Place { position: self.points[2], rotation: humanoid.world_rotation(bone, nodes) }
    }
}

/// The turns that bring a limb to a point.
struct Bent {
    upper: Quat,
    lower: Quat,
    along_lower: Vec3,
}

/// Works out how to bend a limb so that its end comes to `to`. `body` is the
/// rotation of the hips or chest.
fn bend(chain: &Chain, to: Vec3, body: Quat, upper: Quat, toward: Vec3, toward_weight: f32) -> Bent {
    let [a, b, c] = chain.points;
    let lengths = chain.lengths();
    let foot = chain.limb.is_foot();
    let along = (c - a).normalize_or(b - a).normalize();
    let new_along = (to - a).normalize_or(along);

    // The side the elbow or knee is on. On a straight limb it is where it would
    // go if it bent: elbows go back and knees go forward.
    let natural = upper * if foot { Vec3::Z } else { Vec3::NEG_Z };
    let side = (b - a).reject_from_normalized(along) + natural * lengths.element_sum() * 0.002;
    let side = side.reject_from_normalized(along).normalize_or(along.any_orthonormal_vector());

    // It comes along as the limb swings. But after a wide swing, or with a hand on
    // the other side of the body, that would leave the elbow in an odd place, so
    // there it goes where elbows usually are.
    let mut new_side = Quat::from_rotation_arc(along, new_along) * side;
    let mut weight = smooth((along.angle_between(new_along).to_degrees() - 50.0) / 90.0);
    let usual = if foot {
        Vec3::Z
    } else {
        let left = chain.limb.side();
        let across = smooth((body.inverse() * new_along).x * -left * 1.6);
        weight = weight.max(across);
        Vec3::new(left * (0.6 + 0.4 * across), -1.0, -0.4 * (1.0 - across))
    };
    let usual = body * usual;
    let turn_side = |side: Vec3, goal: Vec3, weight: f32| {
        // Little of the goal is left when the limb points at it.
        let goal = goal.reject_from_normalized(new_along);
        let angle = side.cross(goal).dot(new_along).atan2(side.dot(goal));
        let clear = (goal.length() * 4.0).min(1.0);
        Quat::from_axis_angle(new_along, angle * weight * clear) * side
    };
    new_side = turn_side(new_side, usual, weight);
    if toward_weight > 0.0 {
        new_side = turn_side(new_side, (toward - a).normalize_or_zero(), toward_weight);
    }

    let least = (lengths.x - lengths.y).abs() * 1.001 + 1e-6;
    let distance = to.distance(a).max(least).min(chain.length().max(least));
    let forward = (lengths.x.powi(2) + distance.powi(2) - lengths.y.powi(2)) / (2.0 * distance);
    let out = (lengths.x.powi(2) - forward.powi(2)).max(0.0).sqrt();
    let knee = new_along * forward + new_side * out;
    let end = new_along * distance;
    let (axis, new_axis) = (along.cross(side), new_along.cross(new_side));
    Bent {
        upper: turn(b - a, axis, knee, new_axis),
        lower: turn(c - b, axis, end - knee, new_axis),
        along_lower: (end - knee).normalize_or(new_along),
    }
}

/// The rotation that takes one direction to another, and an axis across it to
/// another axis.
fn turn(from: Vec3, axis: Vec3, to: Vec3, new_axis: Vec3) -> Quat {
    let frame = |x: Vec3, z: Vec3| {
        let x = x.normalize();
        let z = z.reject_from_normalized(x).normalize_or(x.any_orthonormal_vector());
        Quat::from_mat3(&Mat3::from_cols(x, z.cross(x), z))
    };
    frame(to, new_axis) * frame(from, axis).inverse()
}

fn rotation_vector(q: Quat) -> Vec3 {
    (if q.w < 0.0 { -q } else { q }).to_scaled_axis()
}

/// The shorter way round, in radians.
fn wrapped(angle: f32) -> f32 {
    angle - std::f32::consts::TAU * (angle / std::f32::consts::TAU).round()
}

impl Limbs {
    /// Sends a hand or foot to a goal, arriving in about `seconds`. It starts
    /// from where it is and how it moves, so goals can change at any time. A goal
    /// that is out of reach is reached for as far as possible.
    pub fn reach(&mut self, limb: Limb, goal: Goal, seconds: f32) {
        self.begin(limb, Some(goal), seconds);
    }

    /// Moves the goal of a limb that is already reaching, without starting over.
    /// Call it each frame for something that moves, and the hand stays on it.
    /// Does nothing if the limb is not reaching.
    pub fn follow(&mut self, limb: Limb, goal: Goal) {
        if let Some(old) = &mut self.reaches[limb as usize].goal {
            if goal.position.is_finite() {
                *old = goal;
            }
        }
    }

    /// Gives a hand or foot back to the pose over about `seconds`.
    pub fn release(&mut self, limb: Limb, seconds: f32) {
        if self.reaches[limb as usize].goal.is_some() {
            self.begin(limb, None, seconds);
        }
    }

    fn begin(&mut self, limb: Limb, goal: Option<Goal>, seconds: f32) {
        if goal.is_none_or(|goal| goal.position.is_finite()) {
            let reach = &mut self.reaches[limb as usize];
            (reach.goal, reach.seconds, reach.start) = (goal, seconds.max(0.0), true);
        }
    }

    /// Meters between a limb and its goal in the last [`crate::Vrm::update`], or
    /// `None` if it has no goal. Close to 0 means that it has arrived.
    pub fn distance(&self, limb: Limb) -> Option<f32> {
        let reach = &self.reaches[limb as usize];
        reach.goal.map(|_| if reach.start { f32::INFINITY } else { reach.distance })
    }

    /// Whether a foot stands still on the ground. Always `false` for hands, and
    /// while [`Limbs::feet`] is off.
    pub fn is_standing(&self, limb: Limb) -> bool {
        self.feet.is_some() && limb.is_foot() && self.steps[limb as usize - 2].standing.is_some()
    }

    /// Forgets where the feet stood and how the hands moved. Goals stay.
    pub(crate) fn reset(&mut self) {
        let (feet, lean, shift) = (self.feet, self.lean, self.shift);
        let reaches = std::mem::take(&mut self.reaches);
        *self = Self { feet, lean, shift, reaches, ..Self::default() };
        for reach in &mut self.reaches {
            let (goal, start) = (reach.goal, reach.goal.is_some());
            *reach = Reach { goal, start, ..Reach::default() };
        }
    }

    /// Lets the feet take the height and slope of the next ground at once.
    pub(crate) fn forget_ground(&mut self) {
        self.steps.iter_mut().for_each(|step| step.ground = None);
    }

    fn is_active(&self) -> bool {
        self.feet.is_some()
            || self.planted == Some(true)
            || self.settling > 0.0
            || self.shift != Vec3::ZERO
            || self.reaches.iter().any(Reach::is_active)
    }

    /// `stir` is what the body does on its own. The feet stay where they are
    /// meanwhile, planted or not. The nodes must have been posed. Their world transforms are current
    /// afterwards, except for what hangs from the hands and feet, or if there was
    /// nothing to do.
    pub(crate) fn update(
        &mut self,
        nodes: &mut Nodes,
        humanoid: &Humanoid,
        dt: f32,
        ground: &dyn Fn(Vec3) -> Option<Ground>,
        stir: Option<&Stir>,
    ) {
        let Some(hips) = humanoid.node(Bone::Hips).filter(|_| self.is_active() || stir.is_some()) else {
            self.planted = Some(false);
            self.reaches.iter_mut().for_each(|reach| (reach.shown, reach.before) = (None, None));
            return;
        };
        nodes.update_all();
        self.settling = (self.settling - dt).max(0.0);
        let switched =
            self.planted.replace(self.feet.is_some()).is_some_and(|was| was != self.feet.is_some());
        if switched {
            let seconds = self.feet.unwrap_or_default().step;
            self.settle_for(seconds);
            for foot in Limb::FEET {
                let reach = &mut self.reaches[foot as usize];
                if reach.goal.is_none() {
                    (reach.seconds, reach.start) = (seconds, true);
                }
            }
        }

        let mut stand = [None; 2];
        let mut raise = 0.0;
        if let Some(feet) = self.feet {
            raise = f32::INFINITY;
            for i in 0..2 {
                let Some(chain) = Chain::new(Limb::FEET[i], nodes, humanoid) else { continue };
                let other_steps = self.steps[1 - i].stepping.is_some();
                stand[i] = Some(self.steps[i].update(feet, &chain, nodes, humanoid, dt, other_steps, ground));
                raise = raise.min(self.steps[i].height.way.x);
            }
            raise = if raise.is_finite() { raise } else { 0.0 };
        } else {
            self.steps = Default::default();
            if stir.is_some() {
                stand = Limb::FEET.map(|foot| Some(Chain::new(foot, nodes, humanoid)?.end(nodes, humanoid)));
            }
        }

        // The body goes first, as every limb hangs from it.
        let up = nodes.placement.rotation * Vec3::Y;
        let shift = if self.shift.is_finite() { self.shift } else { Vec3::ZERO };
        move_node(nodes, hips, shift + up * raise);
        if let Some(stir) = stir {
            let size = hips_height(nodes, humanoid);
            move_node(nodes, hips, nodes.placement.rotation * stir.shift * size);
            for (bone, turn) in stir.turns {
                if let Some(node) = humanoid.node(bone).filter(|_| turn != Vec3::ZERO) {
                    // The bones above may have turned just now.
                    if nodes.is_ancestor(hips, node) {
                        update_down(nodes, hips, node);
                    }
                    // Arms turn around the axes of the shoulder, as they may hang or point
                    // anywhere. The others turn around their own.
                    let arm = matches!(bone, Bone::LeftUpperArm | Bone::RightUpperArm);
                    let axes = bone.parent().filter(|_| arm).unwrap_or(bone);
                    let axes = humanoid.world_rotation(axes, nodes);
                    turn_node(nodes, node, Quat::from_scaled_axis(axes * turn), node);
                }
            }
            nodes.update_all();
        }
        let mut sink = 0.0f32;
        // A small movement of the body needs little, also where the feet are not planted.
        let most = self.feet.map(|feet| feet.sink.max(0.0)).or(stir.map(|_| 0.03));
        if let Some(most) = most {
            for (limb, place) in Limb::FEET.into_iter().zip(stand) {
                let goal = self.reaches[limb as usize].goal.is_some();
                if let (Some(place), Some(chain), false) = (place, Chain::new(limb, nodes, humanoid), goal) {
                    sink = sink.max(sink_to_reach(&chain, place.position, up));
                }
            }
            sink = sink.min(most * hips_height(nodes, humanoid));
        }
        if switched {
            self.raise = Rest { way: Vec3::X * (self.raised - (raise - sink)), speed: Vec3::ZERO };
        }
        let left = if self.settling > 0.0 { self.raise.decay(self.settle, dt).x } else { 0.0 };
        self.raised = raise - sink + left;
        move_node(nodes, hips, up * (left - sink));

        for (foot, stand) in Limb::FEET.into_iter().zip(stand) {
            self.reaches[foot as usize].update(foot, stand, None, nodes, humanoid, dt);
        }

        // The back bends for both hands together, before the arms move.
        let mut points = [None; 2];
        let mut changed = None;
        for hand in Limb::HANDS {
            let reach = &mut self.reaches[hand as usize];
            if reach.start {
                changed = Some(reach.seconds.max(changed.unwrap_or(0.0)));
            }
            if let (Some(goal), Some(chain)) = (reach.goal, Chain::new(hand, nodes, humanoid)) {
                let touch = touch_point(&chain, goal.touch, nodes, humanoid);
                let point = reach.advance(goal.position, touch, &chain, nodes, humanoid, dt);
                points[hand as usize] = Some((point, touch, goal.rotation));
            }
        }
        self.lean_toward(points, changed, nodes, humanoid, dt);
        for hand in Limb::HANDS {
            let point = points[hand as usize].map(|(point, ..)| point);
            self.reaches[hand as usize].update(hand, None, point, nodes, humanoid, dt);
        }
    }

    fn settle_for(&mut self, seconds: f32) {
        self.settle = seconds.max(1e-3);
        self.settling = self.settle * 2.0;
    }

    /// Bends the back so that the arms reach their points. `changed` is how long
    /// the hands take, if one of them just got or lost its goal.
    fn lean_toward(
        &mut self,
        points: [Option<(Vec3, Vec3, Option<Quat>)>; 2],
        changed: Option<f32>,
        nodes: &mut Nodes,
        humanoid: &Humanoid,
        dt: f32,
    ) {
        let back = [Bone::Spine, Bone::Chest, Bone::UpperChest].map(|bone| humanoid.node(bone));
        let count = back.iter().flatten().count().max(1) as f32;
        // Always from the pose, as turns added one after the other would not end up
        // where their sum does.
        let posed = back.map(|node| node.map_or(Quat::IDENTITY, |node| nodes[node].rotation));
        let bend_back = |nodes: &mut Nodes, by: Vec3| {
            for (node, posed) in back.into_iter().zip(posed) {
                let Some(node) = node else { continue };
                nodes[node].rotation = posed;
                nodes.update_one(node);
                turn_node(nodes, node, Quat::from_scaled_axis(by / count), node);
                nodes.update_all();
            }
        };
        let most = if self.lean.is_finite() { self.lean.clamp(0.0, 90.0).to_radians() } else { 0.0 };
        let body = nodes.placement.rotation;
        let mut lean = Vec3::ZERO;
        // Each bone turns around its own joint, so one round is only close.
        for _ in 0..4 {
            let mut more = Vec3::ZERO;
            for hand in Limb::HANDS {
                let (Some((point, touch, rotation)), Some(chain), Some(pivot)) =
                    (points[hand as usize], Chain::new(hand, nodes, humanoid), back[0])
                else {
                    continue;
                };
                let (wrist, length) = match rotation {
                    Some(rotation) => (point - rotation * touch, chain.length()),
                    None => (point, chain.length() + touch.length()),
                };
                more += lean_to_reach(nodes.position(pivot), chain.points[0], wrist, length * 0.995);
            }
            let next = (lean + more).clamp_length_max(most);
            if (next - lean).length() < 1e-4 {
                break;
            }
            bend_back(nodes, next);
            lean = next;
        }
        if let Some(seconds) = changed.filter(|s| *s > 0.0) {
            self.leaning = Rest { way: self.leaned - body.inverse() * lean, speed: Vec3::ZERO };
            if self.leaning.way.length() > 1e-4 {
                self.settle_for(seconds);
            }
        } else if changed.is_some() {
            self.leaning = Rest::default();
        }
        let left = if self.settling > 0.0 { self.leaning.decay(self.settle, dt) } else { Vec3::ZERO };
        if left.length() > 1e-6 {
            bend_back(nodes, lean + body * left);
        }
        self.leaned = body.inverse() * lean + left;
    }
}

/// The turn around `pivot` that brings a shoulder within `length` of a point.
fn lean_to_reach(pivot: Vec3, shoulder: Vec3, to: Vec3, length: f32) -> Vec3 {
    let (arm, way) = (shoulder - pivot, to - pivot);
    let (r, d) = (arm.length(), way.length());
    if shoulder.distance(to) <= length || r < 1e-5 || d < 1e-5 {
        return Vec3::ZERO;
    }
    let needed = ((r * r + d * d - length * length) / (2.0 * r * d)).clamp(-1.0, 1.0).acos();
    arm.cross(way).normalize_or_zero() * (arm.angle_between(way) - needed).max(0.0)
}

/// From the wrist or ankle to the part that touches, as if the hand or foot were
/// not turned. The avatar's scale is included.
fn touch_point(chain: &Chain, touch: Touch, nodes: &Nodes, humanoid: &Humanoid) -> Vec3 {
    let limb = chain.limb;
    let (lower, side) = (chain.lengths().y, limb.side());
    let end = chain.end(nodes, humanoid);
    let local = |bone| {
        let way = nodes.position(humanoid.node(bone)?) - end.position;
        Some(end.rotation.inverse() * way).filter(|p: &Vec3| p.length() < lower * 2.0)
    };
    let left = side > 0.0;
    if limb.is_foot() {
        let height =
            humanoid.rest_position(limb.bones()[2]).map_or(0.0, |p| p.y) * nodes.placement.scale.abs();
        let ball = local(limb.toes()).unwrap_or(Vec3::Z * lower * 0.3);
        let part = match touch {
            Touch::Joint => return Vec3::ZERO,
            Touch::Palm => 0.5,
            Touch::Tip => 1.4,
        };
        return Vec3::new(ball.x * part, -height.clamp(0.0, lower * 0.5), ball.z * part);
    }
    match touch {
        Touch::Joint => Vec3::ZERO,
        Touch::Palm => {
            let knuckle = if left { Bone::LeftMiddleProximal } else { Bone::RightMiddleProximal };
            let knuckle = local(knuckle).unwrap_or(Vec3::X * side * lower * 0.35);
            knuckle * 0.8 + Vec3::NEG_Y * lower * 0.06
        }
        Touch::Tip => {
            let (middle, last) = match left {
                true => (Bone::LeftIndexIntermediate, Bone::LeftIndexDistal),
                false => (Bone::RightIndexIntermediate, Bone::RightIndexDistal),
            };
            // The last bone sits at the last joint, so the tip is one part further.
            let tip = local(last).zip(local(middle)).map(|(last, middle)| last + (last - middle) * 0.9);
            // A cartoon hand longer than the forearm could not touch anything near.
            tip.unwrap_or(Vec3::X * side * lower * 0.7).clamp_length_max(lower * 0.9)
        }
    }
}

fn hips_height(nodes: &Nodes, humanoid: &Humanoid) -> f32 {
    humanoid.rest_position(Bone::Hips).map_or(1.0, |p| p.y.abs().max(1e-3)) * nodes.placement.scale.abs()
}

/// Moves a node in the world, along with what hangs from it.
fn move_node(nodes: &mut Nodes, node: usize, way: Vec3) {
    if way != Vec3::ZERO {
        let parent = nodes.parent_world(node).0;
        if parent.determinant().abs() > 1e-20 {
            nodes[node].translation += parent.inverse().transform_vector3(way);
            nodes.update_all();
        }
    }
}

/// Turns a node in the world, and brings the chain down to `end` up to date.
fn turn_node(nodes: &mut Nodes, node: usize, turn: Quat, end: usize) {
    let parent = nodes.parent_world(node).1;
    nodes[node].rotation = normalized(parent.inverse() * turn * nodes[node].world_rotation());
    update_down(nodes, node, end);
}

fn update_down(nodes: &mut Nodes, from: usize, to: usize) {
    if from != to {
        if let Some(parent) = nodes[to].parent() {
            update_down(nodes, from, parent);
        }
    }
    nodes.update_one(to);
}

/// How far a hip joint must go down for its leg to reach a point.
fn sink_to_reach(chain: &Chain, to: Vec3, up: Vec3) -> f32 {
    let way = to - chain.points[0];
    let (down, length) = (-way.dot(up), chain.length());
    let across = (way.length_squared() - down * down).max(0.0);
    if way.length() <= length || down <= 0.0 {
        return 0.0;
    }
    // A foot too far to the side is out of reach at any height.
    (down - (length * length - across).max(0.0).sqrt()).max(0.0)
}

impl Step {
    /// Returns where the foot belongs.
    #[allow(clippy::too_many_arguments)]
    fn update(
        &mut self,
        feet: Feet,
        chain: &Chain,
        nodes: &Nodes,
        humanoid: &Humanoid,
        dt: f32,
        other_steps: bool,
        ground: &dyn Fn(Vec3) -> Option<Ground>,
    ) -> Place {
        let placement = nodes.placement;
        let body = placement.rotation;
        let (up, scale, size) = (body * Vec3::Y, placement.scale.abs(), hips_height(nodes, humanoid));
        let Place { position: ankle, rotation } = chain.end(nodes, humanoid);
        // The ball of the foot stays put while the heel lifts.
        let ball_bone = Some(chain.limb.toes()).filter(|b| humanoid.node(*b).is_some());
        let ball_bone = ball_bone.unwrap_or(chain.limb.bones()[2]);
        let ball = humanoid.node(ball_bone).map_or(ankle, |n| nodes.position(n));
        let above = |point: Vec3, bone| {
            let rest = humanoid.rest_position(bone).map_or(0.0, |p| p.y) * scale;
            (point - placement.translation).dot(up) - rest
        };
        // How high the foot is above where it is when standing. Animations made for
        // another body may push it into the floor.
        let (height, ankle_height) = (above(ball, ball_bone), above(ankle, chain.limb.bones()[2]));
        let out_of_floor = (-height).max(-ankle_height).max(0.0);
        let lifted = height + out_of_floor;

        let flat = |v: Vec3| v.reject_from_normalized(up);
        let heading = {
            let forward = body.inverse() * (rotation * Vec3::Z);
            let yaw = forward.x.atan2(forward.z);
            // In the world, so that it stays when the avatar turns.
            let turned = body * Vec3::Z;
            let (x, z) = (Vec3::X, Vec3::Z);
            wrapped(yaw + turned.dot(x).atan2(turned.dot(z)))
        };
        let spot = flat(ball);
        let on_body = body.inverse() * flat(ball - placement.translation);
        let (speed, heading_speed, own_speed) = match self.last {
            Some((last, turned, own)) if dt > 0.0 => {
                ((spot - last) / dt, wrapped(heading - turned) / dt, (on_body - own).length() / dt)
            }
            _ => (Vec3::ZERO, 0.0, 0.0),
        };
        self.last = Some((spot, heading, on_body));

        if let Some((standing, turned)) = self.standing {
            let gap = (standing - spot).length();
            let twist = wrapped(turned - heading);
            let limit = feet.slack.max(0.0) * size;
            let far = (gap / limit.max(1e-6)).max(twist.abs() / 0.7);
            let lifts = lifted > 0.05 * size;
            // One foot at a time, unless the body has left both far behind.
            let steps = far > 1.0 && (!other_steps || far > 2.0);
            if lifts || steps {
                self.standing = None;
                let (x, z) = (body * Vec3::X, body * Vec3::Z);
                let way = standing - spot;
                self.way = Rest {
                    way: Vec3::new(way.dot(x), way.dot(z), twist),
                    speed: Vec3::new(-speed.dot(x), -speed.dot(z), -heading_speed),
                };
                self.stepping =
                    steps.then(|| (0.0, (gap * 0.3 + twist.abs() * 0.05 * size).min(0.12 * size)));
            }
        }
        if self.standing.is_none() {
            self.way.decay(feet.step, dt);
        }
        if let Some((time, _)) = &mut self.stepping {
            *time += dt;
        }
        let progress = self.stepping.map_or(1.0, |(time, _)| time / feet.step.max(1e-3));
        let lift =
            self.stepping.map_or(0.0, |(_, high)| high * (progress.min(1.0) * std::f32::consts::PI).sin());
        if progress >= 1.0 {
            self.stepping = None;
        }

        let (mut goal, mut twist) = match self.standing {
            Some((standing, turned)) => (standing, wrapped(turned - heading)),
            None => (spot + body * Vec3::new(self.way.way.x, 0.0, self.way.way.y), self.way.way.z),
        };
        // A foot belongs on the ground if it hardly moves over it, as in a walk that
        // moves the avatar, or if the app moves an avatar that stands. A walk on the
        // spot has neither.
        let still = speed.length() < 0.35 * size && heading_speed.abs() < 1.5
            || own_speed < 0.35 * size && speed.length() < 1.5 * size;
        let home = self.way.way.truncate().length() < 0.3 * feet.slack * size;
        if self.standing.is_none() && self.stepping.is_none() && lifted < 0.025 * size && still && home {
            self.standing = Some((goal, wrapped(heading + twist)));
        }
        if !goal.is_finite() || !twist.is_finite() {
            (*self, goal, twist) = (Self::default(), spot, 0.0);
        }

        // The ground, compared with the floor that the avatar's placement gives.
        let floor = placement.translation.dot(up);
        let found = ground(goal + up * (floor + lifted)).filter(|g| g.point.is_finite());
        let (mut found_height, mut normal) = (0.0, up);
        if let Some(ground) = found {
            let n = ground.normal.normalize_or(up);
            if n.dot(up) > 0.3 {
                normal = n;
            }
            let below = goal + up * floor;
            found_height =
                ((ground.point - below).dot(normal) / normal.dot(up)).clamp(-0.5 * size, 0.5 * size);
        }
        match self.ground {
            Some(_) => {
                self.height.way.x -= found_height;
                self.height.decay(0.25, dt);
                self.height.way.x += found_height;
                self.normal = self.normal.lerp(normal, 1.0 - (-dt / 0.06).exp()).normalize_or(up);
            }
            None => {
                (self.height, self.normal) = (Rest { way: Vec3::X * found_height, speed: Vec3::ZERO }, normal)
            }
        }
        self.ground = Some(found_height);

        let near = 1.0 - smooth(lifted / (0.12 * size));
        let tilt = Quat::IDENTITY.slerp(Quat::from_rotation_arc(up, self.normal), near);
        let turn = tilt * Quat::from_axis_angle(up, twist);
        let ball_height = ball.dot(up) + out_of_floor + self.height.way.x + lift;
        let position = goal + up * ball_height + turn * (ankle - ball);
        Place { position, rotation: turn * rotation }
    }
}

impl Reach {
    fn is_active(&self) -> bool {
        self.goal.is_some() || self.start || self.moving > 0.0
    }

    /// Where the hand or foot is on its way to `wanted`.
    fn advance(
        &mut self,
        wanted: Vec3,
        touch: Vec3,
        chain: &Chain,
        nodes: &Nodes,
        humanoid: &Humanoid,
        dt: f32,
    ) -> Vec3 {
        if self.start {
            let (shown, before) = self.last(chain, nodes, humanoid);
            let speed = (shown.position - before.position) / self.last_dt.max(1e-3);
            self.way = Rest {
                way: shown.position + shown.rotation * touch - wanted,
                speed: speed.clamp_length_max(4.0 * chain.length()),
            };
            self.moving = self.seconds * 2.0;
        }
        if self.seconds > 0.0 && self.moving > 0.0 {
            self.way.decay(self.seconds, dt);
            self.moving -= dt;
        } else {
            (self.way, self.turn, self.moving) = Default::default();
        }
        wanted + self.way.way
    }

    /// What was shown in the last two frames, in the world.
    fn last(&self, chain: &Chain, nodes: &Nodes, humanoid: &Humanoid) -> (Place, Place) {
        let body = nodes.placement;
        let into_world = |place: Place| Place {
            position: body.translation + body.rotation * place.position * body.scale,
            rotation: body.rotation * place.rotation,
        };
        let shown = self.shown.map_or_else(|| chain.end(nodes, humanoid), into_world);
        (shown, self.before.map_or(shown, into_world))
    }

    /// `stand` is where a planted foot belongs, and `point` what
    /// [`Reach::advance`] gave if it was already called in this frame.
    fn update(
        &mut self,
        limb: Limb,
        stand: Option<Place>,
        point: Option<Vec3>,
        nodes: &mut Nodes,
        humanoid: &Humanoid,
        dt: f32,
    ) {
        let Some(chain) = Chain::new(limb, nodes, humanoid) else { return };
        if self.is_active() || stand.is_some() {
            self.solve(&chain, stand, point, nodes, humanoid, dt);
        }
        let end = Chain::new(limb, nodes, humanoid).map(|chain| chain.end(nodes, humanoid));
        let body = nodes.placement;
        let shown = end.map(|end| Place {
            position: body.rotation.inverse() * (end.position - body.translation)
                / if body.scale == 0.0 { 1.0 } else { body.scale },
            rotation: body.rotation.inverse() * end.rotation,
        });
        if dt > 0.0 || self.shown.is_none() {
            (self.before, self.last_dt) = (self.shown, dt);
        }
        self.shown = shown;
    }

    fn solve(
        &mut self,
        chain: &Chain,
        stand: Option<Place>,
        point: Option<Vec3>,
        nodes: &mut Nodes,
        humanoid: &Humanoid,
        dt: f32,
    ) {
        let limb = chain.limb;
        let posed = chain.end(nodes, humanoid);
        let touch = self.goal.map_or(Vec3::ZERO, |goal| touch_point(chain, goal.touch, nodes, humanoid));
        let place = stand.unwrap_or(posed);
        let point = point.unwrap_or_else(|| {
            let wanted = self.goal.map_or(place.position, |goal| goal.position);
            self.advance(wanted, touch, chain, nodes, humanoid, dt)
        });
        // Hands turn along with the arm unless the goal says how to hold them. Feet
        // keep the rotation that the ground or the pose gives them.
        let fixed = match self.goal {
            Some(Goal { rotation: Some(rotation), .. }) => Some(normalized(rotation)),
            _ if limb.is_foot() => Some(place.rotation),
            _ => None,
        };
        if let Some(toward) = self.goal.and_then(|g| g.bend_toward).filter(|p| p.is_finite()) {
            // A new direction comes in slowly, and one that moves is followed.
            self.bend_toward = toward;
            self.bend = approach(self.bend, 1.0, per_second(self.seconds), dt);
        } else {
            self.bend = approach(self.bend, 0.0, per_second(self.seconds), dt);
        }

        let core = if limb.is_foot() { Bone::Hips } else { Bone::Spine };
        let core = humanoid.world_rotation(core, nodes);
        let upper = humanoid.world_rotation(limb.bones()[0], nodes);
        // The rotation of the hand decides where the wrist must be, and the arm may
        // decide the rotation of the hand. A few rounds settle that, each guided by
        // how much the one before helped (Anderson acceleration).
        let [a, b, c] = chain.points;
        // A stiff wrist cannot touch what is nearer than this. Some avatars have
        // hands as long as their arms. For them, the wrist bends for the rest.
        let least = (a.distance(b) - b.distance(c + posed.rotation * touch)).abs() * 1.02;
        let too_near = fixed.is_none() && touch != Vec3::ZERO && point.distance(a) < least;
        let goal = if too_near {
            a + (point - a).normalize_or(posed.rotation * touch).normalize() * least
        } else {
            point
        };
        let settle = |turned: &dyn Fn(Quat) -> Quat| {
            let solve = |wrist| {
                let bent = bend(chain, wrist, core, upper, self.bend_toward, smooth(self.bend));
                let hand = fixed.unwrap_or(bent.lower * posed.rotation);
                (bent, hand)
            };
            let mut wrist = goal - turned(fixed.unwrap_or(posed.rotation)) * touch;
            let mut last: Option<(Vec3, Vec3)> = None;
            let mut settled = fixed.is_some() || touch == Vec3::ZERO;
            if !settled {
                for _ in 0..16 {
                    let next = goal - turned(solve(wrist).1) * touch;
                    let miss = next - wrist;
                    settled = miss.length() < 1e-5 * chain.length();
                    if settled {
                        break;
                    }
                    let change = last.map_or(Vec3::ZERO, |(_, old)| miss - old);
                    let back = match last {
                        Some((old, _)) if change.length_squared() > 0.0 => {
                            let part = miss.dot(change) / change.length_squared();
                            (next - old) * part.clamp(-2.0, 0.9)
                        }
                        _ => Vec3::ZERO,
                    };
                    last = Some((next, miss));
                    wrist = next - back;
                }
            }
            let (bent, hand) = solve(wrist);
            if settled && !too_near {
                return (bent, hand);
            }
            let (bent, _) =
                solve(point + (wrist - point).normalize_or(-(hand * touch)).normalize() * touch.length());
            let wrist = a + bent.upper * (b - a) + bent.lower * (c - b);
            let from = (hand * touch).normalize();
            (bent, Quat::from_rotation_arc(from, (point - wrist).normalize_or(from)) * hand)
        };
        if std::mem::take(&mut self.start) && self.seconds > 0.0 {
            let (shown, before) = self.last(chain, nodes, humanoid);
            let (_, hand) = settle(&|_| shown.rotation);
            let speed = rotation_vector(shown.rotation * before.rotation.inverse()) / self.last_dt.max(1e-3);
            self.turn = Rest {
                way: rotation_vector(shown.rotation * hand.inverse()),
                speed: speed.clamp_length_max(12.0),
            };
        }
        if self.moving > 0.0 {
            self.turn.decay(self.seconds, dt);
        }
        let left = Quat::from_scaled_axis(self.turn.way);
        let (bent, hand) = settle(&|hand| left * hand);
        let hand = left * hand;

        // The forearm takes half of the hand's twist, or the wrist would wring.
        let mut lower = bent.lower;
        if !limb.is_foot() {
            let wring = hand * (lower * posed.rotation).inverse();
            let along = wring.xyz().dot(bent.along_lower);
            lower =
                Quat::from_axis_angle(bent.along_lower, wrapped(2.0 * along.atan2(wring.w)) * 0.5) * lower;
        }
        let [a, b, c] = chain.nodes;
        turn_node(nodes, a, bent.upper, c);
        turn_node(nodes, b, lower * bent.upper.inverse(), c);
        turn_node(nodes, c, hand * (lower * posed.rotation).inverse(), c);

        self.distance =
            self.goal.map_or(0.0, |goal| (nodes.position(c) + hand * touch).distance(goal.position));
    }
}
