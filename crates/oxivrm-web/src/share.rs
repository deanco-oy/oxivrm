//! Avatars in the scene of another 3D library, without copying anything.

use oxivrm_wgpu::{Apart, wgpu};
use wasm_bindgen::prelude::*;

use crate::values::{list, object};

/// What the browser calls a texture of the other library.
#[cfg(not(feature = "webgl"))]
pub(crate) type Handle = wgpu::webgpu::GpuTexture;
#[cfg(feature = "webgl")]
pub(crate) type Handle = web_sys::WebGlTexture;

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
        ("hasFilm", apart.has_film.into()),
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

/// Copies the depth of the picture into the texture that the other library reads. wgpu cannot do that
/// with several samples per pixel, and drawing the avatars once more costs power.
#[cfg(feature = "webgl")]
#[derive(Default)]
pub(crate) struct DepthCopy {
    target: Option<(web_sys::WebGlFramebuffer, web_sys::WebGlTexture)>,
}

#[cfg(feature = "webgl")]
impl DepthCopy {
    /// Call it right after the picture was drawn. Returns whether the depth is complete.
    pub fn fill(&mut self, device: &wgpu::Device, apart: &Apart) -> bool {
        apart.depth_source.is_none() || self.copy(device, apart).is_some()
    }

    fn copy(&mut self, device: &wgpu::Device, apart: &Apart) -> Option<()> {
        use web_sys::WebGl2RenderingContext as Gl;
        let gl = device.as_webgl_context()?;
        let texture = device.as_webgl_texture(apart.depth.texture())?;
        // The picture was the last thing that wgpu drew, so what it drew into is still there.
        let binding = gl.get_parameter(Gl::DRAW_FRAMEBUFFER_BINDING).ok()?;
        let source: web_sys::WebGlFramebuffer = binding.dyn_into().ok()?;
        let is_new = self.target.as_ref().is_none_or(|(_, old)| *old != texture);
        if is_new {
            let kind = gl.get_framebuffer_attachment_parameter(
                Gl::DRAW_FRAMEBUFFER,
                Gl::DEPTH_ATTACHMENT,
                Gl::FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE,
            );
            if kind.ok()?.as_f64()? != f64::from(Gl::RENDERBUFFER) {
                return None;
            }
            // Older ones are not from here.
            while gl.get_error() != Gl::NO_ERROR && !gl.is_context_lost() {}
        }
        let framebuffer = match self.target.take() {
            Some((framebuffer, _)) => framebuffer,
            None => gl.create_framebuffer()?,
        };
        gl.bind_framebuffer(Gl::READ_FRAMEBUFFER, Some(&source));
        gl.bind_framebuffer(Gl::DRAW_FRAMEBUFFER, Some(&framebuffer));
        if is_new {
            let (target, place) = (Gl::DRAW_FRAMEBUFFER, Gl::DEPTH_ATTACHMENT);
            gl.framebuffer_texture_2d(target, place, Gl::TEXTURE_2D, Some(&texture), 0);
        }
        self.target = Some((framebuffer, texture));
        let (width, height) = (apart.size.0 as i32, apart.size.1 as i32);
        gl.disable(Gl::SCISSOR_TEST);
        gl.blit_framebuffer(0, 0, width, height, 0, 0, width, height, Gl::DEPTH_BUFFER_BIT, Gl::NEAREST);
        gl.bind_framebuffer(Gl::READ_FRAMEBUFFER, None);
        gl.bind_framebuffer(Gl::DRAW_FRAMEBUFFER, Some(&source));
        // Asking takes time, and it either always works or never.
        (!is_new || gl.get_error() == Gl::NO_ERROR).then_some(())
    }

    /// For when the picture is not needed anymore.
    pub fn clear(&mut self, device: &wgpu::Device) {
        if let (Some((framebuffer, _)), Some(gl)) = (self.target.take(), device.as_webgl_context()) {
            gl.delete_framebuffer(Some(&framebuffer));
        }
    }
}

/// Reads a square depth texture of the other library, which stays its own.
pub(crate) fn depth_of(
    device: &wgpu::Device,
    texture: Handle,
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
    #[cfg(not(feature = "webgl"))]
    let texture = device.create_texture_from_webgpu_handle(texture, &descriptor, None);
    #[cfg(feature = "webgl")]
    let texture = device.create_texture_from_webgl_handle(
        texture,
        &descriptor,
        wgpu::TextureViewDimension::D2,
        None,
    )?;
    Ok(texture.create_view(&Default::default()))
}
