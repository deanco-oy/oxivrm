//! Hair and clothes that swing, and what they bump into.

use oxivrm::{Shape, glam::Vec3};
use wasm_bindgen::prelude::*;

use crate::{
    Avatar, error,
    values::{get, list, number, object, three},
};

/// Swinging hair and clothes. A strand is a bone and everything that swings below it.
#[wasm_bindgen]
impl Avatar {
    /// The names of the bones that swing, as the file calls them.
    #[wasm_bindgen(getter, js_name = swingingBones)]
    pub fn swinging_bones(&self) -> Vec<String> {
        let vrm = &self.0.borrow().vrm;
        vrm.springs.joints().iter().filter_map(|joint| vrm.nodes[joint.node].name.clone()).collect()
    }

    /// `Avatar.getSwing` in index.d.ts.
    #[wasm_bindgen(js_name = getSwing, skip_typescript)]
    pub fn get_swing(&self, bone: &str) -> JsValue {
        let vrm = &self.0.borrow().vrm;
        let found = |joint: &&oxivrm::Joint| vrm.nodes[joint.node].name.as_deref() == Some(bone);
        let Some(joint) = vrm.springs.joints().iter().find(found) else { return JsValue::UNDEFINED };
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
    pub fn set_swing(&self, settings: &JsValue, bone: Option<String>) -> Result<bool, JsError> {
        let direction = get(settings, "gravityDirection");
        let direction = direction.map(|d| three(&d)).transpose()?.map(Vec3::from);
        let vrm = &mut self.0.borrow_mut().vrm;
        let nodes = &vrm.nodes;
        let is_below = |node: usize| {
            let mut above = std::iter::successors(Some(node), |node| nodes[*node].parent());
            bone.is_none() || above.any(|node| nodes[node].name == bone)
        };
        let chosen: Vec<bool> = vrm.springs.joints().iter().map(|joint| is_below(joint.node)).collect();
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
    pub fn nearest_strand(&self, x: f32, y: f32, z: f32) -> JsValue {
        let vrm = &self.0.borrow().vrm;
        let Some((strand, distance)) = vrm.springs.nearest_joint(&vrm.nodes, Vec3::new(x, y, z)) else {
            return JsValue::UNDEFINED;
        };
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
