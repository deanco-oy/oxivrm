//! Turns avatars in Unity packages into VRM on web pages. `convertUnity` in `../js/index.js` uses it.
#![cfg(target_arch = "wasm32")]

use oxivrm_convert::{AvatarOptions, ConvertedAvatar, UnityPackage};
use wasm_bindgen::prelude::*;

/// Shows Rust's own message in the console if there is a bug, instead of "unreachable".
#[wasm_bindgen(start)]
fn start() {
    std::panic::set_hook(Box::new(|info| web_sys::console::error_1(&info.to_string().into())));
}

/// One avatar of a package.
#[wasm_bindgen]
pub struct Converted {
    avatars: Vec<String>,
    avatar: ConvertedAvatar,
}

#[wasm_bindgen]
impl Converted {
    /// Reads a package and converts the avatar with this number.
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8], avatar: usize, authors: Vec<String>, all_shapes: bool) -> Result<Self, JsError> {
        let package = UnityPackage::open(bytes)?;
        let options = AvatarOptions { authors, all_shapes, ..AvatarOptions::default() };
        let converted = package.convert(avatar, &options)?;
        Ok(Self { avatars: package.avatars().map(|a| a.name.clone()).collect(), avatar: converted })
    }

    /// The names of all avatars in the package.
    #[wasm_bindgen(getter)]
    pub fn avatars(&self) -> Vec<String> {
        self.avatars.clone()
    }

    /// The name of this one.
    #[wasm_bindgen(getter)]
    pub fn name(&self) -> String {
        self.avatar.name.clone()
    }

    /// What looks different, and where the terms are.
    #[wasm_bindgen(getter)]
    pub fn notes(&self) -> Vec<String> {
        self.avatar.notes.clone()
    }

    /// The content of the VRM file.
    pub fn vrm(&self) -> Vec<u8> {
        self.avatar.vrm.clone()
    }
}
