//! Hair and clothes that swing, and what they bump into.

use oxivrm::{Bone, Shape, Vrm, glam::Vec3};
use wasm_bindgen::prelude::*;

use crate::{
    Avatar, error,
    values::{get, list, number, object, place, three},
};

/// Swinging hair and clothes. A strand is a bone and everything that swings below it.
#[wasm_bindgen]
impl Avatar {
    /// The names of the bones that swing, as the file calls them. Those without a name have "". Their places
    /// here are the numbers of the strands.
    #[wasm_bindgen(getter, js_name = swingingBones)]
    pub fn swinging_bones(&self) -> Vec<String> {
        let vrm = &self.0.borrow().vrm;
        let name = |joint: &oxivrm::Joint| vrm.nodes[joint.node].name.clone().unwrap_or_default();
        vrm.springs.joints().iter().map(name).collect()
    }

    /// For each of `swingingBones`, its place in `nodeNames`.
    #[cfg(feature = "nodes")]
    #[wasm_bindgen(getter, js_name = swingingNodes)]
    pub fn swinging_nodes(&self) -> Vec<u32> {
        self.0.borrow().vrm.springs.joints().iter().map(|joint| joint.node as u32).collect()
    }

    /// How many balls, capsules and planes the file has for hair and clothes to bump into, on the avatar's
    /// own body.
    #[wasm_bindgen(getter, js_name = colliderCount)]
    pub fn collider_count(&self) -> usize {
        self.0.borrow().vrm.springs.colliders.len()
    }

    /// `Avatar.getSwing` in index.d.ts.
    #[wasm_bindgen(js_name = getSwing, skip_typescript)]
    pub fn get_swing(&self, which: &JsValue) -> JsValue {
        let vrm = &self.0.borrow().vrm;
        let (joints, name) = (vrm.springs.joints(), which.as_string());
        let named = || {
            let name = name.as_deref()?;
            joints.iter().position(|joint| vrm.nodes[joint.node].name.as_deref() == Some(name))
        };
        let Some(found) = place(which, joints.len()).or_else(named) else { return JsValue::UNDEFINED };
        let joint = &joints[found];
        let settings = joint.settings;
        object([
            ("stiffness", settings.stiffness.into()),
            ("gravity", settings.gravity_power.into()),
            ("gravityDirection", list(settings.gravity_direction.to_array())),
            ("drag", settings.drag.into()),
            ("radius", settings.hit_radius.into()),
            ("weight", settings.weight.into()),
        ])
    }

    /// `Avatar.setSwing` in index.d.ts.
    #[wasm_bindgen(js_name = setSwing, skip_typescript)]
    pub fn set_swing(&self, settings: &JsValue, which: &JsValue) -> Result<bool, JsError> {
        let direction = get(settings, "gravityDirection");
        let direction = direction.map(|d| three(&d)).transpose()?.map(Vec3::from);
        let vrm = &mut self.0.borrow_mut().vrm;
        let chosen = below(vrm, which);
        for (joint, _) in vrm.springs.settings_mut().zip(&chosen).filter(|(_, chosen)| **chosen) {
            let parts = [
                ("stiffness", &mut joint.stiffness),
                ("gravity", &mut joint.gravity_power),
                ("drag", &mut joint.drag),
                ("radius", &mut joint.hit_radius),
                ("weight", &mut joint.weight),
            ];
            for (key, part) in parts {
                *part = number(settings, key).unwrap_or(*part);
            }
            joint.gravity_direction = direction.unwrap_or(joint.gravity_direction);
        }
        Ok(chosen.contains(&true))
    }

    /// `Avatar.nearestStrand` in index.d.ts.
    #[wasm_bindgen(js_name = nearestStrand, skip_typescript)]
    pub fn nearest_strand(&self, x: f32, y: f32, z: f32, within: &JsValue) -> JsValue {
        let vrm = &self.0.borrow().vrm;
        let (point, chosen) = (Vec3::new(x, y, z), below(vrm, within));
        let found = vrm.springs.nearest_joint_among(&vrm.nodes, point, |strand| chosen[strand]);
        let Some((strand, distance)) = found else { return JsValue::UNDEFINED };
        let name = vrm.nodes[vrm.springs.joints()[strand].node].name.as_deref();
        object([
            ("strand", (strand as u32).into()),
            ("bone", name.map_or(JsValue::UNDEFINED, Into::into)),
            ("distance", distance.into()),
        ])
    }

    /// Holds a strand from `nearestStrand` at a point in the world. The bones above it follow.
    /// Call it again to move the point.
    #[wasm_bindgen(js_name = holdStrand)]
    pub fn hold_strand(&self, strand: usize, x: f32, y: f32, z: f32) {
        self.0.borrow_mut().vrm.springs.grab(strand, Vec3::new(x, y, z));
    }

