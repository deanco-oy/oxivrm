//! Finds mouth shapes in sound on web pages. `loadSpeech` and `listen` in `../js/index.js` use it.
#![cfg(target_arch = "wasm32")]

use oxivrm_lipsync::LipSync;
use wasm_bindgen::prelude::*;

/// Shows Rust's own message in the console if there is a bug, instead of "unreachable".
#[wasm_bindgen(start)]
fn start() {
    std::panic::set_hook(Box::new(|info| web_sys::console::error_1(&info.to_string().into())));
}

/// Finds the mouth shapes in the sound of a voice, in any language. Shapes are weights for
/// aa, ih, ou, ee and oh, as `Avatar.speak` takes them.
#[wasm_bindgen]
pub struct Speech(LipSync);

#[wasm_bindgen]
impl Speech {
    /// `sampleRate` is that of the sound. With several channels, their samples take turns.
    #[wasm_bindgen(constructor)]
    pub fn new(sample_rate: u32, channels: Option<usize>) -> Self {
        Self(LipSync::new(sample_rate, channels.unwrap_or(1)))
    }

    /// Hears more sound, in pieces of any size, as numbers between -1 and 1.
    pub fn hear(&mut self, samples: &[f32]) {
        self.0.push(samples);
    }

    /// Call it when the sound has ended, so that its last moments count too.
    pub fn finish(&mut self) {
        self.0.finish();
    }

    /// The newest shape, for sound that is heard as it comes in.
    pub fn shape(&self) -> Vec<f32> {
        self.0.shape().to_vec()
    }

    /// The shape at a time in seconds from the start of the sound.
    #[wasm_bindgen(js_name = shapeAt)]
    pub fn shape_at(&self, seconds: f32) -> Vec<f32> {
        self.0.track().shape_at(seconds).to_vec()
    }

    /// Forgets everything heard before a time in seconds, for sound that never ends.
    #[wasm_bindgen(js_name = forgetBefore)]
    pub fn forget_before(&mut self, seconds: f32) {
        self.0.track_mut().forget_before(seconds);
    }
}
