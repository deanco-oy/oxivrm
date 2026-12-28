use std::sync::Arc;

use oxivrm::Animation;
#[cfg(feature = "record")]
use oxivrm::{
    Curve,
    glam::{Quat, Vec3},
};
use wasm_bindgen::prelude::*;

use crate::error;

/// An animation that any avatar can play.
#[wasm_bindgen]
pub struct Motion(pub(crate) Arc<Animation>);

#[wasm_bindgen]
impl Motion {
    /// Reads a VRMA file. With the `convert` feature also FBX, BVH, glTF
    /// and VMD files. Takes the first animation in the file.
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8]) -> Result<Self, JsError> {
        match Animation::from_slice(bytes) {
            Ok(animation) => Ok(Self(Arc::new(animation))),
            #[cfg(feature = "convert")]
            Err(_) => {
                let motions = oxivrm_convert::convert(bytes).map_err(|e| match e {
                    oxivrm_convert::Error::UnknownFormat => error("not a VRMA, FBX, BVH, glTF or VMD file"),
                    e => error(e),
                })?;
                let first = motions.first().ok_or_else(|| error("the file has no animation"))?;
                Ok(Self(Arc::new(first.animation().map_err(error)?)))
            }
            #[cfg(not(feature = "convert"))]
            Err(e) => Err(error(e)),
        }
    }

    /// The name in its file.
    #[wasm_bindgen(getter)]
    pub fn name(&self) -> Option<String> {
        self.0.name.clone()
    }

    /// `Motion.extras` in index.js calls this.
    #[wasm_bindgen(getter, js_name = extrasJson, skip_typescript)]
    pub fn extras_json(&self) -> String {
        self.0.extras.to_string()
    }

    /// The bones that it moves or holds in a pose, by their VRM names, such as for the `parts` of `play`.
    #[wasm_bindgen(getter)]
    pub fn bones(&self) -> Vec<String> {
        self.0.bones().map(|bone| bone.name().to_string()).collect()
    }

    /// The names of the expressions that it moves.
    #[wasm_bindgen(getter)]
    pub fn expressions(&self) -> Vec<String> {
        self.0.expressions().map(str::to_string).collect()
    }

    /// Length in seconds.
    #[wasm_bindgen(getter)]
    pub fn duration(&self) -> f32 {
        self.0.duration
    }
}

/// Making animations. Each list of times in seconds comes with one list of all values, one after
/// the other. `curve` is how to get from one key to the next: "linear" (the default), "smooth" or
/// "step". Setting something again replaces its keys.
#[cfg(feature = "record")]
#[wasm_bindgen]
impl Motion {
    /// An animation without any movement yet.
    pub fn empty() -> Self {
        Self(Arc::default())
    }

    /// Sets the rotations of a bone, as four numbers each, like `Avatar.setBone`.
    #[wasm_bindgen(js_name = setBone)]
    pub fn set_bone(
        &mut self,
        bone: &str,
        times: &[f32],
        rotations: &[f32],
        curve: Option<String>,
    ) -> Result<(), JsError> {
        let (bone, curve) = (crate::bone(bone)?, self::curve(curve)?);
        let keys = keys::<4>(times, rotations)?.map(|(time, q)| (time, Quat::from_array(q)));
        match self.change().set_bone(bone, curve, keys) {
            true => Ok(()),
            false => Err(error("the eyes move with setGaze")),
        }
    }

    /// Sets where the hips are, as three numbers each. They are multiples of the hips' height in
    /// the T-pose, so that it fits every avatar: 0, 1, 0 is standing.
    #[wasm_bindgen(js_name = setHips)]
    pub fn set_hips(&mut self, times: &[f32], places: &[f32], curve: Option<String>) -> Result<(), JsError> {
        let keys = keys::<3>(times, places)?.map(|(time, v)| (time, Vec3::from_array(v)));
        self.change().set_hips(self::curve(curve)?, keys);
        Ok(())
    }

    /// Sets the weights of an expression, from 0 to 1.
    #[wasm_bindgen(js_name = setExpression)]
    pub fn set_expression(
        &mut self,
        name: &str,
        times: &[f32],
        weights: &[f32],
        curve: Option<String>,
    ) -> Result<(), JsError> {
        let keys = keys::<1>(times, weights)?.map(|(time, [weight])| (time, weight));
        match self.change().set_expression(name, self::curve(curve)?, keys) {
            true => Ok(()),
            false => Err(error("the eyes move with setGaze")),
        }
    }

    /// Sets where the eyes look, as two angles in degrees each: to the avatar's left, and down.
    #[wasm_bindgen(js_name = setGaze)]
    pub fn set_gaze(&mut self, times: &[f32], angles: &[f32], curve: Option<String>) -> Result<(), JsError> {
        let keys = keys::<2>(times, angles)?.map(|(time, [yaw, pitch])| (time, (yaw, pitch)));
        self.change().set_gaze(self::curve(curve)?, keys);
        Ok(())
    }

    /// A new animation with only what is between two times in seconds, to the end without `end`. It begins
    /// at 0. Times in `extras` stay as they are.
    pub fn cut(&self, start: f32, end: Option<f32>) -> Result<Motion, JsError> {
        let end = end.unwrap_or(f32::INFINITY).min(self.0.duration);
        let start = start.max(0.0);
        if end.is_nan() || start >= end {
            return Err(error(format!("there is nothing between {start} and {end} seconds")));
        }
        let mut cut = (*self.0).clone();
        cut.cut(start, end);
        Ok(Self(Arc::new(cut)))
    }

    /// A new animation that stays above the place of the avatar, for a walk or a dance that would leave it.
    /// The hips still go up and down, and turn. With `sway`, only the straight way from start to end is taken
    /// out. That keeps the weight going from foot to foot, for walks that go straight at an even speed.
    #[wasm_bindgen(js_name = inPlace)]
    pub fn in_place(&self, sway: Option<bool>) -> Motion {
        let mut still = (*self.0).clone();
        still.stay_in_place(sway.unwrap_or(false));
        Self(Arc::new(still))
    }

    /// `Motion.extras` in index.js calls this.
    #[wasm_bindgen(js_name = setExtrasJson, skip_typescript)]
    pub fn set_extras_json(&mut self, json: &str) -> Result<(), JsError> {
        self.change().extras = serde_json::from_str(json).map_err(error)?;
        Ok(())
    }

    /// The content of a VRMA file with this animation.
    #[wasm_bindgen(js_name = toVrma)]
    pub fn to_vrma(&self) -> Vec<u8> {
        self.0.to_vrma()
    }

    /// Avatars that play it go on with what they have.
    fn change(&mut self) -> &mut Animation {
        Arc::make_mut(&mut self.0)
    }
}

#[cfg(feature = "record")]
fn keys<const N: usize>(
    times: &[f32],
    values: &[f32],
) -> Result<impl Iterator<Item = (f32, [f32; N])>, JsError> {
    if values.len() != times.len() * N {
        return Err(error(format!("{} times need {} values", times.len(), times.len() * N)));
    }
    Ok(times.iter().copied().zip(values.as_chunks::<N>().0.iter().copied()))
}

#[cfg(feature = "record")]
fn curve(name: Option<String>) -> Result<Curve, JsError> {
    match name.as_deref() {
        None | Some("linear") => Ok(Curve::Linear),
        Some("smooth") => Ok(Curve::Smooth),
        Some("step") => Ok(Curve::Step),
        Some(other) => Err(error(format!("{other} is not a curve"))),
    }
}
