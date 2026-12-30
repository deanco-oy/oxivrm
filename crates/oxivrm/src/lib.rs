//! Loads and animates [VRM](https://vrm.dev/en/) avatars, in any engine.
//!
//! The library reads VRM 0.x and 1.0 files into one [`Vrm`], and works out how
//! the avatar moves: pose, expressions, gaze, constraints, spring bones and
//! VRMA animations. It does not draw. A renderer reads three things after each
//! [`Vrm::update`]: the world matrices of [`Vrm::nodes`], the morph weights and
//! the material values of [`Vrm::expressions`].
//!
//! ```no_run
//! use oxivrm::{Bone, Preset, Vrm, glam::{Quat, Vec3}};
//!
//! let mut avatar = Vrm::from_slice(&std::fs::read("avatar.vrm")?)?;
//! avatar.humanoid.set_rotation(Bone::Head, Quat::from_rotation_y(0.3));
//! avatar.expressions.set(Preset::Happy, 0.6);
//! avatar.look_at_point(Vec3::new(0.0, 1.5, 2.0));
//! avatar.update(1.0 / 60.0);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Every avatar faces +Z with +Y up and its left at +X, in meters.

pub use glam;
pub use serde_json;

mod animation;
mod animator;
mod body;
mod constraint;
mod expression;
mod face;
pub mod gltf;
mod humanoid;
mod json;
#[cfg(feature = "limbs")]
mod life;
#[cfg(feature = "limbs")]
mod limbs;
mod load;
mod look_at;
mod material;
#[cfg(feature = "meshopt")]
mod meshopt;
mod meta;
#[cfg_attr(not(feature = "limbs"), allow(dead_code))]
mod motion;
mod node;
#[cfg(any(feature = "draco", feature = "meshopt"))]
mod packed;
mod prop;
mod prop_animation;
mod record;
mod spring;
mod vrma;

pub use animation::{Animation, Curve};
pub use animator::{Animator, Blend, Event, Mask, Play, Repeat};
pub use body::{Body, Hit};
pub use constraint::{Constraint, ConstraintKind, Constraints};
pub use expression::{
    ColorBind, ColorKind, Expression, Expressions, Group, MaterialState, Morph, MorphBind, Override, Preset,
    TextureBind,
};
pub use face::{Blinking, Mouth, MouthCue};
pub use gltf::Gltf;
pub use humanoid::{Bone, Humanoid};
#[cfg(feature = "limbs")]
pub use life::Life;
#[cfg(feature = "limbs")]
pub use limbs::{Feet, Goal, Ground, Limb, Limbs, Touch};
pub use look_at::{Follow, Gaze, LookAt, LookAtKind, RangeMap};
pub use material::{Alpha, MToon, Material, OutlineWidth, TextureRef};
pub use meta::{AvatarPermission, CommercialUse, Meta};
pub use node::{Node, Nodes, Placement};
#[cfg(any(feature = "draco", feature = "meshopt"))]
pub use packed::unpack;
pub use prop::{Mount, Prop, PropLight, PropLightKind};
pub use prop_animation::PropAnimation;
pub use record::Recorder;
pub use spring::{Collider, Joint, JointSettings, Limit, Line, PhysicsView, Shape, SpringBones};

/// Why a file could not be loaded. Smaller problems end up in
/// [`Vrm::warnings`] instead.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The file's JSON is broken.
    #[error("invalid glTF JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// The file's structure is broken.
    #[error("malformed glTF: {0}")]
    Malformed(String),
    /// The file needs another file. [`Gltf::from_path`] reads those too.
    #[error("the file refers to an external file: {0}")]
    ExternalFile(String),
    /// A file could not be read from the disk. Holds its path and the reason.
    #[error("{0} cannot be read: {1}")]
    File(String, String),
    /// The file is packed in a way that this library cannot read.
    #[error("the file needs {0}, which this build does not have")]
    Unsupported(String),
    /// A valid glTF without an avatar in it.
    #[error("this glTF is not a VRM avatar")]
    NotVrm,
    /// A valid glTF without a VRM animation in it.
    #[error("this glTF is not a VRM animation")]
    NotVrmAnimation,
}

/// The VRM version of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecVersion {
    /// VRM 0.x.
    V0,
    /// VRM 1.0.
    V1,
}

/// When to show a mesh, for apps with a first-person camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FirstPerson {
    /// Hide the parts attached to the head in first person.
    #[default]
    Auto,
    /// Always show.
    Both,
    /// Show only in first person.
    FirstPersonOnly,
    /// Show only to others.
    ThirdPersonOnly,
}

/// A loaded avatar.
#[derive(Debug, Clone)]
pub struct Vrm {
    /// The version the file was written in.
    pub version: SpecVersion,
    /// Title, authors and permissions.
    pub meta: Meta,
    /// The node hierarchy and the avatar's placement in the world.
    pub nodes: Nodes,
    /// The skeleton and its pose.
    pub humanoid: Humanoid,
    /// Feet that stay planted, and hands that reach for things.
    #[cfg(feature = "limbs")]
    pub limbs: Limbs,
    /// Breathing, weight shifts and small glances, without an animation. Off by
    /// default.
    #[cfg(feature = "limbs")]
    pub life: Option<Life>,
    /// Facial expressions.
    pub expressions: Expressions,
    /// Gaze. `None` if the avatar does not define it.
    pub look_at: Option<LookAt>,
    /// When to show each mesh, as pairs of node index and rule.
    pub first_person: Vec<(usize, FirstPerson)>,
    /// Helper bones that follow others.
    pub constraints: Constraints,
    /// Hair and clothes that swing.
    pub springs: SpringBones,
    /// Materials, in glTF order. You can change them at any time, and
    /// expressions work on top of what you set.
    pub materials: Vec<Material>,
    /// Data that an app stored in the file as glTF `extras`: those of the scene, or
    /// else of the file. Null if there are none.
    pub extras: serde_json::Value,
    /// Problems in the file that were worked around.
    pub warnings: Vec<String>,
}

