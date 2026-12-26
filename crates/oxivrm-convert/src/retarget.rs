//! Moves an animation from any skeleton to the normalized VRM one.
//!
//! VRM animations count from a T-pose. Other skeletons rest in all kinds of
//! poses, so this first works out how each bone would sit in a T-pose, by
//! straightening the arms and legs of the rest pose.

use oxivrm::{
    Animation, Bone, Curve,
    glam::{Mat3, Mat4, Quat, Vec3},
};

use crate::{
    Converter, Error, Motion,
    names::{self, Bones},
    scene::{Clip, Node, Scene, World, order, update, worlds},
};

/// Nothing can be made of a skeleton without these.
const NEEDED: [Bone; 9] = [
    Bone::Hips,
    Bone::LeftUpperLeg,
    Bone::LeftLowerLeg,
    Bone::RightUpperLeg,
    Bone::RightLowerLeg,
    Bone::LeftUpperArm,
    Bone::LeftLowerArm,
    Bone::RightUpperArm,
    Bone::RightLowerArm,
];

/// Two hours at 60 frames per second.
const MAX_FRAMES: f64 = 432_000.0;
/// How many joints times frames a file may have in all, or it would take minutes. This is more
/// than a day of an ordinary skeleton.
const MAX_WORK: f64 = 2e8;
/// The most frames that [`Rig::rest`] looks at.
const REST_FRAMES: usize = 352;

const LEGS: [[Bone; 3]; 2] = [
    [Bone::LeftUpperLeg, Bone::LeftLowerLeg, Bone::LeftFoot],
    [Bone::RightUpperLeg, Bone::RightLowerLeg, Bone::RightFoot],
];
const ARMS: [[Bone; 3]; 2] = [
    [Bone::LeftUpperArm, Bone::LeftLowerArm, Bone::LeftHand],
    [Bone::RightUpperArm, Bone::RightLowerArm, Bone::RightHand],
];

/// A pose with the bones in it.
#[derive(Clone, Copy)]
struct Pose<'a> {
    worlds: &'a [World],
    bones: &'a Bones,
}

impl Pose<'_> {
    fn at(&self, bone: Bone) -> Option<Vec3> {
        self.bones.get(&bone).map(|i| self.worlds[*i].position)
    }

    fn toward(&self, from: Bone, to: Bone) -> Option<Vec3> {
        (self.at(to)? - self.at(from)?).try_normalize()
    }

    /// The direction of the torso.
    fn torso(&self) -> Option<Vec3> {
        let arms = (self.at(Bone::LeftUpperArm)? + self.at(Bone::RightUpperArm)?) / 2.0;
        (arms - self.at(Bone::Hips)?).try_normalize()
    }

    fn left(&self) -> Option<Vec3> {
        self.toward(Bone::RightUpperLeg, Bone::LeftUpperLeg)
    }

    /// Whether this is a person at all. Some files keep only bone lengths in
    /// their rest pose, not directions.
    fn is_person(&self) -> bool {
        let person = || {
            let (up, left) = (self.torso()?, self.left()?);
            let arms = self.toward(Bone::RightUpperArm, Bone::LeftUpperArm)?;
            let legs = LEGS.map(|[top, knee, _]| self.toward(top, knee));
            let hang = legs[0]?.dot(up) < 0.3 && legs[1]?.dot(up) < 0.3;
            Some(hang && legs[0]?.dot(legs[1]?) > -0.3 && left.dot(up).abs() < 0.5 && left.dot(arms) > 0.3)
        };
        person().unwrap_or(false)
    }

    /// How much this looks like someone standing straight.
    fn stands(&self, up: Vec3) -> f32 {
        let straight = |[top, middle, end]: [Bone; 3]| {
            let (a, b) = (self.toward(top, middle), self.toward(middle, end));
            (a.unwrap_or_default(), b.unwrap_or(a.unwrap_or_default()))
        };
        let legs: f32 = LEGS.map(straight).iter().map(|(a, b)| -a.dot(up) - b.dot(up)).sum();
        let arms: f32 = ARMS.map(straight).iter().map(|(a, b)| a.dot(*b)).sum();
        legs + arms + 2.0 * self.torso().unwrap_or_default().dot(up)
    }
}

