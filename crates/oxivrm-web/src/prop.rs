use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use oxivrm::{
    Bone, Mount, Vrm,
    glam::{Quat, Vec3},
};
use oxivrm_wgpu::{Holdout, Model, wgpu};
use wasm_bindgen::prelude::*;

use crate::{Avatar, avatar::repeat_of, error};

pub(crate) struct Item {
    /// Tells it from everything else in its viewer.
    pub key: u32,
    pub prop: oxivrm::Prop,
    /// `None` after the graphics card was reset, until the file is read again.
    pub model: Option<Model>,
    /// The avatar that carries it.
    carrier: Option<(u32, Mount)>,
    /// Whether something changed since the last picture.
    changed: bool,
    hidden: HashSet<usize>,
    holdouts: HashMap<usize, Holdout>,
    /// Parts that were shown, hidden or held out while there was no model.
    missed: HashSet<usize>,
    warnings: Vec<String>,
}

impl Item {
    /// Takes a model that was just made, which shows everything as the file has it.
    pub fn set_model(&mut self, mut model: Model) {
        self.hidden.iter().for_each(|node| model.set_visible(*node, false));
        self.holdouts.iter().for_each(|(node, holdout)| model.set_holdout(*node, Some(*holdout)));
        self.missed.clear();
        (self.model, self.changed) = (Some(model), true);
    }

    /// Takes back the model that was in use elsewhere.
    #[cfg(feature = "layers")]
    pub fn return_model(&mut self, mut model: Model) {
        for node in self.missed.drain() {
            model.set_visible(node, !self.hidden.contains(&node));
            model.set_holdout(node, self.holdouts.get(&node).copied());
        }
        self.model = Some(model);
    }

    pub fn update<'a>(
        &mut self,
        queue: &wgpu::Queue,
        seconds: f32,
        avatars: impl IntoIterator<Item = (u32, &'a Vrm)>,
    ) {
        self.changed |= self.prop.animate(seconds);
        if let Some((key, mount)) = &self.carrier
            && let Some((_, vrm)) = avatars.into_iter().find(|(other, _)| other == key)
        {
            self.prop.follow(vrm, mount);
            self.changed = true;
        } else if self.changed {
            self.prop.update();
        }
        if let Some(model) = self.model.as_mut().filter(|_| self.changed) {
            model.update(queue, &self.prop);
            self.changed = false;
        }
    }
}

/// A room, a piece of furniture, a cup: any glTF model without an avatar in it.
#[wasm_bindgen]
pub struct Prop(pub(crate) Rc<RefCell<Item>>);

impl Prop {
    pub(crate) fn new(key: u32, prop: oxivrm::Prop, model: Model) -> Self {
        let warnings = prop.warnings.iter().chain(&model.warnings).cloned().collect();
        Self(Rc::new(RefCell::new(Item {
            key,
            prop,
            model: Some(model),
            carrier: None,
            changed: false,
            hidden: HashSet::new(),
            holdouts: HashMap::new(),
            missed: HashSet::new(),
            warnings,
        })))
    }

    /// Changes the part with this name.
    fn change(&self, part: &str, change: impl FnOnce(&mut Item, usize)) -> Result<(), JsError> {
        let item = &mut *self.0.borrow_mut();
        let node = item.prop.find(part).ok_or_else(|| error(format!("there is no part {part}")))?;
        change(item, node);
        item.changed = true;
        Ok(())
    }

    /// Changes the animation with this name, or all of them.
    fn animate(
        &self,
        name: Option<String>,
        change: impl Fn(&mut oxivrm::PropAnimation),
    ) -> Result<(), JsError> {
        let prop = &mut self.0.borrow_mut().prop;
        match name {
            None => prop.animations.iter_mut().for_each(change),
            Some(name) => {
                let index = prop.find_animation(&name);
                change(
                    &mut prop.animations
                        [index.ok_or_else(|| error(format!("there is no animation {name}")))?],
                );
            }
        }
        Ok(())
    }

    fn carry(
        &self,
        avatar: &Avatar,
        mount: impl FnOnce(&oxivrm::Prop, &Vrm) -> Option<Mount>,
    ) -> Result<(), JsError> {
        let character = avatar.0.borrow();
        let item = &mut *self.0.borrow_mut();
        let mount = mount(&item.prop, &character.vrm).ok_or_else(|| error("the avatar lacks that bone"))?;
        item.carrier = Some((character.key, mount));
        Ok(())
    }
}

#[wasm_bindgen]
impl Prop {
    /// Tells it from everything else in its viewer.
    #[wasm_bindgen(getter, skip_typescript)]
    pub fn key(&self) -> u32 {
        self.0.borrow().key
    }

    /// The names of its parts, as the program that made it calls them.
    #[wasm_bindgen(getter)]
    pub fn parts(&self) -> Vec<String> {
        self.0.borrow().prop.nodes.iter().filter_map(|node| node.name.clone()).collect()
    }

