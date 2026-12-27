use std::{cell::RefCell, rc::Rc};

use oxivrm::{
    Animator, Blend, Blinking, Bone, Event, Expression, Follow, Gaze, Mask, MorphBind, Override, Play,
    Repeat, SpecVersion, Vrm,
    glam::{Quat, Vec3},
};
use wasm_bindgen::prelude::*;

use crate::{
    Motion, error,
    values::{number, object},
};

/// An avatar and everything that moves it.
pub(crate) struct Character {
    /// Tells it from the others of its viewer.
    pub key: u32,
    pub vrm: Vrm,
    pub animator: Animator,
    /// The bones that the page changed for this frame, and how they were before.
    adjusted: Vec<(Bone, Quat)>,
    /// The same for the place of the hips.
    adjusted_hips: Option<Vec3>,
    /// `None` after the graphics card was reset, until the file is read again.
    pub model: Option<oxivrm_wgpu::Avatar>,
    /// In the T-pose.
    height: f32,
    /// How high it goes with hanging arms, for the camera.
    peak: f32,
    warnings: Vec<String>,
    #[cfg(feature = "nodes")]
    pub posed: crate::nodes::Posed,
    #[cfg(feature = "props")]
    pub top: Option<oxivrm::Mount>,
    #[cfg(feature = "touch")]
    pub body: Option<oxivrm::Body>,
    #[cfg(feature = "record")]
    pub recorder: Option<oxivrm::Recorder>,
    #[cfg(feature = "lines")]
    pub shows_physics: bool,
}

impl Character {
    /// Undoes what the page changed in the last frame, and moves the animations on.
    pub fn animate(&mut self, seconds: f32) {
        for (bone, rotation) in self.adjusted.drain(..) {
            self.vrm.humanoid.set_rotation(bone, rotation);
        }
        if let Some(hips) = self.adjusted_hips.take() {
            self.vrm.humanoid.set_hips_position(hips);
        }
        self.animator.update(seconds, &mut self.vrm);
        #[cfg(feature = "nodes")]
        self.posed.apply(&mut self.vrm);
    }
}

/// What only the file tells about an avatar.
#[derive(Default)]
pub(crate) struct Extras {
    /// Where a hat goes.
    #[cfg(feature = "props")]
    pub top: Option<oxivrm::Mount>,
    #[cfg(feature = "touch")]
    pub body: Option<oxivrm::Body>,
}

/// An avatar that a `Viewer` shows.
#[wasm_bindgen]
pub struct Avatar(pub(crate) Rc<RefCell<Character>>);

impl Avatar {
    pub(crate) fn new(key: u32, mut vrm: Vrm, model: oxivrm_wgpu::Avatar, extras: Extras) -> Self {
        let height = model.bounds(&vrm).map_or(0.0, |(_, high)| high.y);
        #[cfg(feature = "nodes")]
        let posed = crate::nodes::Posed::new(&vrm);
        let mut animator = Animator::new();
        // Arms hang down while nothing plays.
        for (bone, angle) in [(Bone::LeftUpperArm, -1.25), (Bone::RightUpperArm, 1.25)] {
            let rotation = Quat::from_rotation_z(angle);
            animator.set_base_rotation(bone, rotation);
            vrm.humanoid.set_rotation(bone, rotation);
        }
        if let Some(look_at) = &mut vrm.look_at {
            look_at.follow = Some(Follow::default());
        }
        vrm.update(0.0);
        vrm.settle_springs();
        let peak = model.bounds(&vrm).map_or(height, |(_, high)| high.y.min(height));
        let warnings = vrm.warnings.iter().chain(&model.warnings).cloned().collect();
        let _ = &extras;
        Self(Rc::new(RefCell::new(Character {
            key,
            vrm,
            animator,
            adjusted: Vec::new(),
            adjusted_hips: None,
            model: Some(model),
            height,
            peak,
            warnings,
            #[cfg(feature = "nodes")]
            posed,
            #[cfg(feature = "props")]
            top: extras.top,
            #[cfg(feature = "touch")]
            body: extras.body,
            #[cfg(feature = "record")]
            recorder: None,
            #[cfg(feature = "lines")]
            shows_physics: false,
        })))
    }
}

