//! Humanoid bones and the normalized pose.

use glam::{Mat4, Quat, Vec3};

use crate::node::Nodes;

macro_rules! bones {
    ($($bone:ident $name:literal $(< $parent:ident)?,)*) => {
        /// A humanoid bone, named as in VRM 1.0.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[allow(missing_docs)]
        pub enum Bone { $($bone,)* }

        impl Bone {
            /// Every bone, parents before children.
            pub const ALL: [Bone; Bone::COUNT] = [$(Bone::$bone,)*];
            /// Number of humanoid bones.
            pub const COUNT: usize = [$($name,)*].len();

            /// The VRM 1.0 name, such as `leftUpperArm`.
            pub fn name(self) -> &'static str {
                match self { $(Bone::$bone => $name,)* }
            }

            /// Looks a bone up by its VRM 1.0 name.
            pub fn from_name(name: &str) -> Option<Bone> {
                match name { $($name => Some(Bone::$bone),)* _ => None }
            }

            /// The parent in the full humanoid. An avatar may lack optional
            /// bones, such as `UpperChest`.
            pub const fn parent(self) -> Option<Bone> {
                match self { $(Bone::$bone => bones!(@ $($parent)?),)* }
            }
        }
    };
    (@ $parent:ident) => { Some(Bone::$parent) };
    (@) => { None };
}

bones! {
    Hips "hips",
    Spine "spine" < Hips,
    Chest "chest" < Spine,
    UpperChest "upperChest" < Chest,
    Neck "neck" < UpperChest,
    Head "head" < Neck,
    LeftEye "leftEye" < Head,
    RightEye "rightEye" < Head,
    Jaw "jaw" < Head,
    LeftUpperLeg "leftUpperLeg" < Hips,
    LeftLowerLeg "leftLowerLeg" < LeftUpperLeg,
    LeftFoot "leftFoot" < LeftLowerLeg,
    LeftToes "leftToes" < LeftFoot,
    RightUpperLeg "rightUpperLeg" < Hips,
    RightLowerLeg "rightLowerLeg" < RightUpperLeg,
    RightFoot "rightFoot" < RightLowerLeg,
    RightToes "rightToes" < RightFoot,
    LeftShoulder "leftShoulder" < UpperChest,
    LeftUpperArm "leftUpperArm" < LeftShoulder,
    LeftLowerArm "leftLowerArm" < LeftUpperArm,
    LeftHand "leftHand" < LeftLowerArm,
    RightShoulder "rightShoulder" < UpperChest,
    RightUpperArm "rightUpperArm" < RightShoulder,
    RightLowerArm "rightLowerArm" < RightUpperArm,
    RightHand "rightHand" < RightLowerArm,
    LeftThumbMetacarpal "leftThumbMetacarpal" < LeftHand,
    LeftThumbProximal "leftThumbProximal" < LeftThumbMetacarpal,
    LeftThumbDistal "leftThumbDistal" < LeftThumbProximal,
    LeftIndexProximal "leftIndexProximal" < LeftHand,
    LeftIndexIntermediate "leftIndexIntermediate" < LeftIndexProximal,
    LeftIndexDistal "leftIndexDistal" < LeftIndexIntermediate,
    LeftMiddleProximal "leftMiddleProximal" < LeftHand,
    LeftMiddleIntermediate "leftMiddleIntermediate" < LeftMiddleProximal,
    LeftMiddleDistal "leftMiddleDistal" < LeftMiddleIntermediate,
    LeftRingProximal "leftRingProximal" < LeftHand,
    LeftRingIntermediate "leftRingIntermediate" < LeftRingProximal,
    LeftRingDistal "leftRingDistal" < LeftRingIntermediate,
    LeftLittleProximal "leftLittleProximal" < LeftHand,
    LeftLittleIntermediate "leftLittleIntermediate" < LeftLittleProximal,
    LeftLittleDistal "leftLittleDistal" < LeftLittleIntermediate,
    RightThumbMetacarpal "rightThumbMetacarpal" < RightHand,
    RightThumbProximal "rightThumbProximal" < RightThumbMetacarpal,
    RightThumbDistal "rightThumbDistal" < RightThumbProximal,
    RightIndexProximal "rightIndexProximal" < RightHand,
    RightIndexIntermediate "rightIndexIntermediate" < RightIndexProximal,
    RightIndexDistal "rightIndexDistal" < RightIndexIntermediate,
    RightMiddleProximal "rightMiddleProximal" < RightHand,
    RightMiddleIntermediate "rightMiddleIntermediate" < RightMiddleProximal,
    RightMiddleDistal "rightMiddleDistal" < RightMiddleIntermediate,
    RightRingProximal "rightRingProximal" < RightHand,
    RightRingIntermediate "rightRingIntermediate" < RightRingProximal,
    RightRingDistal "rightRingDistal" < RightRingIntermediate,
    RightLittleProximal "rightLittleProximal" < RightHand,
    RightLittleIntermediate "rightLittleIntermediate" < RightLittleProximal,
    RightLittleDistal "rightLittleDistal" < RightLittleIntermediate,
}

impl Bone {
    /// Bones every avatar must have.
    pub const REQUIRED: [Bone; 15] = [
        Bone::Hips,
        Bone::Spine,
        Bone::Head,
        Bone::LeftUpperLeg,
        Bone::LeftLowerLeg,
        Bone::LeftFoot,
        Bone::RightUpperLeg,
        Bone::RightLowerLeg,
        Bone::RightFoot,
        Bone::LeftUpperArm,
        Bone::LeftLowerArm,
        Bone::LeftHand,
        Bone::RightUpperArm,
        Bone::RightLowerArm,
        Bone::RightHand,
    ];
}

