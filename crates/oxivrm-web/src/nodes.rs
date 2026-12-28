//! For pages that move the whole skeleton themselves.

use oxivrm::{
    Bone, Vrm,
    glam::{Quat, Vec3},
};
use wasm_bindgen::prelude::*;

use crate::{Avatar, avatar::Character, error, values::place};

/// How many numbers `poseNodes` gets for each node: its position, rotation and scale.
const PARTS: usize = 10;

/// The skeleton as the file has it and as the page wants it.
pub(crate) struct Posed {
    rest: Vec<[f32; PARTS]>,
    /// Where all of it is then, of an avatar that was not placed anywhere.
    rest_world: Vec<(Vec3, Quat)>,
    /// What `poseNodes` got.
    pose: Option<Vec<[f32; PARTS]>>,
}

fn read(vrm: &Vrm) -> Vec<[f32; PARTS]> {
    let node = |node: &oxivrm::Node| {
        let ([x, y, z], [a, b, c, d]) = (node.translation.to_array(), node.rotation.to_array());
        let [sx, sy, sz] = node.scale.to_array();
        [x, y, z, a, b, c, d, sx, sy, sz]
    };
    vrm.nodes.iter().map(node).collect()
}

fn write(vrm: &mut Vrm, values: &[[f32; PARTS]]) {
    for (i, &[x, y, z, a, b, c, d, sx, sy, sz]) in values.iter().enumerate() {
        turn(vrm, i, Quat::from_xyzw(a, b, c, d));
        vrm.nodes[i].translation = Vec3::new(x, y, z);
        vrm.nodes[i].scale = Vec3::new(sx, sy, sz);
    }
}

/// Hair and clothes swing around the rotation that they get here.
fn turn(vrm: &mut Vrm, node: usize, rotation: Quat) {
    let rotation = if rotation.length_squared() > 0.0 { rotation.normalize() } else { Quat::IDENTITY };
    vrm.nodes[node].rotation = rotation;
    let swings: Vec<bool> = vrm.springs.joints().iter().map(|joint| joint.node == node).collect();
    for (joint, _) in vrm.springs.settings_mut().zip(swings).filter(|(_, swings)| *swings) {
        joint.pose = Some(rotation);
    }
}

/// Finds a node by its place, as a VRM bone, or by its name.
fn find(vrm: &Vrm, node: &JsValue) -> Option<usize> {
    let Some(name) = node.as_string() else { return place(node, vrm.nodes.len()) };
    // Bones come first, because meshes are often called "head" too.
    let bone = Bone::from_name(&name).and_then(|bone| vrm.humanoid.node(bone));
    bone.or_else(|| vrm.nodes.iter().position(|node| node.name.as_ref() == Some(&name)))
}

impl Posed {
    /// `vrm` must be as it was loaded.
    pub fn new(vrm: &Vrm) -> Self {
        let world = |node: &oxivrm::Node| (node.world().w_axis.truncate(), node.world_rotation());
        Self { rest: read(vrm), rest_world: vrm.nodes.iter().map(world).collect(), pose: None }
    }

    /// Does it again in every frame, because gaze and constraints change the nodes afterwards.
    pub fn apply(&self, vrm: &mut Vrm) {
        if let Some(pose) = &self.pose {
            write(vrm, pose);
        }
    }
}

#[wasm_bindgen]
impl Avatar {
    /// The names of all nodes of the skeleton, in the order of the file. Nodes without a name have "".
    #[wasm_bindgen(getter, js_name = nodeNames)]
    pub fn node_names(&self) -> Vec<String> {
        self.0.borrow().vrm.nodes.iter().map(|node| node.name.clone().unwrap_or_default()).collect()
    }

    /// For each of `nodeNames`, the place in that list of the node above it, or -1 for those at the top.
    #[wasm_bindgen(getter, js_name = nodeParents)]
    pub fn node_parents(&self) -> Vec<i32> {
        let vrm = &self.0.borrow().vrm;
        vrm.nodes.iter().map(|node| node.parent().map_or(-1, |parent| parent as i32)).collect()
    }