#[wasm_bindgen]
impl Avatar {
    /// Tells it from everything else in its viewer.
    #[wasm_bindgen(getter, skip_typescript)]
    pub fn key(&self) -> u32 {
        self.0.borrow().key
    }

    /// The avatar's name in its file.
    #[wasm_bindgen(getter)]
    pub fn name(&self) -> String {
        self.0.borrow().vrm.meta.name.clone()
    }

    /// Who made it.
    #[wasm_bindgen(getter)]
    pub fn authors(&self) -> Vec<String> {
        self.0.borrow().vrm.meta.authors.clone()
    }

    /// From the floor to the highest point, in meters, standing at normal size. Includes hair,
    /// hats and what expressions can move up. Use it to aim the camera.
    #[wasm_bindgen(getter)]
    pub fn height(&self) -> f32 {
        self.0.borrow().height
    }

    /// The VRM version of the file: "0.x" or "1.0".
    #[wasm_bindgen(getter, js_name = vrmVersion)]
    pub fn vrm_version(&self) -> String {
        match self.0.borrow().vrm.version {
            SpecVersion::V0 => "0.x",
            SpecVersion::V1 => "1.0",
        }
        .into()
    }

    /// The license and permissions as JSON, exactly as the file has them.
    #[wasm_bindgen(getter, js_name = metaJson)]
    pub fn meta_json(&self) -> String {
        self.0.borrow().vrm.meta.source.to_string()
    }

    /// Problems in the file that were worked around.
    #[wasm_bindgen(getter)]
    pub fn warnings(&self) -> Vec<String> {
        self.0.borrow().warnings.clone()
    }

    /// Bytes of GPU memory it uses.
    #[wasm_bindgen(getter, js_name = gpuBytes)]
    pub fn gpu_bytes(&self) -> f64 {
        self.0.borrow().model.as_ref().map_or(0.0, |model| model.gpu_bytes() as f64)
    }

    /// The names of its expressions, such as "happy" or "aa".
    #[wasm_bindgen(getter)]
    pub fn expressions(&self) -> Vec<String> {
        self.0.borrow().vrm.expressions.list().iter().map(|e| e.name.clone()).collect()
    }

    /// Moves an expression to a weight from 0 to 1 over `seconds`, and holds it there.
    /// Returns whether the avatar has that expression.
    #[wasm_bindgen(js_name = setExpression)]
    pub fn set_expression(&self, name: &str, weight: f32, seconds: Option<f32>) -> bool {
        self.0.borrow_mut().vrm.expressions.fade(name, weight, seconds.unwrap_or(0.0))
    }

    /// Hands an expression back to animations over `seconds`.
    #[wasm_bindgen(js_name = releaseExpression)]
    pub fn release_expression(&self, name: &str, seconds: Option<f32>) {
        self.0.borrow_mut().vrm.expressions.release(name, seconds.unwrap_or(0.0));
    }

    /// How much of "blink", "mouth" or "gaze" an expression takes away while it shows, from 0 to 1,
    /// in place of what the file says. With 0.3, eyes still close by 70% in a blink. Returns
    /// whether the avatar has that expression.
    #[wasm_bindgen(js_name = setOverride)]
    pub fn set_override(&self, expression: &str, what: &str, part: f32) -> Result<bool, JsError> {
        let mut character = self.0.borrow_mut();
        let Some(found) = character.vrm.expressions.get_mut(expression) else { return Ok(false) };
        let mode = match what {
            "blink" => &mut found.override_blink,
            "mouth" => &mut found.override_mouth,
            "gaze" => &mut found.override_look_at,
            _ => return Err(error(format!("{what} is not blink, mouth or gaze"))),
        };
        *mode = Override::Partly(part);
        Ok(true)
    }

