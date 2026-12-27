//! Light and style that come from JavaScript.

use oxivrm::glam::Vec3;
use oxivrm_wgpu::{BodyShadow, Glow, Light, Lighting, Style};
use wasm_bindgen::prelude::*;

use crate::{
    error,
    values::{color, get, number, three},
};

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
    if let Some(width) = number(value, "rimWidth") {
        light.rim.width = width;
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
        let angle = number(value, "angle").unwrap_or(45.0);
        let outer = (angle / 2.0).to_radians();
        let direction = Vec3::from(three(&toward)?) - position;
        return Ok(Light::Spot { position, direction, color, inner: outer * 0.8, outer });
    }
    match (get(value, "position"), get(value, "direction")) {
        (Some(position), _) => Ok(Light::Point { position: Vec3::from(three(&position)?), color }),
        (_, Some(direction)) => Ok(Light::Directional { direction: Vec3::from(three(&direction)?), color }),
        _ => Err(error("a lamp needs a position or a direction")),
    }
}

/// Changes what an object like `Style` in index.d.ts names.
pub(crate) fn restyle(value: &JsValue, style: &mut Style, glow: &mut Glow) -> Result<(), JsError> {
    let flag = |key: &str| get(value, key).and_then(|flag| flag.as_bool());
    match get(value, "from").and_then(|from| from.as_string()).as_deref() {
        None => {}
        Some("default") => (*style, *glow) = (Style::default(), Glow::default()),
        Some("plain") => (*style, *glow) = (Style::PLAIN, Glow { strength: 0.0, ..Glow::default() }),
        Some("web") => (*style, *glow) = (Style::WEB, Glow { strength: 0.0, ..Glow::default() }),
        Some(other) => return Err(error(format!("{other} is not a style"))),
    }
    let flags = [
        ("extras", &mut style.extras),
        ("shadows", &mut style.shadows),
        ("headShadows", &mut style.head_shadows),
        ("lampShadows", &mut style.lamp_shadows),
        ("protectHighlights", &mut style.protect_highlights),
        ("physicalLights", &mut style.physical_lights),
        ("webMixing", &mut style.web_mixing),
    ];
    for (key, part) in flags {
        *part = flag(key).unwrap_or(*part);
    }
    let numbers = [
        ("contactShadows", &mut style.contact_shadows),
        ("roomShadowSoftness", &mut style.room_shadow_softness),
        ("softFace", &mut style.soft_face),
        ("glow", &mut glow.strength),
        ("glowThreshold", &mut glow.threshold),
    ];
    for (key, part) in numbers {
        *part = number(value, key).unwrap_or(*part);
    }
    if let Some(film) = get(value, "film") {
        style.film = film.as_f64().map(|exposure| exposure as f32).or((film == true).then_some(1.0));
    }
    if let Some(shadow) = get(value, "bodyShadow") {
        style.body_shadow = if shadow == false { None } else { Some(BodyShadow::default()) };
        if let Some(settings) = &mut style.body_shadow {
            if let Some(tint) = get(&shadow, "color") {
                settings.color = color(&tint)?;
            }
            settings.softness = number(&shadow, "softness").unwrap_or(settings.softness);
        }
    }
    if let Some(outline) = get(value, "outlinePixels") {
        let ends: Vec<f32> =
            js_sys::Array::from(&outline).iter().filter_map(|n| Some(n.as_f64()? as f32)).collect();
        let &[thinnest, thickest] = &ends[..] else {
            return Err(error("outlinePixels needs the thinnest and the thickest"));
        };
        style.outline_pixels = (thinnest, thickest);
    }
    Ok(())
}
