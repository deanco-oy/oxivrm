//! Records what an avatar does.

use glam::{Quat, Vec3};

use crate::{
    Vrm,
    animation::{Animation, Curve},
    humanoid::Bone,
};

/// Records an avatar into an [`Animation`], which then plays on any avatar.
///
/// It takes what the avatar shows, whatever moved it: animations, planted feet,
/// your own code or motion capture. Hair and clothes are not part of it.
///
/// ```no_run
/// # fn run(mut avatar: oxivrm::Vrm, dt: f32) -> std::io::Result<()> {
/// let mut recorder = oxivrm::Recorder::default();
/// for _ in 0..600 {
///     // ... move the avatar ...
///     avatar.update(dt);
///     recorder.record(dt, &avatar);
/// }
/// std::fs::write("recording.vrma", recorder.finish().to_vrma())
/// # }
/// ```
///
/// - Walking with [`crate::Placement`] is not recorded, so the avatar walks on the
///   spot. Moving the hips is.
/// - Things that go on top of animations, such as [`crate::Expressions::blinking`],
///   [`crate::Vrm::life`] and [`crate::Follow`], are in the recording. Switch them off
///   while you play it, or they are there twice.
/// - Expressions that stayed at 0 are left out, and so is the gaze if the eyes
///   never moved.
#[derive(Debug, Clone, Default)]
pub struct Recorder {
    /// In twice the usual precision. Otherwise the rounding errors of all frames add up to
    /// seconds in a long recording.
    seconds: f64,
    skeleton: Vec<(Bone, Vec3)>,
    /// One list of keys for each bone of the skeleton.
    bones: Vec<Vec<(f32, Quat)>>,
    hips: Vec<(f32, Vec3)>,
    faces: Vec<(String, Vec<(f32, f32)>)>,
    gaze: Vec<(f32, (f32, f32))>,
}

impl Recorder {
    /// Adds a frame. Call it right after each [`Vrm::update`]. `dt` is the time in
    /// seconds since the last call, and does not count in the first one.
    pub fn record(&mut self, dt: f32, vrm: &Vrm) {
        let before = self.seconds();
        if self.skeleton.is_empty() {
            let place = |bone: Bone| Some((bone, vrm.humanoid.rest_position(bone)?));
            let not_eyes = Bone::ALL.into_iter().filter(|b| !matches!(b, Bone::LeftEye | Bone::RightEye));
            self.skeleton = not_eyes.filter_map(place).collect();
            self.bones = vec![Vec::new(); self.skeleton.len()];
        } else if dt > 0.0 && dt.is_finite() {
            self.seconds += f64::from(dt);
        } else {
            return;
        }
        let time = self.seconds();
        let placement = vrm.nodes.placement;
        let back = placement.rotation.inverse();
        let mut turned = [None; Bone::COUNT];
        for ((bone, _), keys) in self.skeleton.iter().zip(&mut self.bones) {
            let Some((position, world)) = vrm.humanoid.world(&vrm.nodes, *bone) else { continue };
            turned[*bone as usize] = Some(world);
            let mut above = std::iter::successors(bone.parent(), |b| b.parent());
            let above = above.find_map(|b| turned[b as usize]).unwrap_or(placement.rotation);
            keys.push((time, above.inverse() * world));
            let height = vrm.humanoid.rest_position(Bone::Hips).unwrap_or_default().y * placement.scale;
            if *bone == Bone::Hips && height > 0.0 {
                self.hips.push((time, back * (position - placement.translation) / height));
            }
        }
        for expression in vrm.expressions.list() {
            let Some(weight) = vrm.expressions.weight(&expression.name) else { continue };
            match self.faces.iter_mut().find(|(name, _)| *name == expression.name) {
                Some((_, keys)) => keys.push((time, weight)),
                None => {
                    // One that was added in between did nothing until now.
                    let mut keys = vec![(0.0, 0.0), (before, 0.0), (time, weight)];
                    keys.dedup_by_key(|key| key.0);
                    self.faces.push((expression.name.clone(), keys));
                }
            }
        }
        if let Some(look_at) = &vrm.look_at {
            let eyes = look_at.eyes();
            self.gaze.push((time, (eyes.x, eyes.y)));
        }
    }

    /// Seconds recorded so far.
    pub fn seconds(&self) -> f32 {
        self.seconds as f32
    }

    /// Ends the recording. Keys that make no visible difference are left out.
    pub fn finish(self) -> Animation {
        let mut animation = Animation { duration: self.seconds(), ..Animation::default() };
        for ((bone, _), keys) in self.skeleton.iter().zip(self.bones) {
            animation.set_bone(*bone, Curve::Linear, keys);
        }
        animation.set_skeleton(self.skeleton);
        animation.set_hips(Curve::Linear, self.hips);
        for (name, keys) in self.faces {
            if keys.iter().any(|(_, weight)| *weight > 0.0) {
                animation.set_expression(name, Curve::Linear, keys);
            }
        }
        if self.gaze.iter().any(|(_, angles)| *angles != (0.0, 0.0)) {
            animation.set_gaze(Curve::Linear, self.gaze);
        }
        animation.thin();
        animation
    }
}
