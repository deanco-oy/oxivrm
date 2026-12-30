//! Shaders of a page, in place of the usual one of a material.

use std::{cell::RefCell, rc::Rc};

use oxivrm_wgpu::{Pictures, Setting, ShaderDescriptor, wgpu};
use wasm_bindgen::prelude::*;

use crate::{
    Avatar, Viewer,
    avatar::Character,
    error,
    values::{get, is_meant, linear, number},
};

/// What stays when the graphics card is reset.
pub(crate) struct Kept {
    code: String,
    settings: Vec<(String, Setting)>,
    see_through: bool,
    reach: f32,
    seconds: f64,
    /// Whether settings changed since the last picture.
    is_changed: bool,
    made: Option<(wgpu::Device, wgpu::Queue, oxivrm_wgpu::Shader)>,
}

pub(crate) type SharedShader = Rc<RefCell<Kept>>;

impl Kept {
    /// For a model on this graphics card.
    pub fn on(&self, device: &wgpu::Device) -> Option<&oxivrm_wgpu::Shader> {
        self.made.as_ref().filter(|(on, ..)| on == device).map(|(.., shader)| shader)
    }

    pub fn advance(&mut self, seconds: f32) {
        self.seconds += f64::from(seconds);
        if let Some((_, queue, shader)) = &self.made {
            shader.set_time(queue, self.seconds as f32);
            if std::mem::take(&mut self.is_changed) {
                for (name, value) in &self.settings {
                    shader.set(queue, name, *value);
                }
            }
        }
    }

    /// The graphics card is gone.
    pub fn forget(&mut self) {
        self.made = None;
    }
}

/// A number, up to four in a list, or a color like "#rrggbb".
fn setting(name: &str, value: &JsValue) -> Result<Setting, JsError> {
    if let Some(number) = value.as_f64() {
        return Ok((number as f32).into());
    }
    if let Some(color) = value.as_string() {
        return Ok(linear(&color)?.into());
    }
    let numbers = js_sys::Array::from(value).into_iter().map(|n| Some(n.as_f64()? as f32));
    match numbers.collect::<Option<Vec<f32>>>().as_deref() {
        Some(&[x, y]) => Ok([x, y].into()),
        Some(&[x, y, z]) => Ok([x, y, z].into()),
        Some(&[x, y, z, w]) => Ok([x, y, z, w].into()),
        _ => Err(error(format!(
            "the setting {name} has to be a number, a list of two to four, or a color like #8090ff"
        ))),
    }
}

fn settings(object: &JsValue) -> Result<Vec<(String, Setting)>, JsError> {
    if !object.is_object() {
        return Err(error("the settings of a shader are an object with names and values"));
    }
    let keys = js_sys::Object::keys(object.unchecked_ref::<js_sys::Object>());
    let read = |key: JsValue| {
        let name = key.as_string().unwrap_or_default();
        let value = setting(&name, &get(object, &name).unwrap_or_default())?;
        Ok((name, value))
    };
    keys.iter().map(read).collect()
}

/// A shader for materials, which `Viewer.createShader` makes.
#[wasm_bindgen]
pub struct Shader(pub(crate) SharedShader);

#[wasm_bindgen]
impl Shader {
    /// `compile` makes it ready.
    #[wasm_bindgen(constructor, skip_typescript)]
    pub fn new(code: String, options: &JsValue) -> Result<Shader, JsError> {
        Ok(Self(Rc::new(RefCell::new(Kept {
            code,
            settings: get(options, "settings").map_or(Ok(Vec::new()), |all| settings(&all))?,
            see_through: get(options, "seeThrough").is_some_and(|value| value.is_truthy()),
            reach: number(options, "reach").unwrap_or(0.0),
            seconds: 0.0,
            is_changed: false,
            made: None,
        }))))
    }

    /// `Shader.set` in index.d.ts.
    #[wasm_bindgen(skip_typescript)]
    pub fn set(&self, values: &JsValue) -> Result<(), JsError> {
        let changes = settings(values)?;
        let kept = &mut *self.0.borrow_mut();
        // Only if all are right.
        for (name, value) in &changes {
            let before = kept.settings.iter().find(|(known, _)| known == name);
            let (_, before) = before.ok_or_else(|| error(format!("the shader has no setting {name}")))?;
            if std::mem::discriminant(before) != std::mem::discriminant(value) {
                return Err(error(format!("the setting {name} had another number of numbers before")));
            }
        }
        for (name, value) in changes {
            kept.settings.iter_mut().filter(|(known, _)| *known == name).for_each(|(_, old)| *old = value);
        }
        // The next picture shows it. Until then, the graphics card may be in use by another library.
        kept.is_changed = true;
        Ok(())
    }

    /// What `time()` is in it, in seconds.
    #[wasm_bindgen(getter)]
    pub fn time(&self) -> f64 {
        self.0.borrow().seconds
    }

    #[allow(missing_docs)]
    #[wasm_bindgen(setter)]
    pub fn set_time(&self, seconds: f64) {
        self.0.borrow_mut().seconds = seconds;
    }
}