impl Vrm {
    /// Loads an avatar from the bytes of a `.vrm` file.
    pub fn from_slice(bytes: &[u8]) -> Result<Self, Error> {
        Self::from_gltf(&Gltf::from_slice(bytes)?)
    }

    /// Loads an avatar from a parsed glTF. A renderer also needs the [`Gltf`]
    /// for meshes and images. After uploading those to the GPU, drop it to free
    /// the memory; the avatar does not refer to it.
    pub fn from_gltf(gltf: &Gltf) -> Result<Self, Error> {
        load::load(gltf)
    }

    /// Only the materials, which are known as soon as the beginning of a file is there. oxivrm-web
    /// prepares the graphics card for them while the rest arrives.
    #[doc(hidden)]
    pub fn materials_of(gltf: &Gltf) -> Result<Vec<Material>, Error> {
        load::materials(gltf)
    }

    /// Makes the eyes follow a point in the world, such as the camera. Has no
    /// effect if the avatar does not define its gaze.
    pub fn look_at_point(&mut self, point: glam::Vec3) {
        if let Some(look_at) = &mut self.look_at {
            look_at.gaze = Gaze::Point(point);
        }
    }

    /// Advances the avatar by `dt` seconds. Call it once per frame, after
    /// changing the pose and expressions.
    pub fn update(&mut self, dt: f32) {
        #[cfg(feature = "limbs")]
        self.update_on(dt, |_| None);
        #[cfg(not(feature = "limbs"))]
        {
            let dt = self.begin_update(dt);
            self.finish_update(dt, None);
        }
    }

    /// Like [`Vrm::update`], for avatars with planted feet ([`Limbs::feet`]) on
    /// ground that is not flat. `ground` gets a point at a foot and returns the
    /// ground under it, such as a stair or a slope. With `None`, the floor is as
    /// high as the avatar's [`Placement`].
    #[cfg(feature = "limbs")]
    pub fn update_on(&mut self, dt: f32, ground: impl Fn(glam::Vec3) -> Option<Ground>) {
        let dt = self.begin_update(dt);
        let mut glance = None;
        let mut stir = None;
        if let Some(life) = &mut self.life {
            self.nodes.update_all();
            let (body, eyes) = life.update(&self.nodes, &self.humanoid, self.look_at.as_ref(), dt);
            (stir, glance) = (Some(body), Some(eyes));
            if let Some(blinking) = self.expressions.blinking.as_mut().filter(|_| life.blinks()) {
                blinking.blink();
            }
        }
        if self.humanoid.apply_pose {
            self.limbs.update(&mut self.nodes, &self.humanoid, dt, &ground, stir.as_ref());
        }
        self.finish_update(dt, glance);
    }

    /// Applies the pose, and returns the seconds to advance by.
    fn begin_update(&mut self, dt: f32) -> f32 {
        if self.humanoid.apply_pose {
            self.humanoid.apply(&mut self.nodes);
        }
        if dt.is_finite() { dt.max(0.0) } else { 0.0 }
    }

    /// Moves everything that follows from the pose. `glance` is added to the gaze.
    fn finish_update(&mut self, dt: f32, glance: Option<glam::Vec2>) {
        if let Some(look_at) = &mut self.look_at {
            if look_at.is_active() || glance.is_some() {
                self.nodes.update_all();
                look_at.update(&mut self.nodes, &mut self.humanoid, &mut self.expressions, glance, dt);
            }
        }
        self.expressions.update(dt, &self.materials);
        self.constraints.update(&mut self.nodes);
        self.springs.update(&mut self.nodes, &self.constraints, dt);
    }

    /// Stops all swinging at once. Call it after moving the avatar somewhere
    /// else in one jump, so that its hair does not whip around. Planted feet land
    /// at the new place at once, and hands are at their goals.
    pub fn reset_springs(&mut self) {
        if self.humanoid.apply_pose {
            self.humanoid.apply(&mut self.nodes);
            #[cfg(feature = "limbs")]
            {
                self.limbs.reset();
                self.limbs.update(&mut self.nodes, &self.humanoid, 0.0, &|_| None, None);
                // The avatar may have moved onto stairs.
                self.limbs.forget_ground();
            }
        }
        self.constraints.update(&mut self.nodes);
        self.springs.reset(&mut self.nodes, &self.constraints);
    }

    /// Like [`Vrm::reset_springs`], but also lets hair and clothes sink to where
    /// they hang with gravity, so that a new avatar appears without swinging.
    pub fn settle_springs(&mut self) {
        self.reset_springs();
        for _ in 0..180 {
            self.springs.update(&mut self.nodes, &self.constraints, 1.0 / 60.0);
            if self.springs.is_asleep() {
                break;
            }
        }
    }
}