/// The axis closest to a direction.
fn axis(v: Vec3) -> Vec3 {
    let i = v.abs().max_position();
    Vec3::AXES[i] * v[i].signum()
}

/// The rotation that takes `up` to +Y and, as far as possible, `left` to +X.
fn upright(up: Vec3, left: Vec3) -> Quat {
    let up = up.normalize();
    let left = left.reject_from_normalized(up).try_normalize().unwrap_or_else(|| up.any_orthonormal_vector());
    Quat::from_mat3(&Mat3::from_cols(left, up, left.cross(up))).inverse()
}

/// The pose to straighten into a T-pose.
struct Rest {
    worlds: Vec<World>,
    /// Turns the rest pose upright, facing +Z.
    turn: Quat,
    /// Turns the animation upright, facing +Z at rest.
    scene: Quat,
    /// If the rest pose is made up from the animation, how far the feet point
    /// up when they stand on the floor.
    guessed: Option<[f32; 2]>,
}

struct Rig {
    nodes: Vec<Node>,
    order: Vec<usize>,
    bones: Bones,
}

impl Rig {
    fn pose<'a>(&'a self, worlds: &'a [World]) -> Pose<'a> {
        Pose { worlds, bones: &self.bones }
    }

    fn frame(&self, clip: &Clip, time: f64) -> Vec<World> {
        worlds(&self.nodes, &self.order, |i| (clip.sample)(i, time))
    }

    /// The bones and everything above them, parents first.
    fn above_bones(&self) -> Vec<usize> {
        let mut needed = vec![false; self.nodes.len()];
        self.bones.values().for_each(|i| needed[*i] = true);
        for &i in self.order.iter().rev() {
            if let Some(parent) = self.nodes[i].parent {
                needed[parent] |= needed[i];
            }
        }
        self.order.iter().copied().filter(|i| needed[*i]).collect()
    }

    /// Where bones were when the character was skinned. Nodes without skin
    /// keep their place next to their parent.
    fn bind(&self) -> Option<Vec<World>> {
        let bound = |bone: &Bone| self.bones.get(bone).is_none_or(|i| self.nodes[*i].bind.is_some());
        if !LEGS.iter().chain(&ARMS).flatten().chain(&[Bone::Hips]).all(bound) {
            return None;
        }
        let mut out = worlds(&self.nodes, &self.order, |i| self.nodes[i].rest);
        for &i in &self.order {
            let node = &self.nodes[i];
            if let Some(bind) = node.bind {
                let (_, rotation, position) = bind.to_scale_rotation_translation();
                if bind.determinant() <= 0.0 || !rotation.is_finite() || !position.is_finite() {
                    return None;
                }
                out[i] = World { position, rotation: rotation.normalize() };
            } else if let Some(parent) = node.parent.filter(|p| self.nodes[*p].bind.is_some()) {
                let scale = self.nodes[parent].bind.unwrap().to_scale_rotation_translation().0;
                let above = out[parent];
                out[i] = World {
                    position: above.position + above.rotation * (scale * node.rest.translation),
                    rotation: (above.rotation * node.rest.rotation).normalize(),
                };
            }
        }
        Some(out)
    }

    /// Whether each arm and leg bone points the same way in its own axes in
    /// both poses. Some programs change the axes after skinning.
    fn same_axes(&self, a: &[World], b: &[World]) -> bool {
        let inside = |worlds: &[World], from: usize, to: usize| {
            let offset = worlds[to].position - worlds[from].position;
            (worlds[from].rotation.inverse() * offset).normalize_or_zero()
        };
        let mut pairs = LEGS.iter().chain(&ARMS).flat_map(|b| [(b[0], b[1]), (b[1], b[2])]);
        pairs.all(|(from, to)| {
            let (Some(&from), Some(&to)) = (self.bones.get(&from), self.bones.get(&to)) else { return true };
            inside(a, from, to).dot(inside(b, from, to)) > 0.95
        })
    }

