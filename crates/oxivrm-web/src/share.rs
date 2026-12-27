//! Avatars in the scene of another 3D library, without copying anything.

use oxivrm_wgpu::{Apart, wgpu};
use wasm_bindgen::prelude::*;

use crate::values::{list, object};

/// An `Apart` as in index.d.ts.
pub(crate) fn describe(device: &wgpu::Device, apart: &Apart) -> JsValue {
    let handle = |view: &wgpu::TextureView| handle(device, view.texture());
    let shadow = apart.shadow.map_or(JsValue::UNDEFINED, |shadow| {
        object([
            ("depth", handle(shadow.depth)),
            ("size", shadow.depth.texture().width().into()),
            ("matrix", js_sys::Float32Array::from(&shadow.matrix.to_cols_array()[..]).into()),
            ("part", list([shadow.part.0.x, shadow.part.0.y, shadow.part.1.x, shadow.part.1.y])),
        ])
    });
    object([
        ("color", handle(apart.color)),
        ("isEncoded", apart.is_encoded.into()),
        ("depth", handle(apart.depth)),
        ("origin", list([apart.origin.0 as f32, apart.origin.1 as f32])),
        ("size", list([apart.size.0 as f32, apart.size.1 as f32])),
        ("isEmpty", apart.is_empty.into()),
        ("shadow", shadow),
    ])
}

/// What the browser calls a texture.
#[cfg(not(feature = "webgl"))]
fn handle(_: &wgpu::Device, texture: &wgpu::Texture) -> JsValue {
    texture.as_webgpu().map(AsRef::<JsValue>::as_ref).into()
}

#[cfg(feature = "webgl")]
fn handle(device: &wgpu::Device, texture: &wgpu::Texture) -> JsValue {
    device.as_webgl_texture(texture).into()
}

/// Reads a square depth texture of the other library, which stays its own.
#[cfg(feature = "webgl")]
pub(crate) fn depth_of(
    device: &wgpu::Device,
    texture: web_sys::WebGlTexture,
    side: u32,
) -> Result<wgpu::TextureView, JsError> {
    let descriptor = wgpu::TextureDescriptor {
        label: Some("objects"),
        size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    };
    let dimension = wgpu::TextureViewDimension::D2;
    let texture = device.create_texture_from_webgl_handle(texture, &descriptor, dimension, None)?;
    Ok(texture.create_view(&Default::default()))
}