#[wasm_bindgen]
impl Viewer {
    /// Makes a shader ready for this graphics card. `pixels` has all pictures one after the other. Mistakes
    /// in its code reject the promise.
    #[wasm_bindgen(skip_typescript)]
    pub fn compile(
        &mut self,
        shader: &Shader,
        width: u32,
        height: u32,
        numbers: bool,
        pixels: &[u8],
    ) -> js_sys::Promise {
        let (device, queue) = (self.gpu.device.clone(), self.gpu.queue.clone());
        let coming = {
            let kept = shader.0.borrow();
            let size = (width as usize * height as usize * 4).max(1);
            let settings: Vec<_> =
                kept.settings.iter().map(|(name, value)| (name.as_str(), *value)).collect();
            let descriptor = ShaderDescriptor {
                code: &kept.code,
                settings: &settings,
                pictures: Pictures {
                    size: (width, height),
                    pixels: &pixels.chunks(size).collect::<Vec<_>>(),
                    numbers,
                },
                see_through: kept.see_through,
                reach: kept.reach,
            };
            self.gpu.renderer.shader(&device, &queue, &descriptor)
        };
        self.shaders.retain(|known| known.strong_count() > 0);
        let known = Rc::downgrade(&shader.0);
        if !self.shaders.iter().any(|one| one.ptr_eq(&known)) {
            self.shaders.push(known);
        }
        let shader = shader.0.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            let made = coming.await.map_err(|reason| JsValue::from(error(reason)))?;
            let kept = &mut *shader.borrow_mut();
            // They may have changed meanwhile.
            kept.is_changed = true;
            kept.made = Some((device, queue, made));
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Makes the pipelines for `setShader`, once the browser has them ready. With `rehearse` it only asks for
    /// them, as `rehearse` for avatars does.
    #[wasm_bindgen(js_name = prepareMaterials, skip_typescript)]
    pub fn prepare_materials(&self, shader: &Shader, avatar: &Avatar, which: &JsValue, rehearse: bool) {
        let (kept, character) = (shader.0.borrow(), avatar.0.borrow());
        let device = &self.gpu.device;
        let (Some(shader), Some(model)) = (kept.on(device), &character.model) else { return };
        if character.device != *device {
            return;
        }
        let (renderer, meant) = (&self.gpu.renderer, character.materials_meant(which));
        if rehearse {
            renderer.rehearse_shader(&self.scene, model, &meant, shader);
        } else {
            renderer.prepare_shader(&self.scene, model, &meant, shader);
        }
    }
}

#[wasm_bindgen]
impl Avatar {
    /// `Avatar.setShader` in index.d.ts, with a shader.
    #[wasm_bindgen(skip_typescript)]
    pub fn wear(&self, shader: &Shader, which: &JsValue) -> Result<bool, JsError> {
        let character = &mut *self.0.borrow_mut();
        if character.model.is_some() && shader.0.borrow().on(&character.device).is_none() {
            return Err(error("this shader belongs to another viewer, or is not ready"));
        }
        Ok(character.set_shader(Some(&shader.0), which))
    }

    /// The same without one.
    #[wasm_bindgen(skip_typescript)]
    pub fn undress(&self, which: &JsValue) -> bool {
        self.0.borrow_mut().set_shader(None, which)
    }

    /// The names of its materials, as the file calls them.
    #[cfg(not(feature = "materials"))]
    #[wasm_bindgen(getter, js_name = materialNames)]
    pub fn material_names(&self) -> Vec<String> {
        self.0.borrow().vrm.materials.iter().map(|material| material.name.clone()).collect()
    }
}

impl Character {
    fn materials_meant(&self, which: &JsValue) -> Vec<usize> {
        let every = which.is_undefined() || which.is_null();
        let all = self.vrm.materials.iter().enumerate();
        all.filter(|(i, material)| every || is_meant(which, *i, material)).map(|(i, _)| i).collect()
    }

    fn set_shader(&mut self, shader: Option<&SharedShader>, which: &JsValue) -> bool {
        let meant = self.materials_meant(which);
        self.shaders.resize(self.vrm.materials.len(), None);
        for i in &meant {
            self.shaders[*i] = shader.cloned();
        }
        self.undressed.extend(&meant);
        !meant.is_empty()
    }

    /// Gives a new model the shaders that its materials had.
    pub fn renew(&mut self, model: oxivrm_wgpu::Avatar, device: &wgpu::Device) {
        (self.model, self.device) = (Some(model), device.clone());
        self.undressed = (0..self.shaders.len()).collect();
    }

    /// Before each picture. In between, the graphics card may be in use by another library.
    pub fn dress(&mut self) {
        let Some(model) = &mut self.model else { return };
        for i in self.undressed.drain(..) {
            let kept = self.shaders[i].as_ref().map(|shader| shader.borrow());
            let shader = kept.as_ref().and_then(|kept| kept.on(&self.device));
            model.set_shader(&self.device, i, shader);
        }
    }
}