    fn rest(&self, clip: &Clip, up: Option<Vec3>) -> Rest {
        let standing = worlds(&self.nodes, &self.order, |i| self.nodes[i].rest);
        let bind = self.bind().filter(|b| self.pose(b).is_person() && self.same_axes(b, &standing));
        let has_bind = bind.is_some();
        let worlds = bind.unwrap_or_else(|| standing.clone());
        let pose = self.pose(&worlds);
        let is_person = pose.is_person();
        let torso = pose.torso().unwrap_or(Vec3::Y);
        let samples = |count: usize| (0..count).map(move |i| clip.duration * i as f64 / count as f64);
        // Without word on which way is up, trust the rest pose, unless people
        // would lie down for the whole animation.
        let up = up.unwrap_or_else(|| {
            let torsos = samples(50).filter_map(|t| self.pose(&self.frame(clip, t)).torso());
            let mean = torsos.sum::<Vec3>().normalize_or(torso);
            if is_person && mean.dot(axis(torso)) > 0.3 { axis(torso) } else { axis(mean) }
        });
        if !is_person {
            let mut best = (f32::NEG_INFINITY, worlds);
            let mut feet = [(f32::INFINITY, 0.0); 2];
            for time in samples(300) {
                let frame = self.frame(clip, time);
                let pose = self.pose(&frame);
                for (foot, toes, best) in
                    [(Bone::LeftFoot, Bone::LeftToes, 0), (Bone::RightFoot, Bone::RightToes, 1)]
                {
                    if let (Some(a), Some(b)) = (pose.at(foot), pose.at(toes)) {
                        let low = (a + b).dot(up);
                        if low < feet[best].0 {
                            feet[best] = (low, (b - a).normalize_or_zero().dot(up));
                        }
                    }
                }
                let score = pose.stands(up);
                if score > best.0 {
                    best = (score, frame);
                }
            }
            let turn = upright(up, self.pose(&best.1).left().unwrap_or(Vec3::X));
            let first = self.frame(clip, 0.0);
            let scene = upright(up, self.pose(&first).left().unwrap_or(Vec3::X));
            return Rest { worlds: best.1, turn, scene, guessed: Some(feet.map(|f| f.1)) };
        }
        let left = pose.left().unwrap_or(Vec3::X);
        // Rest poses face along an axis, but not every rig is quite straight.
        let near_axis = |v: Vec3| if v.dot(axis(v)) > 0.85 { axis(v) } else { v };
        let turn = upright(near_axis(torso), near_axis(left));
        // The skin may be in a space of its own.
        let same_space = !has_bind || near_axis(torso).dot(up) > 0.9;
        let left = if same_space { left } else { self.pose(&standing).left().unwrap_or(left) };
        Rest {
            turn,
            scene: upright(up, near_axis(left.reject_from(up).normalize_or(left))),
            worlds,
            guessed: None,
        }
    }