    /// The names of all shapes that its meshes can take on, also those that no expression uses.
    #[wasm_bindgen(getter)]
    pub fn morphs(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for name in self.0.borrow().vrm.expressions.morphs().iter().filter_map(|m| m.name.as_ref()) {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        names
    }

    /// Moves every shape with this name, such as for face tracking, and holds it there whatever
    /// expressions do. Without a weight, they get it back. Returns whether there is one.
    #[wasm_bindgen(js_name = setMorph)]
    pub fn set_morph(&self, name: &str, weight: Option<f32>) -> bool {
        self.0.borrow_mut().vrm.expressions.set_morph(name, weight)
    }

    /// `Avatar.addExpression` in index.js calls this.
    #[wasm_bindgen(js_name = addShapes, skip_typescript)]
    pub fn add_shapes(&self, name: String, morphs: Vec<String>, weights: &[f32]) -> Result<(), JsError> {
        let expressions = &mut self.0.borrow_mut().vrm.expressions;
        let mut binds = Vec::new();
        for (i, morph) in morphs.iter().enumerate() {
            let weight = weights.get(i).copied().unwrap_or(1.0);
            let same = expressions.morphs().iter().filter(|m| m.name.as_ref() == Some(morph));
            let before = binds.len();
            binds.extend(same.map(|m| MorphBind { node: m.node, index: m.index, weight }));
            if binds.len() == before {
                return Err(error(format!("the avatar has no shape {morph}")));
            }
        }
        expressions.add(Expression { name, morphs: binds, ..Expression::default() });
        Ok(())
    }

    /// Shapes the mouth. Call it every frame while there is speech; it closes by itself after.
    pub fn speak(&self, aa: f32, ih: f32, ou: f32, ee: f32, oh: f32) {
        self.0.borrow_mut().vrm.expressions.mouth.speak([aa, ih, ou, ee, oh]);
    }

    /// Makes eyes and head follow a point in the world, in meters.
    #[wasm_bindgen(js_name = lookAt)]
    pub fn look_at(&self, x: f32, y: f32, z: f32) {
        self.0.borrow_mut().vrm.look_at_point(Vec3::new(x, y, z));
    }

    /// Turns eyes and head by angles in degrees from straight ahead: to the avatar's left, and down.
    /// `setFollow` says how much of it the head does.
    #[wasm_bindgen(js_name = lookToward)]
    pub fn look_toward(&self, left: f32, down: f32) {
        if let Some(look_at) = &mut self.0.borrow_mut().vrm.look_at {
            look_at.gaze = Gaze::Angles { yaw: left, pitch: down };
        }
    }

    /// `Avatar.setFollow` in index.d.ts.
    #[wasm_bindgen(js_name = setFollow, skip_typescript)]
    pub fn set_follow(&self, settings: &JsValue) {
        let Some(look_at) = &mut self.0.borrow_mut().vrm.look_at else { return };
        if *settings == false {
            look_at.follow = None;
            return;
        }
        let mut follow = Follow::default();
        let parts = [
            ("eyesOnly", &mut follow.eyes_only),
            ("headTurn", &mut follow.head_yaw),
            ("headNod", &mut follow.head_pitch),
            ("eyeSeconds", &mut follow.eye_seconds),
            ("headSeconds", &mut follow.head_seconds),
            ("giveUp", &mut follow.give_up),
        ];
        for (key, part) in parts {
            *part = number(settings, key).unwrap_or(*part);
        }
        look_at.follow = Some(follow);
    }

    /// Stops following a point or looking toward an angle.
    #[wasm_bindgen(js_name = lookFreely)]
    pub fn look_freely(&self) {
        if let Some(look_at) = &mut self.0.borrow_mut().vrm.look_at {
            look_at.gaze = Gaze::Free;
        }
    }

    /// Turns a bone, as a quaternion relative to its parent. Without rotation, the avatar
    /// stands in a T-pose. Animations win while they play. Throws if the name is not a VRM
    /// bone name, such as "leftUpperArm".
    #[wasm_bindgen(js_name = setBone)]
    pub fn set_bone(&self, bone: &str, x: f32, y: f32, z: f32, w: f32) -> Result<(), JsError> {
        let bone = crate::bone(bone)?;
        let character = &mut *self.0.borrow_mut();
        let rotation = Quat::from_xyzw(x, y, z, w);
        character.adjusted.retain(|(other, _)| *other != bone);
        character.animator.set_base_rotation(bone, rotation);
        character.vrm.humanoid.set_rotation(bone, rotation);
        Ok(())
    }

    /// How a bone is turned now, as `[x, y, z, w]` like in `setBone`. After the animations have
    /// moved, this is what they did. It leaves out what comes on top of them, such as a head that
    /// follows the gaze: `shownRotation` has that.
    #[wasm_bindgen(js_name = boneRotation)]
    pub fn bone_rotation(&self, bone: &str) -> Result<Vec<f32>, JsError> {
        Ok(self.0.borrow().vrm.humanoid.rotation(crate::bone(bone)?).to_array().to_vec())
    }

    /// How a bone was turned in the last picture, relative to the bone above it, as `[x, y, z, w]`.
    /// Unlike `boneRotation`, it includes a head that follows the gaze, planted feet, reaching
    /// hands and breathing. `undefined` if the avatar lacks the bone.
    #[wasm_bindgen(js_name = shownRotation)]
    pub fn shown_rotation(&self, bone: &str) -> Result<Option<Vec<f32>>, JsError> {
        let bone = crate::bone(bone)?;
        let vrm = &self.0.borrow().vrm;
        if vrm.humanoid.node(bone).is_none() {
            return Ok(None);
        }
        let turn = |bone| vrm.humanoid.world(&vrm.nodes, bone).map(|(_, rotation)| rotation);
        let above = bone.parent().and_then(turn).unwrap_or(vrm.nodes.placement.rotation);
        Ok(turn(bone).map(|rotation| (above.inverse() * rotation).normalize().to_array().to_vec()))
    }

    /// How a bone was turned in the last picture, away from an avatar in T-pose that faces +Z, as
    /// `[x, y, z, w]`. For the head, this tells where the face points. `undefined` if the avatar
    /// lacks the bone.
    #[wasm_bindgen(js_name = worldRotation)]
    pub fn world_rotation(&self, bone: &str) -> Result<Option<Vec<f32>>, JsError> {
        let bone = crate::bone(bone)?;
        let vrm = &self.0.borrow().vrm;
        let found = vrm.humanoid.node(bone).and_then(|_| vrm.humanoid.world(&vrm.nodes, bone));
        Ok(found.map(|(_, rotation)| rotation.to_array().to_vec()))
    }

    /// Turns a bone on top of what animations do, for this frame only. Call it in the
    /// `afterAnimations` of `Viewer.run` or `Viewer.frame`. Hair, clothes, gaze, and hands that
    /// reach follow the change.
    #[wasm_bindgen(js_name = adjustBone)]
    pub fn adjust_bone(&self, bone: &str, x: f32, y: f32, z: f32, w: f32) -> Result<(), JsError> {
        let bone = crate::bone(bone)?;
        let Character { vrm, adjusted, .. } = &mut *self.0.borrow_mut();
        if adjusted.iter().all(|(other, _)| *other != bone) {
            adjusted.push((bone, vrm.humanoid.rotation(bone)));
        }
        vrm.humanoid.set_rotation(bone, Quat::from_xyzw(x, y, z, w));
        Ok(())
    }

    /// Where the hips are now, as `[x, y, z]` in meters from the point between the feet, for an
    /// avatar at its normal size.
    #[wasm_bindgen(getter, js_name = hipsPosition)]
    pub fn hips_position(&self) -> Vec<f32> {
        self.0.borrow().vrm.humanoid.hips_position().to_array().to_vec()
    }

    /// Moves the hips on top of what animations do, for this frame only, like `adjustBone`.
    #[wasm_bindgen(js_name = adjustHips)]
    pub fn adjust_hips(&self, x: f32, y: f32, z: f32) {
        let Character { vrm, adjusted_hips, .. } = &mut *self.0.borrow_mut();
        adjusted_hips.get_or_insert(vrm.humanoid.hips_position());
        vrm.humanoid.set_hips_position(Vec3::new(x, y, z));
    }

    /// Where a bone is in the world, as `[x, y, z]` in meters. `undefined` if the avatar lacks it.
    #[wasm_bindgen(js_name = bonePosition)]
    pub fn bone_position(&self, bone: &str) -> Option<Vec<f32>> {
        let vrm = &self.0.borrow().vrm;
        let (position, _) = vrm.humanoid.world(&vrm.nodes, Bone::from_name(bone)?)?;
        Some(position.to_array().to_vec())
    }

    /// `Avatar.play` in index.js calls this.
    #[wasm_bindgen(js_name = playOn, skip_typescript)]
    #[allow(clippy::too_many_arguments)]
    pub fn play_on(
        &self,
        motion: &Motion,
        layer: u8,
        fade: f32,
        speed: f32,
        repeat: &str,
        parts: Vec<String>,
        add: bool,
    ) -> Result<(), JsError> {
        let repeat = repeat_of(repeat)?;
        let blend = if add { Blend::Add } else { Blend::Replace };
        let mut mask = if parts.is_empty() { Mask::ALL } else { Mask::NONE };
        for part in &parts {
            mask = mask
                | match part.as_str() {
                    "upperBody" => Mask::UPPER_BODY,
                    "lowerBody" => Mask::LOWER_BODY,
                    "leftArm" => Mask::LEFT_ARM,
                    "rightArm" => Mask::RIGHT_ARM,
                    "headAndNeck" => Mask::HEAD,
                    "face" => Mask::FACE,
                    "gaze" => Mask::GAZE,
                    bone => crate::bone(bone)?.into(),
                };
        }
        self.0.borrow_mut().animator.play(layer, motion.0.clone(), Play { fade, speed, repeat, mask, blend });
        Ok(())
    }

    /// Stops the animation on a layer in `fade` seconds, 0.4 by default.
    pub fn stop(&self, fade: Option<f32>, layer: Option<u8>) {
        self.0.borrow_mut().animator.stop(layer.unwrap_or(0), fade.unwrap_or(0.4));
    }

    /// Changes the speed of the animation on a layer. 1 is normal and 0 pauses it.
    #[wasm_bindgen(js_name = setSpeed)]
    pub fn set_speed(&self, speed: f32, layer: Option<u8>) {
        self.0.borrow_mut().animator.set_speed(layer.unwrap_or(0), speed);
    }

    /// How strongly a layer shows, from 0 to 1.
    #[wasm_bindgen(js_name = setStrength)]
    pub fn set_strength(&self, strength: f32, layer: Option<u8>) {
        self.0.borrow_mut().animator.set_strength(layer.unwrap_or(0), strength);
    }

    /// Jumps to a time of the animation on a layer, in seconds.
    pub fn seek(&self, seconds: f32, layer: Option<u8>) {
        self.0.borrow_mut().animator.seek(layer.unwrap_or(0), seconds);
    }

    /// The time in seconds of the animation on a layer. `undefined` if none plays.
    #[wasm_bindgen(js_name = playTime)]
    pub fn play_time(&self, layer: Option<u8>) -> Option<f32> {
        self.0.borrow().animator.time(layer.unwrap_or(0))
    }

    /// `Avatar.events` in index.d.ts.
    #[wasm_bindgen(getter, skip_typescript)]
    pub fn events(&self) -> js_sys::Array {
        let describe = |event: &Event| {
            let (layer, kind) = match event {
                Event::Looped(layer) => (*layer, "looped"),
                Event::Ended(layer) => (*layer, "ended"),
            };
            object([("layer", layer.into()), ("kind", kind.into())])
        };
        self.0.borrow().animator.events().iter().map(describe).collect()
    }

    /// For camera.js: the middle of a part of the avatar in the world, how far the avatar is turned, and the
    /// height and width of the part in meters.
    #[wasm_bindgen(skip_typescript)]
    pub fn outline(&self, part: &str) -> Result<Vec<f32>, JsError> {
        let Character { vrm, peak: height, .. } = &*self.0.borrow();
        let head = vrm.humanoid.rest_position(Bone::Head).map_or(height * 0.87, |head| head.y);
        // The neck starts at the head bone, so this is about the size of the head.
        let above = (height - head).max(height * 0.05);
        let (bone, middle, tall, wide) = match part {
            "full" => (Bone::Hips, height * 0.5, *height, height * 0.5),
            "portrait" => (Bone::Head, head, above * 2.0, above * 1.5),
            other => return Err(error(format!("{other} is not a part to show: full or portrait"))),
        };
        let placement = &vrm.nodes.placement;
        let mut at = vrm.humanoid.world(&vrm.nodes, bone).map_or(placement.translation, |(at, _)| at);
        if part == "full" {
            at.y = placement.translation.y + middle * placement.scale;
        }
        let turn = 2.0 * placement.rotation.y.atan2(placement.rotation.w);
        Ok(vec![at.x, at.y, at.z, turn, tall * placement.scale, wide * placement.scale])
    }

    /// Puts the avatar somewhere, in meters, turned by `turn` radians. At 0 it faces +Z.
    pub fn place(&self, x: f32, y: f32, z: f32, turn: Option<f32>, scale: Option<f32>) {
        let placement = &mut self.0.borrow_mut().vrm.nodes.placement;
        placement.translation = Vec3::new(x, y, z);
        placement.rotation = Quat::from_rotation_y(turn.unwrap_or(0.0));
        placement.scale = scale.unwrap_or(1.0);
    }

    /// Lets wind blow through hair and clothes. About 0.1 is a light breeze.
    #[wasm_bindgen(js_name = setWind)]
    pub fn set_wind(&self, x: f32, y: f32, z: f32) {
        let springs = &mut self.0.borrow_mut().vrm.springs;
        (springs.wind, springs.gusts) = (Vec3::new(x, y, z), 0.8);
    }

    /// Turns breathing, weight shifts, small glances and blinking on or off.
    #[wasm_bindgen(js_name = setAlive)]
    pub fn set_alive(&self, alive: bool) {
        let seed = (js_sys::Math::random() * f64::from(u32::MAX)) as u64;
        let vrm = &mut self.0.borrow_mut().vrm;
        #[cfg(feature = "limbs")]
        {
            vrm.life = alive.then(|| oxivrm::Life::new(seed));
        }
        vrm.expressions.blinking = alive.then(|| Blinking::new(seed));
    }
}

/// Swinging hair and clothes. A strand is a bone and everything that swings below it.
#[cfg(feature = "swing")]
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
            ("gravityDirection", crate::values::list(settings.gravity_direction.to_array())),
            ("drag", settings.drag.into()),
            ("radius", settings.hit_radius.into()),
            ("weight", settings.weight.into()),
        ])
    }

    /// `Avatar.setSwing` in index.d.ts.
    #[wasm_bindgen(js_name = setSwing, skip_typescript)]
    pub fn set_swing(&self, settings: &JsValue, bone: Option<String>) -> Result<bool, JsError> {
        let direction = crate::values::get(settings, "gravityDirection");
        let direction = direction.map(|d| crate::values::three(&d)).transpose()?.map(Vec3::from);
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
}