    /// Lets go of a strand, which then swings back.
    #[wasm_bindgen(js_name = dropStrand)]
    pub fn drop_strand(&self, strand: usize) {
        self.0.borrow_mut().vrm.springs.release(strand);
    }

    /// Pushes hair and clothes around a point in the world, for a poke or a pat. The speed is in
    /// meters per second and fades out toward `radius`.
    #[allow(clippy::too_many_arguments)]
    pub fn push(&self, x: f32, y: f32, z: f32, radius: f32, speed_x: f32, speed_y: f32, speed_z: f32) {
        let speed = Vec3::new(speed_x, speed_y, speed_z);
        self.0.borrow_mut().vrm.springs.push(Vec3::new(x, y, z), radius, speed);
    }

    /// `Avatar.setSwingMotion` in index.d.ts.
    #[wasm_bindgen(js_name = setSwingMotion, skip_typescript)]
    pub fn set_swing_motion(&self, settings: &JsValue) {
        let springs = &mut self.0.borrow_mut().vrm.springs;
        let parts = [
            ("travel", &mut springs.influence),
            ("travelSpeed", &mut springs.max_speed),
            ("jump", &mut springs.teleport_distance),
            ("bodySpeed", &mut springs.max_body_speed),
            ("fadeSpeed", &mut springs.max_fade_speed),
        ];
        for (key, part) in parts {
            *part = number(settings, key).filter(|value| !value.is_nan()).unwrap_or(*part);
        }
        if let Some(whole) = get(settings, "wholeBones") {
            springs.whole_bones = whole.is_truthy();
        }
    }

    /// `Avatar.setObstacles` in index.d.ts.
    #[wasm_bindgen(js_name = setObstacles, skip_typescript)]
    pub fn set_obstacles(&self, obstacles: Vec<JsValue>) -> Result<(), JsError> {
        let shapes = obstacles.iter().map(shape).collect::<Result<_, _>>()?;
        self.0.borrow_mut().vrm.springs.obstacles = shapes;
        Ok(())
    }

    /// Lets hair and clothes hang still in the next picture, for an avatar that was moved or posed
    /// while nobody saw it. That picture takes a little longer.
    #[wasm_bindgen(js_name = settleSwing)]
    pub fn settle_swing(&self) {
        self.0.borrow_mut().vrm.springs.settle();
    }
}

/// For each strand, whether it is the one that is meant or hangs below it: a strand by its number, a VRM
/// bone, or else a node by its name. Without `which`, all are.
fn below(vrm: &Vrm, which: &JsValue) -> Vec<bool> {
    let joints = vrm.springs.joints();
    if which.is_undefined() || which.is_null() {
        return vec![true; joints.len()];
    }
    let tops: Vec<usize> = match which.as_string() {
        None => place(which, joints.len()).map(|strand| joints[strand].node).into_iter().collect(),
        // First, because meshes are often called "head" too.
        Some(name) => match Bone::from_name(&name).and_then(|bone| vrm.humanoid.node(bone)) {
            Some(node) => vec![node],
            None => {
                let is_named = |node: &usize| vrm.nodes[*node].name.as_ref() == Some(&name);
                (0..vrm.nodes.len()).filter(is_named).collect()
            }
        },
    };
    let is_below = |node: usize| {
        std::iter::successors(Some(node), |node| vrm.nodes[*node].parent()).any(|node| tops.contains(&node))
    };
    joints.iter().map(|joint| is_below(joint.node)).collect()
}

/// Reads an `Obstacle` of index.d.ts.
fn shape(obstacle: &JsValue) -> Result<Shape, JsError> {
    let point = |key| -> Result<Option<Vec3>, JsError> {
        let Some(value) = get(obstacle, key) else { return Ok(None) };
        let point = Vec3::from(three(&value)?);
        if point.is_finite() { Ok(Some(point)) } else { Err(error("a number for an obstacle is not finite")) }
    };
    if let (Some(offset), Some(normal)) = (point("point")?, point("normal")?) {
        if normal == Vec3::ZERO {
            return Err(error("the normal of an obstacle has no direction"));
        }
        return Ok(Shape::Plane { offset, normal });
    }
    let radius = number(obstacle, "radius").filter(|radius| *radius >= 0.0 && radius.is_finite());
    let inside = get(obstacle, "inside").is_some_and(|inside| inside.is_truthy());
    match (point("center")?, point("from")?, point("to")?, radius) {
        (Some(offset), _, _, Some(radius)) => Ok(Shape::Sphere { offset, radius, inside }),
        (_, Some(offset), Some(tail), Some(radius)) => Ok(Shape::Capsule { offset, tail, radius, inside }),
        _ => Err(error("an obstacle needs center and radius, or from, to and radius, or point and normal")),
    }
}