    /// For each bone, the rotation from the rest pose to the T-pose.
    fn straighten(&self, rest: &Rest) -> impl Fn(Bone) -> Quat + use<> {
        let pose = self.pose(&rest.worlds);
        let mut turns = [rest.turn; Bone::COUNT];
        for bone in Bone::ALL {
            let above = bone.parent().map_or(rest.turn, |p| turns[p as usize]);
            let (left, right) = (Vec3::X, Vec3::NEG_X);
            let aim = |to: Bone, target: Vec3| {
                let now = above * pose.toward(bone, to)?;
                Some((now, target))
            };
            let flat = |to: Bone| {
                // Fingers may spread, but not bend.
                let now = above * pose.toward(bone, to)?;
                Some((now, Vec3::new(now.x, 0.0, now.z).try_normalize()?))
            };
            let step = |to: Bone, slope: f32| {
                let now = above * pose.toward(bone, to)?;
                Some((now, Vec3::new(0.0, slope, (1.0 - slope * slope).max(0.0).sqrt())))
            };
            let change = match (bone, rest.guessed) {
                (Bone::LeftFoot, Some([slope, _])) => step(Bone::LeftToes, slope),
                (Bone::RightFoot, Some([_, slope])) => step(Bone::RightToes, slope),
                _ => match bone {
                    Bone::LeftUpperArm => aim(Bone::LeftLowerArm, left),
                    Bone::LeftLowerArm => aim(Bone::LeftHand, left),
                    Bone::LeftHand => aim(Bone::LeftMiddleProximal, left),
                    Bone::RightUpperArm => aim(Bone::RightLowerArm, right),
                    Bone::RightLowerArm => aim(Bone::RightHand, right),
                    Bone::RightHand => aim(Bone::RightMiddleProximal, right),
                    Bone::LeftUpperLeg => aim(Bone::LeftLowerLeg, Vec3::NEG_Y),
                    Bone::LeftLowerLeg => aim(Bone::LeftFoot, Vec3::NEG_Y),
                    Bone::RightUpperLeg => aim(Bone::RightLowerLeg, Vec3::NEG_Y),
                    Bone::RightLowerLeg => aim(Bone::RightFoot, Vec3::NEG_Y),
                    Bone::LeftIndexProximal => flat(Bone::LeftIndexIntermediate),
                    Bone::LeftIndexIntermediate => flat(Bone::LeftIndexDistal),
                    Bone::LeftMiddleProximal => flat(Bone::LeftMiddleIntermediate),
                    Bone::LeftMiddleIntermediate => flat(Bone::LeftMiddleDistal),
                    Bone::LeftRingProximal => flat(Bone::LeftRingIntermediate),
                    Bone::LeftRingIntermediate => flat(Bone::LeftRingDistal),
                    Bone::LeftLittleProximal => flat(Bone::LeftLittleIntermediate),
                    Bone::LeftLittleIntermediate => flat(Bone::LeftLittleDistal),
                    Bone::RightIndexProximal => flat(Bone::RightIndexIntermediate),
                    Bone::RightIndexIntermediate => flat(Bone::RightIndexDistal),
                    Bone::RightMiddleProximal => flat(Bone::RightMiddleIntermediate),
                    Bone::RightMiddleIntermediate => flat(Bone::RightMiddleDistal),
                    Bone::RightRingProximal => flat(Bone::RightRingIntermediate),
                    Bone::RightRingIntermediate => flat(Bone::RightRingDistal),
                    Bone::RightLittleProximal => flat(Bone::RightLittleIntermediate),
                    Bone::RightLittleIntermediate => flat(Bone::RightLittleDistal),
                    _ => None,
                },
            };
            let change = change.map_or(Quat::IDENTITY, |(from, to)| Quat::from_rotation_arc(from, to));
            turns[bone as usize] = (change * above).normalize();
            // Legs a little apart still have their feet flat on the floor.
            let foot = matches!(bone, Bone::LeftFoot | Bone::RightFoot) && rest.guessed.is_none();
            if foot && above.angle_between(rest.turn) < 0.5 {
                turns[bone as usize] = rest.turn;
            }
        }
        move |bone| turns[bone as usize]
    }

    /// The mapped bone that a node moves with.
    fn owners(&self) -> Vec<Option<Bone>> {
        let mut owners = vec![None; self.nodes.len()];
        self.bones.iter().for_each(|(bone, node)| owners[*node] = Some(*bone));
        for &i in &self.order {
            owners[i] = owners[i].or(self.nodes[i].parent.and_then(|parent| owners[parent]));
        }
        owners
    }
}

