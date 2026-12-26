//! What a page draws itself into the picture.

use js_sys::{Float32Array, Function};
use oxivrm_wgpu::{Layer, Place, wgpu};
use wasm_bindgen::prelude::*;

use crate::values::{get, object};

/// Calls `behind` or `front` of `layers` with a `Layer` as in index.d.ts. Returns what it throws.
pub(crate) fn call(
    layers: &JsValue,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    samples: u32,
    layer: &mut Layer,
) -> Result<(), JsValue> {
    let name = match layer.place {
        Place::Behind => "behind",
        Place::Front => "front",
    };
    let Some(draw) = get(layers, name).and_then(|draw| draw.dyn_into::<Function>().ok()) else {
        return Ok(());
    };
    // The page submits its work itself, so ours up to here has to be first.
    let next = device.create_command_encoder(&Default::default());
    queue.submit([std::mem::replace(layer.encoder, next).finish()]);
    let device = device.as_webgpu().map(AsRef::<JsValue>::as_ref);
    let queue = queue.as_webgpu().map(AsRef::<JsValue>::as_ref);
    let color = layer.color.as_webgpu().map(AsRef::<JsValue>::as_ref);
    let depth = layer.depth.as_webgpu().map(AsRef::<JsValue>::as_ref);
    let picture = object([
        ("device", device.into()),
        ("queue", queue.into()),
        ("color", color.into()),
        ("depth", depth.into()),
        ("width", layer.size.0.into()),
        ("height", layer.size.1.into()),
        ("samples", samples.into()),
        ("colorFormat", "rgba16float".into()),
        ("depthFormat", "depth32float".into()),
        ("viewProjection", Float32Array::from(&layer.view_projection.to_cols_array()[..]).into()),
    ]);
    draw.call1(layers, &picture).map(drop)
}
