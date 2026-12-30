//! Draws [`oxivrm`] avatars with [`wgpu`]: MToon shading, outlines, soft
//! shadows, rim light, glow and ready-made lighting moods.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let (device, queue, view): (wgpu::Device, wgpu::Queue, wgpu::TextureView) = todo!();
//! # let format = wgpu::TextureFormat::Bgra8Unorm;
//! use oxivrm::{Gltf, Vrm, glam::Vec3};
//! use oxivrm_wgpu::{Avatar, Camera, Lighting, Quality, Renderer, Scene};
//!
//! let gltf = Gltf::from_vec(std::fs::read("avatar.vrm")?)?;
//! let mut vrm = Vrm::from_gltf(&gltf)?;
//! let mut renderer = Renderer::new(&device, &queue, format, Quality::High);
//! let mut avatar = Avatar::new(&device, &queue, &renderer, &gltf, &vrm)?;
//! drop(gltf); // everything needed is on the GPU now
//!
//! // Every frame:
//! let dt = 1.0 / 60.0;
//! vrm.update(dt);
//! avatar.update(&queue, &vrm, dt);
//! let scene = Scene {
//!     camera: Camera::look_at(Vec3::new(0.0, 1.4, 2.0), Vec3::new(0.0, 1.3, 0.0)),
//!     lighting: Lighting::SUNSET,
//!     ..Scene::default()
//! };
//! renderer.render(&device, &queue, &view, (1280, 720), &scene, &[&avatar]);
//! # Ok(()) }
//! ```
//!
//! Request the device with [`device_descriptor`] to save memory. It turns on
//! texture compression, which [`Quality::High`] never uses, and keeps wgpu from
//! reserving far more memory than avatars need.
//!
//! The library draws into any texture view, so it fits next to other wgpu code.
//! With [`Background::Transparent`] the result has premultiplied alpha, ready
//! for a see-through window.

#![cfg_attr(target_arch = "wasm32", allow(clippy::arc_with_non_send_sync))]

#[cfg(feature = "astc")]
mod astc;
mod avatar;
mod bc7;
mod blocks;
mod crowd;
mod images;
mod ktx2;
mod lazy;
mod memory;
#[cfg(feature = "pack")]
mod pack;
mod posing;
mod prop;
mod renderer;
mod room;
mod scene;
#[cfg(feature = "crowds")]
mod simplify;
mod surroundings;
mod texture;

pub use avatar::{Avatar, Loader, Meshes};
pub use images::GpuImages;
pub use prop::{Holdout, Model};
pub use renderer::{
    Apart, ApartObjects, ApartShadow, HostCaster, HostPicture, HostShadow, HostView, Layer, Place, Renderer,
};
#[cfg(feature = "shaders")]
pub use renderer::{Pictures, Setting, Shader, ShaderDescriptor, ShaderError};
pub use scene::{Background, BodyShadow, Camera, Glow, Light, Lighting, Quality, RimLight, Scene, Style};
pub use surroundings::Surroundings;
pub use texture::{Compression, ImageJob, ReadyImage, UploadedImage};
pub use wgpu;

/// The settings for a device that draws avatars with little memory. Add the
/// features and limits that the rest of your program needs.
///
/// - Textures take a quarter of the memory on GPUs that read [`Compression`]s, which
///   nearly every GPU does. Software renderers would draw them several times slower,
///   so they do without.
/// - wgpu reserves memory in small blocks. By default it takes 128 MB or more at
///   a time, which suits big games.
/// - With the feature `webgl`, it asks a device without storage buffers for no more than WebGL 2 has.
pub fn device_descriptor(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> {
    const MB: u64 = 1024 * 1024;
    let limits = adapter.limits();
    let required_limits = if cfg!(feature = "webgl") && limits.max_storage_buffers_per_shader_stage == 0 {
        wgpu::Limits::downlevel_webgl2_defaults().using_resolution(limits)
    } else {
        wgpu::Limits::default()
    };
    // Larger images get memory of exactly their size. In larger blocks they would leave gaps.
    wgpu::DeviceDescriptor {
        required_features: match adapter.get_info().device_type {
            wgpu::DeviceType::Cpu => wgpu::Features::empty(),
            _ => adapter.features() & Compression::features(),
        },
        required_limits,
        memory_hints: wgpu::MemoryHints::Manual { suballocated_device_memory_block_size: 4 * MB..4 * MB },
        ..Default::default()
    }
}

/// Why an avatar or a prop could not be prepared for drawing. Smaller problems end up in
/// [`Avatar::warnings`] or [`Model::warnings`] instead.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Nothing in the file can be drawn.
    #[error("the file has no meshes that can be drawn")]
    NothingToDraw,
    /// The model needs a bigger buffer than the device allows, or than its file can explain.
    #[error("the model needs a buffer of {needed} bytes or more, and {allowed} are allowed")]
    TooLarge {
        /// Bytes the buffer needs.
        needed: u64,
        /// Bytes that are allowed.
        allowed: u64,
    },
}