pub fn convert(scene: Scene, settings: &Converter) -> Result<Vec<Motion>, Error> {
    let Scene { mut nodes, bones, up, clips } = scene;
    let order = order(&mut nodes);
    let bones = bones.unwrap_or_else(|| names::find(&nodes, &order, &settings.bones));
    let missing: Vec<Bone> = NEEDED.into_iter().filter(|b| !bones.contains_key(b)).collect();
    if clips.is_empty() {
        return Err(Error::NoAnimation);
    }
    if !missing.is_empty() {
        let names = nodes.into_iter().map(|n| n.name).filter(|n| !n.is_empty()).take(200).collect();
        return Err(Error::UnknownSkeleton { missing, names });
    }
    let rig = Rig { nodes, order, bones };
    // Files often have an empty animation next to the real one.
    let moving = || clips.iter().filter(|c| c.moves(&rig.bones) || !c.faces.is_empty());
    let needed = rig.above_bones();
    let work = |clip: &Clip| {
        let frames = clip.duration * clip.rate;
        frames * needed.len() as f64 + (REST_FRAMES * rig.nodes.len()) as f64
    };
    let long = |clip: &Clip| (clip.duration * clip.rate).round() > MAX_FRAMES;
    if moving().any(long) || moving().map(work).sum::<f64>() > MAX_WORK {
        return Err(Error::Malformed("animation", "it is too long".into()));
    }
    let motions: Vec<Motion> =
        moving().map(|clip| motion(&rig, clip, up, settings, &needed)).collect::<Result<_, _>>()?;
    if motions.is_empty() { Err(Error::NoAnimation) } else { Ok(motions) }
}