    /// `Avatar.nodePosition` in index.d.ts.
    #[wasm_bindgen(js_name = nodePosition, skip_typescript)]
    pub fn node_position(&self, node: &JsValue) -> Option<Vec<f32>> {
        let vrm = &self.0.borrow().vrm;
        Some(vrm.nodes[find(vrm, node)?].world().w_axis.truncate().to_array().to_vec())
    }

    /// `Avatar.nodeRotation` in index.d.ts.
    #[wasm_bindgen(js_name = nodeRotation, skip_typescript)]
    pub fn node_rotation(&self, node: &JsValue) -> Option<Vec<f32>> {
        let vrm = &self.0.borrow().vrm;
        Some(vrm.nodes[find(vrm, node)?].world_rotation().to_array().to_vec())
    }

    /// `Avatar.nodeRestPosition` in index.d.ts.
    #[wasm_bindgen(js_name = nodeRestPosition, skip_typescript)]
    pub fn node_rest_position(&self, node: &JsValue) -> Option<Vec<f32>> {
        let Character { vrm, posed, .. } = &*self.0.borrow();
        Some(posed.rest_world[find(vrm, node)?].0.to_array().to_vec())
    }

    /// `Avatar.nodeRestRotation` in index.d.ts.
    #[wasm_bindgen(js_name = nodeRestRotation, skip_typescript)]
    pub fn node_rest_rotation(&self, node: &JsValue) -> Option<Vec<f32>> {
        let Character { vrm, posed, .. } = &*self.0.borrow();
        Some(posed.rest_world[find(vrm, node)?].1.to_array().to_vec())
    }

    /// Moves the whole skeleton, for pages that have their own animations. For each of `nodeNames`,
    /// `values` has ten numbers: the position, the rotation as a quaternion and the scale, relative
    /// to the node above and in the axes of the file. They stay until the next call.
    ///
    /// Meanwhile `play`, `setBone`, `plantFeet`, `reach` and breathing do nothing. Expressions work, and
    /// gaze and swinging come on top: `lookFreely` and `setSwing` with `weight: 0` turn them off. Without
    /// `values`, the avatar is as in the file again and the animations go on.
    #[wasm_bindgen(js_name = poseNodes)]
    pub fn pose_nodes(&self, values: Option<Vec<f32>>) -> Result<(), JsError> {
        let Character { vrm, posed, .. } = &mut *self.0.borrow_mut();
        let Some(values) = values else {
            if posed.pose.take().is_some() {
                write(vrm, &posed.rest);
                vrm.humanoid.apply_pose = true;
            }
            return Ok(());
        };
        let (nodes, rest) = values.as_chunks::<PARTS>();
        let count = posed.rest.len();
        if nodes.len() != count || !rest.is_empty() {
            return Err(error(format!(
                "{count} nodes need {} numbers and not {}",
                count * PARTS,
                values.len()
            )));
        }
        if values.iter().any(|value| !value.is_finite()) {
            return Err(error("a number for the skeleton is not finite"));
        }
        posed.pose = Some(nodes.to_vec());
        vrm.humanoid.apply_pose = false;
        posed.apply(vrm);
        Ok(())
    }

    /// Turns a part that is no VRM bone, such as an ear, a tail or a wing, as a quaternion away from how
    /// the file has it. It stays until the next call. If it swings, it swings around that. Returns false
    /// if there is no such node, and throws if it is a bone, which `setBone` turns.
    #[wasm_bindgen(js_name = turnNode)]
    pub fn turn_node(&self, name: &str, x: f32, y: f32, z: f32, w: f32) -> Result<bool, JsError> {
        let Character { vrm, posed, .. } = &mut *self.0.borrow_mut();
        let Some(node) = vrm.nodes.iter().position(|node| node.name.as_deref() == Some(name)) else {
            return Ok(false);
        };
        if let Some(bone) = Bone::ALL.into_iter().find(|bone| vrm.humanoid.node(*bone) == Some(node)) {
            return Err(error(format!("{name} is the bone {}, so use setBone", bone.name())));
        }
        let [_, _, _, a, b, c, d, ..] = posed.rest[node];
        turn(vrm, node, Quat::from_xyzw(a, b, c, d) * Quat::from_xyzw(x, y, z, w));
        Ok(true)
    }
}