    /// The names of the animations in its file.
    #[wasm_bindgen(getter)]
    pub fn animations(&self) -> Vec<String> {
        self.0.borrow().prop.animations.iter().filter_map(|a| a.name.clone()).collect()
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

    /// Puts it somewhere, in meters, turned by `turn` radians. An avatar that carries it lets go.
    pub fn place(&self, x: f32, y: f32, z: f32, turn: Option<f32>, scale: Option<f32>) {
        let item = &mut *self.0.borrow_mut();
        let placement = &mut item.prop.nodes.placement;
        placement.translation = Vec3::new(x, y, z);
        placement.rotation = Quat::from_rotation_y(turn.unwrap_or(0.0));
        placement.scale = scale.unwrap_or(1.0);
        (item.carrier, item.changed) = (None, true);
    }

    /// Moves a part to a place relative to the part it belongs to. Throws if there is none with
    /// this name.
    #[wasm_bindgen(js_name = movePart)]
    pub fn move_part(&self, part: &str, x: f32, y: f32, z: f32) -> Result<(), JsError> {
        self.change(part, |item, node| item.prop.nodes[node].translation = Vec3::new(x, y, z))
    }

    /// Turns a part, such as a door, as a quaternion relative to the part it belongs to.
    #[wasm_bindgen(js_name = turnPart)]
    pub fn turn_part(&self, part: &str, x: f32, y: f32, z: f32, w: f32) -> Result<(), JsError> {
        self.change(part, |item, node| {
            item.prop.nodes[node].rotation = Quat::from_xyzw(x, y, z, w).normalize()
        })
    }

    /// Shows or hides a part.
    #[wasm_bindgen(js_name = showPart)]
    pub fn show_part(&self, part: &str, show: bool) -> Result<(), JsError> {
        self.change(part, |item, node| {
            match show {
                true => item.hidden.remove(&node),
                false => item.hidden.insert(node),
            };
            if let Some(model) = &mut item.model {
                model.set_visible(node, show);
            } else {
                item.missed.insert(node);
            }
        })
    }

    /// Makes a part invisible, while it still hides what is behind it. Let such parts match the
    /// furniture in a painted background. `shadow` and `contact` say how much they darken the
    /// background where the avatar shades or touches them, from 0 to 1. Without numbers, the
    /// part is visible again.
    #[wasm_bindgen(js_name = setHoldout)]
    pub fn set_holdout(&self, part: &str, shadow: Option<f32>, contact: Option<f32>) -> Result<(), JsError> {
        self.change(part, |item, node| {
            let holdout = (shadow.is_some() || contact.is_some())
                .then(|| Holdout { shadow: shadow.unwrap_or(0.0), contact: contact.unwrap_or(0.0) });
            match holdout {
                Some(holdout) => item.holdouts.insert(node, holdout),
                None => item.holdouts.remove(&node),
            };
            if let Some(model) = &mut item.model {
                model.set_holdout(node, holdout);
            } else {
                item.missed.insert(node);
            }
        })
    }

    /// Plays an animation from where it is, or all without a name. A `speed` of -1 plays it
    /// backward. `repeat` is "loop" (the default), "hold" to stop at the end, or "once" to go
    /// back to the start. A door that opened with "hold" closes at a speed of -1.
    pub fn play(
        &self,
        name: Option<String>,
        speed: Option<f32>,
        repeat: Option<String>,
    ) -> Result<(), JsError> {
        let repeat = repeat_of(repeat.as_deref().unwrap_or("loop"))?;
        self.animate(name, |animation| animation.play(speed.unwrap_or(1.0), repeat))
    }

    /// Stops an animation where it is, or all without a name.
    pub fn stop(&self, name: Option<String>) -> Result<(), JsError> {
        self.animate(name, |animation| animation.stop())
    }

    /// Puts it into the "leftHand" or "rightHand" of an avatar. The hand closes around its
    /// origin, and its top points to the thumb.
    pub fn hold(&self, avatar: &Avatar, hand: &str) -> Result<(), JsError> {
        let hand = crate::bone(hand)?;
        self.carry(avatar, |_, vrm| Mount::grip(vrm, hand))
    }

    /// Puts it on top of an avatar's head.
    pub fn wear(&self, avatar: &Avatar) -> Result<(), JsError> {
        let top = avatar.0.borrow().top;
        self.carry(avatar, |_, _| Some(top.unwrap_or(Mount::new(Bone::Head))))
    }

    /// Fixes it to a bone of an avatar the way it is right now.
    #[wasm_bindgen(js_name = fixTo)]
    pub fn fix_to(&self, avatar: &Avatar, bone: &str) -> Result<(), JsError> {
        let bone = crate::bone(bone)?;
        self.carry(avatar, |prop, vrm| Mount::keep(vrm, bone, prop))
    }

    /// Lets it stay where it is, if an avatar carries it.
    #[wasm_bindgen(js_name = letGo)]
    pub fn let_go(&self) {
        self.0.borrow_mut().carrier = None;
    }
}
