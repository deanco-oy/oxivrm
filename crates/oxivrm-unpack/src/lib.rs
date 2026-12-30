//! Unpacks files for oxivrm-web. A page fetches this only when an avatar needs it.
#![cfg(target_arch = "wasm32")]

use wasm_bindgen::prelude::*;

/// Unpacks the meshes of a file, and returns an ordinary one.
#[cfg(feature = "meshes")]
#[wasm_bindgen]
pub fn unpack(file: &[u8]) -> Result<Vec<u8>, JsError> {
    oxivrm::unpack(file).map_err(|e| JsError::new(&e.to_string()))
}

/// The picture in a KTX2 file.
#[cfg(feature = "images")]
#[wasm_bindgen]
pub struct Picture {
    #[allow(missing_docs)]
    pub width: u32,
    #[allow(missing_docs)]
    pub height: u32,
    pixels: Vec<u8>,
}

#[cfg(feature = "images")]
#[wasm_bindgen]
impl Picture {
    /// Reads the largest version of the picture.
    #[wasm_bindgen(constructor)]
    pub fn new(file: &[u8]) -> Result<Self, JsError> {
        let problem =
            |error| JsError::new(&format!("the KTX2 image is damaged or of another kind: {error:?}"));
        let picture = basisu::Transcoder::new(file).map_err(problem)?;
        let (width, height) = picture.base_dimensions();
        // The memory of a page has room for no more, and the file can claim any size.
        if (width as usize).saturating_mul(height as usize) >= 1 << 27 {
            return Err(JsError::new("the image is too large"));
        }
        let rgba = basisu::TargetFormat::Rgba32;
        let pixels = picture.transcode(0, rgba, basisu::DecodeFlags::NONE).map_err(problem)?;
        Ok(Self { width, height, pixels })
    }

    /// Red, green, blue and alpha, from the top left corner row by row.
    pub fn pixels(self) -> Vec<u8> {
        self.pixels
    }
}