fn motion(
    rig: &Rig,
    clip: &Clip,
    up: Option<Vec3>,
    settings: &Converter,
    needed: &[usize],
) -> Result<Motion, Error> {
    let mut warnings = clip.warnings.clone();
    let rest = rig.rest(clip, up);
    if rest.guessed.is_some() {
        warnings.push(
            "the file has no usable rest pose, so arms and legs may be twisted a little differently".into(),
        );
    }
    let missing: Vec<Bone> = Bone::REQUIRED.into_iter().filter(|b| !rig.bones.contains_key(b)).collect();
    if !missing.is_empty() {
        warnings.push(format!("these bones were not found: {}", crate::list(&missing)));
    }
    let straight = rig.straighten(&rest);
    let bones: Vec<(Bone, usize)> = Bone::ALL.iter().filter_map(|b| Some((*b, *rig.bones.get(b)?))).collect();

    // Lay the skeleton out in its T-pose, still in the file's units.
    let owners: Vec<Option<Bone>> = rig.owners();
    let mut places = vec![Vec3::ZERO; rig.nodes.len()];
    for &i in &rig.order {
        if let Some(parent) = rig.nodes[i].parent {
            let turn = owners[parent].map_or(rest.turn, &straight);
            places[i] = places[parent] + turn * (rest.worlds[i].position - rest.worlds[parent].position);
        }
    }
    let hips = rig.bones[&Bone::Hips];
    let floor = (0..places.len()).filter(|i| owners[*i].is_some()).map(|i| places[i].y);
    let mut height = places[hips].y - floor.fold(f32::INFINITY, f32::min);
    let feet = [Bone::LeftToes, Bone::RightToes, Bone::LeftFoot, Bone::RightFoot];
    let ankle = feet[2..].iter().filter_map(|b| rig.bones.get(b)).map(|i| places[*i].y);
    let ankle = places[hips].y - ankle.fold(f32::INFINITY, f32::min);
    if height <= ankle * 1.03 {
        // Nothing marks the sole of the foot.
        height *= 1.08;
    }
    if !(height > 0.0 && height.is_finite()) {
        return Err(Error::Malformed("animation", "the skeleton has no height".into()));
    }

    // The animation may have other units than the skin.
    let first = rig.frame(clip, 0.0);
    let thigh = |worlds: &[World]| {
        let pose = rig.pose(worlds);
        Some(pose.at(Bone::LeftUpperLeg)?.distance(pose.at(Bone::LeftLowerLeg)?))
    };
    let unit = thigh(&first).zip(thigh(&rest.worlds)).map_or(1.0, |(a, b)| a / b);
    let moving_height = height * if unit.is_finite() && unit > 0.0 { unit } else { 1.0 };

    let frames = (clip.duration * clip.rate).round();
    if !frames.is_finite() {
        return Err(Error::Malformed("animation", "it is too long".into()));
    }
    let frames = frames as usize;
    let mut turns: Vec<Vec<(f32, Quat)>> = vec![Vec::with_capacity(frames + 1); bones.len()];
    let mut path: Vec<(f32, Vec3)> = Vec::with_capacity(frames + 1);
    let mut lowest = f32::INFINITY;
    let undo: Vec<Quat> =
        bones.iter().map(|(b, i)| (straight(*b) * rest.worlds[*i].rotation).inverse()).collect();
    let (mut matrices, mut worlds) = (vec![Mat4::IDENTITY; rig.nodes.len()], first);
    for frame in 0..=frames {
        let time = if frame == frames { clip.duration } else { frame as f64 / clip.rate };
        update(&rig.nodes, needed, |i| (clip.sample)(i, time), &mut matrices, &mut worlds);
        let mut now = [None; Bone::COUNT];
        for (k, (bone, i)) in bones.iter().enumerate() {
            let turn = rest.scene * worlds[*i].rotation * undo[k];
            now[*bone as usize] = Some(turn);
            let above = std::iter::successors(bone.parent(), |b| b.parent()).find_map(|b| now[b as usize]);
            let local = (above.unwrap_or(Quat::IDENTITY).inverse() * turn).normalize();
            turns[k].push((time as f32, local));
        }
        let place = |i: usize| rest.scene * worlds[i].position / moving_height;
        path.push((time as f32, place(hips)));
        for foot in feet.iter().filter_map(|b| rig.bones.get(b)) {
            lowest = lowest.min(place(*foot).y);
        }
    }
    // Motion capture may start anywhere in the studio.
    let start = path[0].1;
    let mut shift = Vec3::ZERO;
    if start.with_y(0.0).length() > 1.0 || rest.guessed.is_some() {
        shift -= start.with_y(0.0);
    }
    if lowest < -0.2 {
        shift.y -= lowest;
        warnings.push("the feet were far below the floor, so everything was moved up".into());
    }
    let drift = if settings.in_place { (path[frames].1 - start).with_y(0.0) } else { Vec3::ZERO };
    for (i, (_, place)) in path.iter_mut().enumerate() {
        *place += shift - drift * (i as f32 / frames.max(1) as f32);
    }

    let keyed = |bone: Bone, node: usize| {
        let above = std::iter::successors(bone.parent(), |b| b.parent()).find_map(|b| rig.bones.get(&b));
        std::iter::successors(Some(node), |i| rig.nodes[*i].parent)
            .take_while(|i| Some(i) != above)
            .any(|i| clip.keyed[i])
    };
    let place = |node: usize| (places[node] - places[hips]) / height + Vec3::Y;
    let finite = path.iter().all(|p| p.1.is_finite())
        && bones.iter().all(|(_, node)| place(*node).is_finite())
        && turns.iter().flatten().all(|t| t.1.is_finite());
    if !finite {
        return Err(Error::Malformed("animation", "it has values that are not numbers".into()));
    }
    let mut animation = Animation::default();
    animation.name = Some(clip.name.clone()).filter(|name| !name.is_empty());
    animation.duration = clip.duration as f32;
    animation.set_skeleton(bones.iter().map(|(bone, node)| (*bone, place(*node))));
    if clip.moves(&rig.bones) {
        for ((bone, node), keys) in bones.iter().zip(turns) {
            // An untouched bone in its T-pose is not part of the animation.
            if keyed(*bone, *node) || keys[0].1.angle_between(Quat::IDENTITY) > 0.01 {
                animation.set_bone(*bone, Curve::Linear, keys);
            }
        }
        animation.set_hips(Curve::Linear, path);
    } else {
        warnings.retain(|w| !w.contains("floor"));
    }
    animation.thin();
    for face in &clip.faces {
        animation.set_expression(
            face.expression,
            Curve::Linear,
            face.keys.iter().map(|(t, w)| (*t as f32, *w)),
        );
    }
    Ok(Motion {
        name: clip.name.clone(),
        duration: clip.duration as f32,
        vrma: animation.to_vrma(),
        warnings,
    })
}
