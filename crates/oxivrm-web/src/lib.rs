//! Shows VRM avatars on web pages. `js/index.js` wraps this for JavaScript; see the README.
#![cfg(target_arch = "wasm32")]

mod avatar;
#[cfg(feature = "layers")]
mod layers;
mod lighting;
mod loading;
#[cfg(feature = "materials")]
mod materials;
mod motion;
#[cfg(feature = "nodes")]
mod nodes;
#[cfg(feature = "props")]
mod prop;
#[cfg(feature = "shaders")]
mod shaders;
#[cfg(feature = "share")]
mod share;
#[cfg(feature = "lipsync")]
mod speech;
#[cfg(feature = "swing")]
mod swing;
mod values;
mod viewer;

pub use avatar::Avatar;
pub use loading::{Loading, prepare_image, prepare_pixels};
pub use motion::Motion;
#[cfg(feature = "props")]
pub use prop::Prop;
#[cfg(feature = "shaders")]
pub use shaders::Shader;
#[cfg(feature = "lipsync")]
pub use speech::Speech;
pub use viewer::{Gpu, Viewer};

use wasm_bindgen::prelude::*;

/// Shows Rust's own message in the console if there is a bug, instead of "unreachable".
#[wasm_bindgen(start)]
fn start() {
    std::panic::set_hook(Box::new(|info| web_sys::console::error_1(&info.to_string().into())));
}

fn bone(name: &str) -> Result<oxivrm::Bone, JsError> {
    oxivrm::Bone::from_name(name).ok_or_else(|| error(format!("{name} is not a VRM bone")))
}

fn error(error: impl std::fmt::Display) -> JsError {
    JsError::new(&error.to_string())
}