pub(crate) fn repeat_of(name: &str) -> Result<Repeat, JsError> {
    match name {
        "loop" => Ok(Repeat::Loop),
        "hold" => Ok(Repeat::Hold),
        "once" => Ok(Repeat::Once),
        _ => Err(error(format!("{name} is not loop, hold or once"))),
    }
}

/// Hands and feet: "leftHand", "rightHand", "leftFoot" or "rightFoot".
#[cfg(feature = "limbs")]
#[wasm_bindgen]
impl Avatar {
    /// Keeps the feet from sliding, or lets them. The floor is where the avatar was placed.
    #[wasm_bindgen(js_name = plantFeet)]
    pub fn plant_feet(&self, plant: bool) {
        self.0.borrow_mut().vrm.limbs.feet = plant.then(oxivrm::Feet::default);
    }

    /// Sends the palm of a hand or the sole of a foot to a point in the world, arriving in about
    /// `seconds`, 0.5 by default. Out of reach, it gets as close as possible.
    pub fn reach(&self, limb: &str, x: f32, y: f32, z: f32, seconds: Option<f32>) -> Result<(), JsError> {
        let goal = oxivrm::Goal::at(Vec3::new(x, y, z));
        self.0.borrow_mut().vrm.limbs.reach(limb_of(limb)?, goal, seconds.unwrap_or(0.5));
        Ok(())
    }

