//! Turns FBX, BVH, glTF and VMD animations into VRMA on web pages. `loadMotion` in `../js/index.js` uses it.
#![cfg(target_arch = "wasm32")]

use oxivrm_convert::Error;
use wasm_bindgen::prelude::*;

/// Shows Rust's own message in the console if there is a bug, instead of "unreachable".
#[wasm_bindgen(start)]
fn start() {
    std::panic::set_hook(Box::new(|info| web_sys::console::error_1(&info.to_string().into())));
}

/// The first animation in a file, as the content of a VRMA file.
#[wasm_bindgen(js_name = toVrma)]
pub fn to_vrma(bytes: &[u8]) -> Result<Vec<u8>, JsError> {
    let motions = oxivrm_convert::convert(bytes).map_err(|error| match error {
        Error::UnknownFormat => JsError::new("not a VRMA, FBX, BVH, glTF or VMD file"),
        error => JsError::new(&error.to_string()),
    })?;
    let first = motions.into_iter().next().ok_or_else(|| JsError::new("the file has no animation"))?;
    Ok(first.vrma)
}
