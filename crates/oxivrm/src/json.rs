//! Forgiving access to JSON values: wrong or missing data gives the default.

use glam::Vec3;
use serde_json::Value;

pub(crate) fn float(value: &Value, default: f32) -> f32 {
    value.as_f64().map(|v| v as f32).filter(|v| v.is_finite()).unwrap_or(default)
}

pub(crate) fn floats<const N: usize>(value: &Value, default: [f32; N]) -> [f32; N] {
    std::array::from_fn(|i| float(&value[i], default[i]))
}

/// An `{x, y, z}` object, as VRM 0.x writes vectors.
pub(crate) fn xyz(value: &Value, default: Vec3) -> Vec3 {
    let part = |key: &str, default| float(&value[key], default);
    Vec3::new(part("x", default.x), part("y", default.y), part("z", default.z))
}

/// An index below `len`. VRM 0.x writes -1 for "none".
pub(crate) fn index(value: &Value, len: usize) -> Option<usize> {
    let index = value.as_u64().or_else(|| value.as_f64().filter(|v| *v >= 0.0).map(|v| v as u64));
    index.and_then(|i| usize::try_from(i).ok()).filter(|i| *i < len)
}

pub(crate) fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

pub(crate) fn text(value: &Value) -> Option<String> {
    value.as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

/// The entries of an object. Empty for anything else.
pub(crate) fn entries(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value.as_object().into_iter().flatten()
}
