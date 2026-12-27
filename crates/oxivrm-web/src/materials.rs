//! Changes how the surfaces of an avatar look.

use oxivrm::{MToon, Material};
use wasm_bindgen::prelude::*;

use crate::{
    Avatar, error,
    values::{color, get, list, number, object, place},
};

/// The numbers that every material has, by their names in JavaScript.
fn numbers(material: &mut Material) -> [(&'static str, &mut f32); 5] {
    [
        ("opacity", &mut material.color[3]),
        ("metallic", &mut material.metallic),
        ("roughness", &mut material.roughness),
        ("bumps", &mut material.normal_scale),
        ("occlusion", &mut material.occlusion_strength),
    ]
}

/// Those of toon materials.
fn toon_numbers(toon: &mut MToon) -> [(&'static str, &mut f32); 9] {
    [
        ("shadeShift", &mut toon.shading_shift),
        ("shadeHardness", &mut toon.shading_toony),
        ("rimPower", &mut toon.rim_fresnel_power),
        ("rimLift", &mut toon.rim_lift),
        ("rimLit", &mut toon.rim_lighting_mix),
        ("outlineWidth", &mut toon.outline_width),
        ("outlineLit", &mut toon.outline_lighting_mix),
        ("ambient", &mut toon.gi_equalization),
        ("turning", &mut toon.uv_rotation_speed),
    ]
}

fn toon_colors(toon: &mut MToon) -> [(&'static str, &mut [f32; 3]); 4] {
    [
        ("shadeColor", &mut toon.shade_color),
        ("rimColor", &mut toon.rim_color),
        ("outlineColor", &mut toon.outline_color),
        ("sphereColor", &mut toon.matcap_color),
    ]
}

/// Whether `asked`, a name or a place in the list, means this material.
fn is_meant(asked: &JsValue, at: usize, material: &Material) -> bool {
    match asked.as_string() {
        Some(name) => material.name == name,
        None => place(asked, at + 1) == Some(at),
    }
}

fn change(material: &mut Material, settings: &JsValue) -> Result<(), JsError> {
    if let Some(value) = get(settings, "color") {
        let [r, g, b] = color(&value)?;
        material.color = [r, g, b, material.color[3]];
    }
    if let Some(value) = get(settings, "emission") {
        material.emission = color(&value)?;
    }
    for (key, part) in numbers(material) {
        *part = number(settings, key).unwrap_or(*part);
    }
    let Some(toon) = &mut material.mtoon else { return Ok(()) };
    for (key, part) in toon_numbers(toon) {
        *part = number(settings, key).unwrap_or(*part);
    }
    for (key, part) in toon_colors(toon) {
        if let Some(value) = get(settings, key) {
            *part = color(&value)?;
        }
    }
    Ok(())
}

#[wasm_bindgen]
impl Avatar {
    /// The names of its materials, as the file calls them.
    #[wasm_bindgen(getter, js_name = materialNames)]
    pub fn material_names(&self) -> Vec<String> {
        self.0.borrow().vrm.materials.iter().map(|material| material.name.clone()).collect()
    }

    /// `Avatar.getMaterial` in index.d.ts.
    #[wasm_bindgen(js_name = getMaterial, skip_typescript)]
    pub fn get_material(&self, which: &JsValue) -> JsValue {
        let vrm = &self.0.borrow().vrm;
        let mut materials = vrm.materials.iter().enumerate();
        let Some((_, found)) = materials.find(|(i, material)| is_meant(which, *i, material)) else {
            return JsValue::UNDEFINED;
        };
        let mut material = found.clone();
        let [r, g, b, _] = material.color;
        let made = object([("color", list([r, g, b])), ("emission", list(material.emission))]);
        let add = |key: &str, value: JsValue| {
            // It only fails for objects that cannot be changed.
            let _ = js_sys::Reflect::set(&made, &key.into(), &value);
        };
        numbers(&mut material).into_iter().for_each(|(key, value)| add(key, (*value).into()));
        if let Some(toon) = &mut material.mtoon {
            toon_numbers(toon).into_iter().for_each(|(key, value)| add(key, (*value).into()));
            toon_colors(toon).into_iter().for_each(|(key, value)| add(key, list(*value)));
        }
        made
    }

    /// `Avatar.setMaterial` in index.d.ts.
    #[wasm_bindgen(js_name = setMaterial, skip_typescript)]
    pub fn set_material(&self, settings: &JsValue, which: &JsValue) -> Result<bool, JsError> {
        if !settings.is_object() {
            return Err(error("setMaterial needs an object with settings"));
        }
        let vrm = &mut self.0.borrow_mut().vrm;
        let mut changed = vrm.materials.clone();
        let mut found = false;
        let every = which.is_undefined() || which.is_null();
        for (i, material) in changed.iter_mut().enumerate() {
            if !every && !is_meant(which, i, material) {
                continue;
            }
            change(material, settings)?;
            found = true;
        }
        // Only if all settings are right.
        vrm.materials = changed;
        Ok(found)
    }
}