    /// Like `reach`, but lays the hand or foot flat on a surface. The second point is the
    /// direction away from the surface, and the third where the fingers or toes point.
    #[wasm_bindgen(js_name = reachSurface)]
    #[allow(clippy::too_many_arguments)]
    pub fn reach_surface(
        &self,
        limb: &str,
        x: f32,
        y: f32,
        z: f32,
        away_x: f32,
        away_y: f32,
        away_z: f32,
        fingers_x: f32,
        fingers_y: f32,
        fingers_z: f32,
        seconds: Option<f32>,
    ) -> Result<(), JsError> {
        let limb = limb_of(limb)?;
        let (away, fingers) = (Vec3::new(away_x, away_y, away_z), Vec3::new(fingers_x, fingers_y, fingers_z));
        let goal = oxivrm::Goal::on(limb, Vec3::new(x, y, z), away, fingers);
        self.0.borrow_mut().vrm.limbs.reach(limb, goal, seconds.unwrap_or(0.5));
        Ok(())
    }

    /// Moves the point that a limb already reaches for, for something that moves. Call it
    /// every frame.
    #[wasm_bindgen(js_name = keepReaching)]
    pub fn keep_reaching(&self, limb: &str, x: f32, y: f32, z: f32) -> Result<(), JsError> {
        let goal = oxivrm::Goal::at(Vec3::new(x, y, z));
        self.0.borrow_mut().vrm.limbs.follow(limb_of(limb)?, goal);
        Ok(())
    }

