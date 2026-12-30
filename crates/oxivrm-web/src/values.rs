//! Between Rust and the objects of JavaScript.

use js_sys::Reflect;
use wasm_bindgen::prelude::*;

use crate::error;

pub(crate) fn get(object: &JsValue, key: &str) -> Option<JsValue> {
    Reflect::get(object, &key.into()).ok().filter(|value| !value.is_undefined() && !value.is_null())
}

pub(crate) fn number(object: &JsValue, key: &str) -> Option<f32> {
    Some(get(object, key)?.as_f64()? as f32)
}

/// A place in a list with this many things.
#[cfg(any(feature = "materials", feature = "nodes", feature = "shaders", feature = "swing"))]
pub(crate) fn place(value: &JsValue, count: usize) -> Option<usize> {
    let number = value.as_f64()?;
    (number >= 0.0 && number < count as f64 && number.fract() == 0.0).then_some(number as usize)
}

#[cfg(any(feature = "materials", feature = "shaders"))]
/// Whether `asked`, a name or a place in the list, means this material.
pub(crate) fn is_meant(asked: &JsValue, at: usize, material: &oxivrm::Material) -> bool {
    match asked.as_string() {
        Some(name) => material.name == name,
        None => place(asked, at + 1) == Some(at),
    }
}

/// An object from names and values.
pub(crate) fn object<const N: usize>(parts: [(&str, JsValue); N]) -> JsValue {
    let made = js_sys::Object::new();
    for (key, value) in parts {
        // It only fails for objects that cannot be changed.
        let _ = Reflect::set(&made, &key.into(), &value);
    }
    made.into()
}

#[cfg(any(feature = "materials", feature = "share", feature = "swing", feature = "touch"))]
pub(crate) fn list(numbers: impl IntoIterator<Item = f32>) -> JsValue {
    numbers.into_iter().map(JsValue::from).collect::<js_sys::Array>().into()
}

pub(crate) fn three(value: &JsValue) -> Result<[f32; 3], JsError> {
    let numbers: Vec<f32> =
        js_sys::Array::from(value).iter().filter_map(|n| Some(n.as_f64()? as f32)).collect();
    numbers.try_into().map_err(|_| error("a point, a direction or a color needs three numbers"))
}

/// "#rrggbb", or three numbers for red, green and blue light, where 1 is not the limit.
pub(crate) fn color(value: &JsValue) -> Result<[f32; 3], JsError> {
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