#[derive(Debug, Clone, Copy)]
struct Rest {
    node: usize,
    rotation: Quat,
    parent_rotation: Quat,
    position: Vec3,
}

impl Rest {
    fn world_rotation(&self) -> Quat {
        self.parent_rotation * self.rotation
    }
}

/// The avatar's skeleton and its pose.
///
/// The pose is *normalized*: it describes a T-pose skeleton whose bones all
/// have the same axes as the avatar (+X to its left, +Y up, +Z forward). The
/// same rotations therefore give the same pose on every avatar, whatever axes
/// its artist gave the real bones.
#[derive(Debug, Clone)]
pub struct Humanoid {
    /// Copy the pose onto the avatar in [`crate::Vrm::update`]. Turn this off
    /// to drive the bone nodes yourself.
    pub apply_pose: bool,
    rest: [Option<Rest>; Bone::COUNT],
    pose: [Quat; Bone::COUNT],
    hips_position: Vec3,
    hips_parent_inverse: Mat4,
}

impl Humanoid {
    /// `nodes` must be at rest, with the default placement.
    pub(crate) fn new(nodes: &Nodes, bones: &[(Bone, usize)]) -> Self {
        let mut rest = [None; Bone::COUNT];
        for &(bone, node) in bones {
            rest[bone as usize] = Some(Rest {
                node,
                rotation: nodes[node].rotation,
                parent_rotation: nodes.parent_world(node).1,
                position: nodes.position(node),
            });
        }
        let hips = rest[Bone::Hips as usize];
        let parent = hips.map_or(Mat4::IDENTITY, |hips: Rest| nodes.parent_world(hips.node).0);
        Self {
            apply_pose: true,
            rest,
            pose: [Quat::IDENTITY; Bone::COUNT],
            hips_position: hips.map_or(Vec3::ZERO, |hips| hips.position),
            hips_parent_inverse: match parent.determinant() {
                d if d.abs() > 1e-20 => parent.inverse(),
                _ => Mat4::IDENTITY,
            },
        }
    }

    /// The node of a bone, or `None` if the avatar lacks it.
    pub fn node(&self, bone: Bone) -> Option<usize> {
        self.rest[bone as usize].map(|rest| rest.node)
    }

    /// Position of a bone in the T-pose, in meters from the avatar's origin.
    pub fn rest_position(&self, bone: Bone) -> Option<Vec3> {
        self.rest[bone as usize].map(|rest| rest.position)
    }

    /// Where a bone is in the world as of the last update, and how it is turned
    /// away from the T-pose of an avatar that faces +Z. Unlike the rotation of the
    /// bone's node, this means the same on every avatar. If the avatar lacks the
    /// bone, this is the nearest one above it.
    pub fn world(&self, nodes: &Nodes, bone: Bone) -> Option<(Vec3, Quat)> {
        let mut bones = std::iter::successors(Some(bone), |b| b.parent());
        let rest = bones.find_map(|b| self.rest[b as usize])?;
        let rotation = nodes[rest.node].world_rotation() * rest.world_rotation().inverse();
        Some((nodes.position(rest.node), rotation.normalize()))
    }

    /// Turns the axes of a bone's node into those of the avatar.
    pub(crate) fn rest_rotation(&self, bone: Bone) -> Option<Quat> {
        self.rest[bone as usize].map(|rest| rest.world_rotation())
    }

    /// The normalized rotation of a bone.
    pub fn rotation(&self, bone: Bone) -> Quat {
        self.pose[bone as usize]
    }

    /// Sets the normalized rotation of a bone, relative to its parent bone.
    /// Rotating a bone that the avatar lacks has no effect.
    pub fn set_rotation(&mut self, bone: Bone, rotation: Quat) {
        self.pose[bone as usize] = crate::node::normalized(rotation);
    }

    /// The normalized rotation of a bone in the world, as of the last update of
    /// the nodes. The identity is the T-pose of an avatar that faces +Z.
    #[cfg(feature = "limbs")]
    pub(crate) fn world_rotation(&self, bone: Bone, nodes: &Nodes) -> Quat {
        self.rest[bone as usize].map_or(nodes.placement.rotation, |rest| {
            (nodes[rest.node].world_rotation() * (rest.parent_rotation * rest.rotation).inverse()).normalize()
        })
    }

    /// Position of the hips, in meters from the avatar's origin.
    pub fn hips_position(&self) -> Vec3 {
        self.hips_position
    }

    /// Moves the hips. Start from [`Humanoid::rest_position`] to crouch or sway.
    pub fn set_hips_position(&mut self, position: Vec3) {
        self.hips_position = position;
    }

    /// Returns to the T-pose.
    pub fn reset_pose(&mut self) {
        self.pose = [Quat::IDENTITY; Bone::COUNT];
        self.hips_position = self.rest_position(Bone::Hips).unwrap_or_default();
    }

    pub(crate) fn apply(&self, nodes: &mut Nodes) {
        for bone in Bone::ALL {
            self.apply_bone(bone, nodes);
        }
        if let Some(hips) = self.node(Bone::Hips) {
            nodes[hips].translation = self.hips_parent_inverse.transform_point3(self.hips_position);
        }
    }

    pub(crate) fn apply_bone(&self, bone: Bone, nodes: &mut Nodes) {
        if let Some(rest) = self.rest[bone as usize] {
            let parent = rest.parent_rotation;
            let local = parent.inverse() * self.pose[bone as usize] * parent * rest.rotation;
            nodes[rest.node].rotation = local.normalize();
        }
    }
}