    /// Lets a hand or foot go back to the pose in about `seconds`, 0.5 by default.
    #[wasm_bindgen(js_name = stopReaching)]
    pub fn stop_reaching(&self, limb: &str, seconds: Option<f32>) -> Result<(), JsError> {
        self.0.borrow_mut().vrm.limbs.release(limb_of(limb)?, seconds.unwrap_or(0.5));
        Ok(())
    }

    /// Meters between a hand or foot and where it should go. `undefined` if it isn't reaching.
    #[wasm_bindgen(js_name = reachDistance)]
    pub fn reach_distance(&self, limb: &str) -> Result<Option<f32>, JsError> {
        Ok(self.0.borrow().vrm.limbs.distance(limb_of(limb)?))
    }
}

#[cfg(feature = "limbs")]
fn limb_of(name: &str) -> Result<oxivrm::Limb, JsError> {
    use oxivrm::Limb::*;
    match name {
        "leftHand" => Ok(LeftHand),
        "rightHand" => Ok(RightHand),
        "leftFoot" => Ok(LeftFoot),
        "rightFoot" => Ok(RightFoot),
        _ => Err(error(format!("{name} is not a hand or foot"))),
    }
}

#[cfg(feature = "record")]
#[wasm_bindgen]
impl Avatar {
    /// Records what the avatar does from now on, whatever moves it. Hair and clothes are not
    /// part of it.
    #[wasm_bindgen(js_name = startRecording)]
    pub fn start_recording(&self) {
        self.0.borrow_mut().recorder = Some(oxivrm::Recorder::default());
    }

    /// Ends the recording and returns it. `undefined` if there was none.
    #[wasm_bindgen(js_name = stopRecording)]
    pub fn stop_recording(&self) -> Option<Motion> {
        let recorder = self.0.borrow_mut().recorder.take()?;
        Some(Motion(recorder.finish().into()))
    }
}

#[cfg(feature = "lines")]
#[wasm_bindgen]
impl Avatar {
    /// Shows the swinging bones of hair and clothes as lines, and what they bump into.
    #[wasm_bindgen(js_name = showPhysics)]
    pub fn show_physics(&self, show: bool) {
        self.0.borrow_mut().shows_physics = show;
    }
}

#[cfg(feature = "lipsync")]
#[wasm_bindgen]
impl Avatar {
    /// Moves the mouth to a recording that `Speech` has heard. Call it every frame, with how
    /// far the player is in seconds.
    #[wasm_bindgen(js_name = speakAlong)]
    pub fn speak_along(&self, speech: &crate::Speech, seconds: f32) {
        let mouth = &mut self.0.borrow_mut().vrm.expressions.mouth;
        mouth.speak(speech.0.track().shape_at(seconds + mouth.ahead));
    }
}
