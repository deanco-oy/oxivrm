//! Light and colors that come from JavaScript.

use js_sys::Reflect;
use oxivrm::glam::Vec3;
use oxivrm_wgpu::{Light, Lighting};
use wasm_bindgen::prelude::*;

use crate::error;

/// One of the moods.
fn named(name: &str) -> Result<Lighting, JsError> {
    Ok(match name {
        "studio" => Lighting::STUDIO,
        "day" => Lighting::DAY,
        "sunset" => Lighting::SUNSET,
        "night" => Lighting::NIGHT,
        "candle" => Lighting::CANDLE,
        "neon" => Lighting::neon(),
        _ => return Err(error(format!("{name} is not a lighting"))),
    })
}

/// The name of a mood, or an object like `Light` in index.d.ts.
pub(crate) fn lighting(value: &JsValue) -> Result<Lighting, JsError> {
    if let Some(name) = value.as_string() {
        return named(&name);
    }
    let from = get(value, "from").and_then(|from| from.as_string());
    let mut light = named(from.as_deref().unwrap_or("studio"))?;
    if let Some(direction) = get(value, "direction") {
        light.direction = Vec3::from(three(&direction)?);
    }
    let parts = [
        ("color", &mut light.color),
        ("sky", &mut light.sky),
        ("ground", &mut light.ground),
        ("rim", &mut light.rim.color),
    ];
    for (key, part) in parts {
        if let Some(value) = get(value, key) {
            *part = color(&value)?;
        }
    }
    if let Some(width) = get(value, "rimWidth").and_then(|width| width.as_f64()) {
        light.rim.width = width as f32;
    }
    if let Some(lamps) = get(value, "lamps") {
        light.lights =
            js_sys::Array::from(&lamps).iter().map(|lamp| self::lamp(&lamp)).collect::<Result<_, _>>()?;
    }
    Ok(light)
}

fn lamp(value: &JsValue) -> Result<Light, JsError> {
    let color = color(&get(value, "color").unwrap_or("#ffffff".into()))?;
    if let (Some(position), Some(toward)) = (get(value, "position"), get(value, "toward")) {
        let position = Vec3::from(three(&position)?);
        let angle = get(value, "angle").and_then(|angle| angle.as_f64()).unwrap_or(45.0);
        let outer = (angle as f32 / 2.0).to_radians();
        let direction = Vec3::from(three(&toward)?) - position;
        return Ok(Light::Spot { position, direction, color, inner: outer * 0.8, outer });
    }
    match (get(value, "position"), get(value, "direction")) {
        (Some(position), _) => Ok(Light::Point { position: Vec3::from(three(&position)?), color }),
        (_, Some(direction)) => Ok(Light::Directional { direction: Vec3::from(three(&direction)?), color }),
        _ => Err(error("a lamp needs a position or a direction")),
    }
}

fn get(object: &JsValue, key: &str) -> Option<JsValue> {
    Reflect::get(object, &key.into()).ok().filter(|value| !value.is_undefined() && !value.is_null())
}

fn three(value: &JsValue) -> Result<[f32; 3], JsError> {
    let numbers: Vec<f32> =
        js_sys::Array::from(value).iter().filter_map(|n| Some(n.as_f64()? as f32)).collect();
    numbers.try_into().map_err(|_| error("a point, a direction or a color needs three numbers"))
}

/// "#rrggbb", or three numbers for red, green and blue light, where 1 is not the limit.
fn color(value: &JsValue) -> Result<[f32; 3], JsError> {
    match value.as_string() {
        Some(text) => linear(&text),
        None => three(value),
    }
}

/// Reads "#rrggbb".
pub(crate) fn linear(color: &str) -> Result<[f32; 3], JsError> {
    let wrong = || error(format!("{color} is not a color like #8090ff"));
    let digits = color.strip_prefix('#').filter(|d| d.len() == 6).ok_or_else(wrong)?;
    let number = u32::from_str_radix(digits, 16).map_err(|_| wrong())?;
    Ok([16, 8, 0].map(|shift| channel((number >> shift) as u8)))
}

/// The light that a number between 0 and 255 in a picture stands for.
pub(crate) fn channel(number: u8) -> f32 {
    let c = f32::from(number) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}
