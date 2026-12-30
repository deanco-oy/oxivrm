use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    task::{Poll, Waker},
};

#[cfg(feature = "share")]
use oxivrm::glam::Vec2;
use oxivrm::{Vrm, glam::Vec3};
use oxivrm_wgpu::{Background, Camera, Glow, Lighting, Quality, Renderer, Scene, Style, Surroundings, wgpu};
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

#[cfg(feature = "layers")]
use crate::layers;
#[cfg(feature = "touch")]
use crate::values::{list, object};
#[cfg(feature = "props")]
use crate::{Prop, prop::Item};
use crate::{
    avatar::{Avatar, Character},
    error,
    lighting::{lighting, restyle},
    loading::{Loading, What, open},
    values::{channel, linear},
};

/// Draws avatars into a canvas.
#[wasm_bindgen]
pub struct Viewer {
    /// `None` for drawing into the scene of another library.
    canvas: Option<HtmlCanvasElement>,
    pub(crate) gpu: Gpu,
    pub(crate) scene: Scene,
    /// The camera for when the picture is not from an avatar's eyes.
    camera: Camera,
    /// The avatar whose eyes the camera is at, and the field of view if it isn't the usual one.
    eyes: Option<(u32, Option<f32>)>,
    /// The light without the lamps of a prop.
    lighting: Lighting,
    fade: Option<Fade>,
    reflections: Option<Reflections>,
    /// The prop whose lamps are on, and how bright they are.
    #[cfg(feature = "props")]
    lamps: Option<(u32, f32)>,
    /// What the page draws itself: an object with `behind` and `front`.
    #[cfg(feature = "layers")]
    layers: Option<JsValue>,
    /// As `clampColors` said.
    #[cfg(feature = "share")]
    clamps: bool,
    #[cfg(feature = "share")]
    film: Option<f32>,
    /// Those that the page still has or uses.
    #[cfg(feature = "shaders")]
    pub(crate) shaders: Vec<std::rc::Weak<RefCell<crate::shaders::Kept>>>,
    /// The key for the next avatar or prop.
    next: u32,
    characters: Vec<Rc<RefCell<Character>>>,
    #[cfg(feature = "props")]
    items: Vec<Rc<RefCell<Item>>>,
    /// The depth of the objects of another library, as `setObjects` got it and as wgpu reads it.
    #[cfg(feature = "share")]
    objects: Option<(crate::share::Handle, wgpu::TextureView)>,
}

/// The graphics card, and what is on it for every picture. The browser can take it away at any
/// time, such as when its driver is updated.
#[wasm_bindgen(skip_typescript)]
pub struct Gpu {
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    /// Whether it is more than a program that does its work.
    pub(crate) is_real: bool,
    /// What shows pictures in the canvas, if there is one of our own.
    window: Option<(wgpu::Surface<'static>, wgpu::SurfaceConfiguration)>,
    pub(crate) renderer: Renderer,
    #[cfg(all(feature = "share", feature = "webgl"))]
    /// One for each view.
    depth_copies: Vec<crate::share::DepthCopy>,
    /// The view that is drawn.
    #[cfg(all(feature = "share", feature = "webgl"))]
    view: usize,
    loss: Arc<Loss>,
    /// How often there was not enough memory for something.
    shortages: Arc<AtomicU32>,
    #[cfg(feature = "webgl")]
    _watch: Option<Watch>,
}

impl Drop for Gpu {
    /// Otherwise the browser gives the memory back when it happens to clean up, which can take minutes.
    /// But others may go on with a device that they share.
    fn drop(&mut self) {
        // Nobody has to wait for it anymore.
        self.loss.tell();
        // The device of another library goes on.
        if self.window.is_none() {
            #[cfg(all(feature = "share", feature = "webgl"))]
            self.depth_copies.iter_mut().for_each(|copy| copy.clear(&self.device));
            return;
        }
        let device = self.device.clone();
        if IS_WEBGL {
            return device.destroy();
        }
        // Firefox stops drawing the page if the last picture loses its graphics card before it is shown.
        wasm_bindgen_futures::spawn_local(async move {
            let _ = wasm_bindgen_futures::JsFuture::from(next_picture()).await;
            device.destroy();
        });
    }
}

/// Is ready when the page has shown what was drawn.
fn next_picture() -> js_sys::Promise {
    js_sys::Promise::new(&mut |ready, _| {
        let Some(window) = web_sys::window() else { return };
        let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&ready, 1000);
        let later = window.clone();
        let shown = Closure::once_into_js(move || {
            let _ = later.set_timeout_with_callback_and_timeout_and_arguments_0(&ready, 100);
        });
        // The browser shows it after these calls. In the background there are none.
        let _ = window.request_animation_frame(shown.unchecked_ref());
    })
}

/// If both are built in, WebGL is there to be tried.
const IS_WEBGL: bool = cfg!(feature = "webgl");
const NAME: &str = if IS_WEBGL { "WebGL 2" } else { "WebGPU" };

#[cfg(feature = "webgl")]
thread_local! {
    /// The contexts of WebGL by the address of their `Loss`, which has to be `Send` and cannot hold them.
    static CONTEXTS: RefCell<Vec<(usize, web_sys::WebGl2RenderingContext)>> = const { RefCell::new(Vec::new()) };
}

/// Whether the graphics card is gone.
#[derive(Default)]
struct Loss {
    is_told: AtomicBool,
    waiting: Mutex<Option<Waker>>,
}

impl Loss {
    fn tell(&self) {
        self.is_told.store(true, Ordering::Relaxed);
        if let Some(waiting) = self.waiting.lock().ok().and_then(|mut waiting| waiting.take()) {
            waiting.wake();
        }
    }

    /// A context of WebGL knows it some time before its canvas tells, and nothing works in between.
    fn has_happened(&self) -> bool {
        #[cfg(feature = "webgl")]
        if !self.is_told.load(Ordering::Relaxed) {
            let key = std::ptr::from_ref(self).addr();
            let is_lost =
                CONTEXTS.with_borrow(|all| all.iter().any(|(k, gl)| *k == key && gl.is_context_lost()));
            if is_lost {
                self.tell();
            }
        }
        self.is_told.load(Ordering::Relaxed)
    }

    #[cfg(feature = "webgl")]
    fn ask(self: &Arc<Self>, device: &wgpu::Device) {
        if let Some(gl) = device.as_webgl_context() {
            CONTEXTS.with_borrow_mut(|all| all.push((Arc::as_ptr(self).addr(), gl)));
        }
    }
}

#[cfg(feature = "webgl")]
impl Drop for Loss {
    fn drop(&mut self) {
        let key = std::ptr::from_ref(self).addr();
        CONTEXTS.with_borrow_mut(|all| all.retain(|(k, _)| *k != key));
    }
}

/// Notices when a canvas loses the graphics card. With WebGL only the canvas says so.
#[cfg(feature = "webgl")]
struct Watch {
    canvas: HtmlCanvasElement,
    listener: Closure<dyn Fn(web_sys::Event)>,
}

#[cfg(feature = "webgl")]
impl Watch {
    const EVENT: &str = "webglcontextlost";

    fn new(canvas: HtmlCanvasElement, loss: Arc<Loss>) -> Self {
        let listener = Closure::new(move |event: web_sys::Event| {
            // Otherwise the browser never gives it back.
            event.prevent_default();
            loss.tell();
        });
        let _ = canvas.add_event_listener_with_callback(Self::EVENT, listener.as_ref().unchecked_ref());
        Self { canvas, listener }
    }
}

#[cfg(feature = "webgl")]
impl Drop for Watch {
    fn drop(&mut self) {
        let listener = self.listener.as_ref().unchecked_ref();
        let _ = self.canvas.remove_event_listener_with_callback(Self::EVENT, listener);
    }
}

#[wasm_bindgen]
impl Gpu {
    /// Fails if the browser or the computer cannot draw this way. With `shares`, the canvas is that of
    /// another library, or there is none, and nothing appears in it.
    pub async fn open(
        canvas: Option<HtmlCanvasElement>,
        quality: Option<String>,
        shares: bool,
    ) -> Result<Gpu, JsError> {
        let quality = match quality.as_deref() {
            None | Some("medium") => Quality::Medium,
            Some("low") => Quality::Low,
            Some("high") => Quality::High,
            Some(other) => return Err(error(format!("{other} is not a quality"))),
        };
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: if IS_WEBGL { wgpu::Backends::GL } else { wgpu::Backends::BROWSER_WEBGPU },
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        // WebGL only knows graphics cards by their canvas.
        let surface = canvas.clone().filter(|_| IS_WEBGL || !shares).map(wgpu::SurfaceTarget::Canvas);
        let surface = surface.map(|target| instance.create_surface(target)).transpose().map_err(error)?;
        let options =
            wgpu::RequestAdapterOptions { compatible_surface: surface.as_ref(), ..Default::default() };
        let adapter = instance.request_adapter(&options).await;
        let adapter = adapter.map_err(|_| error(format!("this browser or computer has no {NAME}")))?;
        let device = oxivrm_wgpu::device_descriptor(&adapter);
        let (device, queue) = adapter.request_device(&device).await.map_err(|reason| {
            // It contains what the browser says, with its place in the code.
            let reason = reason.to_string();
            let reason = reason.lines().next().unwrap_or_default();
            let reason = reason.split_once("JsValue(").map_or(reason, |(_, reason)| reason);
            error(format!("this browser or computer cannot start {NAME}: {}", reason.trim_end_matches(')')))
        })?;
        // WebGL has no compute shaders, which work on images.
        let is_real = !IS_WEBGL && adapter.get_info().device_type != wgpu::DeviceType::Cpu;
        let loss = Arc::new(Loss::default());
        #[cfg(feature = "webgl")]
        loss.ask(&device);
        device.set_device_lost_callback({
            let loss = loss.clone();
            move |_, _| loss.tell()
        });
        let shortages = Arc::new(AtomicU32::new(0));
        // Without this, wgpu crashes with WebGL. With WebGPU the browser reports them all by itself.
        let on_error: Arc<dyn wgpu::UncapturedErrorHandler> = Arc::new({
            let (shortages, loss) = (shortages.clone(), loss.clone());
            move |error: wgpu::Error| {
                // Without a graphics card nothing can be made, which says nothing about what was asked for.
                if IS_WEBGL && loss.has_happened() {
                    return;
                }
                if matches!(error, wgpu::Error::OutOfMemory { .. }) {
                    shortages.fetch_add(1, Ordering::Relaxed);
                }
                if IS_WEBGL {
                    web_sys::console::error_1(&format!("oxivrm: {error}").into());
                }
            }
        });
        // A device has a single place for this. With WebGPU, that of a shared one is the other library's.
        if IS_WEBGL || !shares {
            device.on_uncaptured_error(on_error);
        }
        let window = match (&canvas, surface) {
            (Some(canvas), Some(surface)) if !shares => {
                let (width, height) = size_of(canvas, &device);
                let config = surface.get_default_config(&adapter, width, height);
                let mut config = config.ok_or_else(|| error("the GPU cannot draw to this canvas"))?;
                if !IS_WEBGL {
                    config.alpha_mode = wgpu::CompositeAlphaMode::PreMultiplied;
                }
                Some((surface, config))
            }
            _ => None,
        };
        let format = window.as_ref().map_or(wgpu::TextureFormat::Rgba8Unorm, |(_, config)| config.format);
        #[cfg_attr(not(feature = "share"), allow(unused_mut))]
        let mut renderer = Renderer::new(&device, &queue, format, quality);
        #[cfg(feature = "share")]
        if shares {
            renderer.prepare_apart();
            #[cfg(feature = "webgl")]
            renderer.leave_apart_depth(true);
        }
        #[cfg(feature = "webgl")]
        let watch = canvas.map(|canvas| Watch::new(canvas, loss.clone()));
        Ok(Self {
            device,
            queue,
            is_real,
            window,
            renderer,
            #[cfg(all(feature = "share", feature = "webgl"))]
            depth_copies: Vec::new(),
            #[cfg(all(feature = "share", feature = "webgl"))]
            view: 0,
            loss,
            shortages,
            #[cfg(feature = "webgl")]
            _watch: watch,
        })
    }
}

/// The size of the picture for a canvas. If the GPU has no textures that large, it is smaller.
fn size_of(canvas: &HtmlCanvasElement, device: &wgpu::Device) -> (u32, u32) {
    let (width, height) = (canvas.width().max(1), canvas.height().max(1));
    let (most, longest) = (device.limits().max_texture_dimension_2d, width.max(height));
    if longest <= most {
        return (width, height);
    }
    let fit = |side: u32| ((u64::from(side) * u64::from(most) / u64::from(longest)) as u32).max(1);
    (fit(width), fit(height))
}

impl Gpu {
    /// Which of several views the next picture for another library is.
    #[cfg(feature = "share")]
    fn choose_view(&mut self, view: usize, count: usize) {
        self.renderer.choose_apart_view(view, count);
        #[cfg(feature = "webgl")]
        {
            self.view = view;
            for copy in self.depth_copies.iter_mut().skip(count) {
                copy.clear(&self.device);
            }
            self.depth_copies.resize_with(count.max(view + 1), Default::default);
        }
    }

    fn show(&self) {
        if let Some((surface, config)) = &self.window {
            surface.configure(&self.device, config);
        }
    }
}

/// What shiny things reflect.
struct Reflections {
    /// The width of a panorama and its colors. `None` for a studio.
    panorama: Option<(u32, Colors)>,
    brightness: f32,
    turn: f32,
    diffuse: f32,
    toon: f32,
    /// They share memory with those of the renderer.
    made: Option<Surroundings>,
}

enum Colors {
    /// Four bytes for each pixel, as a canvas has them.
    Bytes(Vec<u8>),
    /// Three numbers for each pixel, in linear light.
    Linear(Vec<f32>),
}

impl Reflections {
    /// Makes them for this graphics card.
    fn on(&mut self, gpu: &Gpu) -> Option<Surroundings> {
        let (device, queue) = (&gpu.device, &gpu.queue);
        let panorama = |width: u32, colors: &[[f32; 3]]| {
            let height = colors.len() as u32 / width.max(1);
            Surroundings::from_panorama(device, queue, (width, height), colors)
        };
        self.made = match &self.panorama {
            None => Some(Surroundings::studio(device, queue)),
            Some((width, Colors::Bytes(pixels))) => {
                let pixels = pixels.as_chunks::<4>().0;
                let colors: Vec<_> = pixels.iter().map(|[r, g, b, _]| [*r, *g, *b].map(channel)).collect();
                panorama(*width, &colors)
            }
            Some((width, Colors::Linear(colors))) => panorama(*width, colors.as_chunks::<3>().0),
        };
        self.tuned()
    }

    fn tuned(&self) -> Option<Surroundings> {
        let mut all = self.made.clone()?;
        (all.brightness, all.turn) = (self.brightness, self.turn);
        (all.diffuse, all.toon) = (self.diffuse, self.toon);
        Some(all)
    }
}

/// A change of lighting that is under way.
struct Fade {
    from: Lighting,
    to: Lighting,
    seconds: f32,
    passed: f32,
}

/// What index.js needs and wraps.
#[wasm_bindgen]
impl Viewer {
    /// `Gpu.open` makes the second one.
    #[wasm_bindgen(constructor, skip_typescript)]
    pub fn new(canvas: Option<HtmlCanvasElement>, gpu: Gpu) -> Self {
        gpu.show();
        Self {
            canvas,
            gpu,
            scene: Scene::default(),
            camera: Camera::default(),
            eyes: None,
            lighting: Lighting::default(),
            fade: None,
            reflections: None,
            #[cfg(feature = "props")]
            lamps: None,
            #[cfg(feature = "layers")]
            layers: None,
            #[cfg(feature = "share")]
            clamps: false,
            #[cfg(feature = "share")]
            film: None,
            #[cfg(feature = "shaders")]
            shaders: Vec::new(),
            next: 0,
            characters: Vec::new(),
            #[cfg(feature = "props")]
            items: Vec::new(),
            #[cfg(feature = "share")]
            objects: None,
        }
    }

    /// Whether the graphics card was reset, so that nothing can be drawn anymore.
    #[wasm_bindgen(getter, skip_typescript)]
    pub fn lost(&self) -> bool {
        self.gpu.loss.has_happened()
    }

    /// Resolves when that has happened to this connection, or when it was replaced.
    #[wasm_bindgen(js_name = untilLost, skip_typescript)]
    pub fn until_lost(&self) -> js_sys::Promise {
        let loss = self.gpu.loss.clone();
        wasm_bindgen_futures::future_to_promise(std::future::poll_fn(move |context| {
            if loss.is_told.load(Ordering::Relaxed) {
                return Poll::Ready(Ok(JsValue::UNDEFINED));
            }
            if let Ok(mut waiting) = loss.waiting.lock() {
                *waiting = Some(context.waker().clone());
            }
            Poll::Pending
        }))
    }

    /// The longest side that a picture can have, in pixels.
    #[wasm_bindgen(getter, js_name = largestSide, skip_typescript)]
    pub fn largest_side(&self) -> u32 {
        self.gpu.device.limits().max_texture_dimension_2d
    }

    /// How often the graphics card had not enough memory for something. It tells late, so wait for
    /// `answer` before.
    #[wasm_bindgen(getter, skip_typescript)]
    pub fn shortages(&self) -> u32 {
        self.gpu.shortages.load(Ordering::Relaxed)
    }

    /// Resolves once the graphics card has told about all that went wrong so far.
    #[wasm_bindgen(skip_typescript)]
    pub fn answer(&self) -> js_sys::Promise {
        let scope = self.gpu.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let answer = scope.pop();
        wasm_bindgen_futures::future_to_promise(async move {
            answer.await;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Goes on with another connection to the graphics card. Everything keeps moving, but
    /// stays invisible until `renew` gets its file again.
    #[wasm_bindgen(js_name = replaceGpu, skip_typescript)]
    pub fn replace_gpu(&mut self, gpu: Gpu) {
        gpu.show();
        self.gpu = gpu;
        #[cfg(feature = "share")]
        {
            self.gpu.renderer.clamp_apart_colors(self.clamps);
            self.gpu.renderer.film_apart_colors(self.film);
        }
        let surroundings = self.reflections.as_mut().and_then(|r| r.on(&self.gpu));
        self.gpu.renderer.set_surroundings(surroundings);
        self.characters.iter().for_each(|c| c.borrow_mut().model = None);
        #[cfg(feature = "shaders")]
        self.shaders.iter().filter_map(|s| s.upgrade()).for_each(|s| s.borrow_mut().forget());
        #[cfg(feature = "props")]
        self.items.iter().for_each(|i| i.borrow_mut().model = None);
    }

    /// Reads a VRM file. Call `step` until it returns false, prepare the images and give them
    /// to `add`, then call `finish` or `renew`. `extras` is for `finish`.
    #[wasm_bindgen(js_name = beginAvatar, skip_typescript)]
    pub fn begin_avatar(
        &self,
        file: js_sys::Uint8Array,
        extras: bool,
        touch: bool,
        neck_shadow: f32,
    ) -> Result<Loading, JsError> {
        let gltf = open(&file)?;
        let vrm = Vrm::from_gltf(&gltf).map_err(error)?;
        let loader = self.gpu.renderer.loader(&self.gpu.device, &self.gpu.queue).neck_shadow(neck_shadow);
        Ok(Loading::avatar(file, gltf, vrm, loader, &self.gpu, extras, touch))
    }

    /// `Viewer.graphics` in index.d.ts.
    #[wasm_bindgen(getter, skip_typescript)]
    pub fn graphics(&self) -> String {
        if IS_WEBGL { "webgl".into() } else { "webgpu".into() }
    }

    /// Makes the pipelines that show an avatar, and throws them away. `makeAtOnce` in index.js
    /// learns from it which ones to ask the browser for.
    #[wasm_bindgen(skip_typescript)]
    pub fn rehearse(&self, loading: &Loading) {
        #[cfg_attr(not(feature = "props"), allow(irrefutable_let_patterns))]
        if let What::Avatar { vrm, .. } = &loading.what {
            self.gpu.renderer.rehearse(&self.scene, &vrm.materials, loading.loader.shadow_on_neck());
        }
    }

    /// The same with the beginning of a file whose rest is still on its way.
    #[wasm_bindgen(js_name = rehearseEarly, skip_typescript)]
    pub fn rehearse_early(&self, file: js_sys::Uint8Array, neck_shadow: f32) {
        let Ok(gltf) = open(&file) else { return };
        // Whatever is wrong with the file, reading all of it will tell.
        if let Ok(materials) = Vrm::materials_of(&gltf) {
            self.gpu.renderer.rehearse(&self.scene, &materials, neck_shadow);
        }
    }

    /// Makes the pipelines that show an avatar, now that the browser has them ready.
    #[wasm_bindgen(js_name = prepareFor, skip_typescript)]
    pub fn prepare_for(&self, loading: &Loading) {
        #[cfg_attr(not(feature = "props"), allow(irrefutable_let_patterns))]
        if let What::Avatar { vrm, .. } = &loading.what {
            let neck_shadow = loading.loader.shadow_on_neck();
            self.gpu.renderer.prepare_with_neck_shadow(&self.scene, vrm, neck_shadow);
        }
    }

    /// The same for the pipelines that images need.
    #[wasm_bindgen(js_name = rehearseImages, skip_typescript)]
    pub fn rehearse_images(&self) {
        if self.gpu.is_real {
            self.gpu.renderer.rehearse_images(&self.gpu.device);
        }
    }

    /// Like `beginAvatar`, for a glTF file without an avatar.
    #[cfg(feature = "props")]
    #[wasm_bindgen(js_name = beginProp, skip_typescript)]
    pub fn begin_prop(&self, file: js_sys::Uint8Array) -> Result<Loading, JsError> {
        let Gpu { device, queue, renderer, .. } = &self.gpu;
        let gltf = open(&file)?;
        let prop = oxivrm::Prop::from_gltf(&gltf).map_err(error)?;
        let jobs = oxivrm_wgpu::Model::images(device, queue, renderer, &gltf, &prop);
        Ok(Loading::prop(file, gltf, prop, renderer.loader(device, queue), jobs, &self.gpu))
    }

    /// Shows the avatar or prop, without the images that are missing, and returns it.
    #[wasm_bindgen(skip_typescript)]
    pub fn finish(&mut self, loading: Loading) -> Result<JsValue, JsError> {
        let Loading { gltf, what, loader, jobs, images, .. } = loading;
        let images = jobs.into_iter().zip(images);
        let key = self.next;
        self.next += 1;
        match what {
            What::Avatar { vrm, meshes, extras } => {
                let model = loader.load_with(&gltf, &vrm, meshes, images).map_err(error)?;
                drop(gltf);
                let avatar = Avatar::new(key, vrm, model, extras, &self.gpu);
                self.characters.push(avatar.0.clone());
                Ok(avatar.into())
            }
            #[cfg(feature = "props")]
            What::Prop(prop) => {
                let Gpu { device, queue, renderer, .. } = &self.gpu;
                let model = oxivrm_wgpu::Model::with_images(device, queue, renderer, &gltf, &prop, images);
                let prop = Prop::new(key, prop, model.map_err(error)?);
                self.items.push(prop.0.clone());
                Ok(prop.into())
            }
        }
    }

    /// Makes an avatar or prop visible again after `replaceGpu`. It keeps its pose and settings.
    #[wasm_bindgen(skip_typescript)]
    pub fn renew(&mut self, key: u32, loading: Loading) -> Result<(), JsError> {
        let Loading { gltf, what, loader, jobs, images, .. } = loading;
        let images = jobs.into_iter().zip(images);
        match what {
            What::Avatar { vrm, meshes, .. } => {
                if let Some(character) = self.characters.iter().find(|c| c.borrow().key == key) {
                    let model = loader.load_with(&gltf, &vrm, meshes, images).map_err(error)?;
                    #[cfg(feature = "shaders")]
                    character.borrow_mut().renew(model, &self.gpu.device);
                    #[cfg(not(feature = "shaders"))]
                    {
                        character.borrow_mut().model = Some(model);
                    }
                }
            }
            #[cfg(feature = "props")]
            What::Prop(prop) => {
                if let Some(item) = self.items.iter().find(|i| i.borrow().key == key) {
                    let Gpu { device, queue, renderer, .. } = &self.gpu;
                    let model =
                        oxivrm_wgpu::Model::with_images(device, queue, renderer, &gltf, &prop, images);
                    item.borrow_mut().set_model(model.map_err(error)?);
                }
            }
        }
        Ok(())
    }

    /// Stops showing an avatar or prop.
    #[wasm_bindgen(js_name = drop, skip_typescript)]
    pub fn drop_key(&mut self, key: u32) {
        self.characters.retain(|c| c.borrow().key != key);
        #[cfg(feature = "props")]
        self.items.retain(|i| i.borrow().key != key);
    }

    /// Sets what shiny things reflect: a panorama as `getImageData` gives it or with linear colors, a studio
    /// without either, or nothing without a brightness.
    #[wasm_bindgen(js_name = setSurroundings, skip_typescript)]
    #[allow(clippy::too_many_arguments)]
    pub fn set_surroundings(
        &mut self,
        brightness: Option<f32>,
        turn: f32,
        diffuse: f32,
        toon: f32,
        width: u32,
        pixels: Option<Vec<u8>>,
        linear: Option<Vec<f32>>,
    ) {
        let colors = linear.map(Colors::Linear).or(pixels.map(Colors::Bytes));
        let panorama = colors.map(|colors| (width, colors));
        self.reflections = brightness.map(|brightness| Reflections {
            panorama,
            brightness,
            turn,
            diffuse,
            toon,
            made: None,
        });
        let surroundings = self.reflections.as_mut().and_then(|r| r.on(&self.gpu));
        self.gpu.renderer.set_surroundings(surroundings);
    }

    /// Changes only the numbers, which costs nothing.
    #[cfg(feature = "share")]
    #[wasm_bindgen(js_name = tuneSurroundings, skip_typescript)]
    pub fn tune_surroundings(&mut self, brightness: f32, turn: f32, diffuse: f32, toon: f32) {
        if let Some(reflections) = &mut self.reflections {
            (reflections.brightness, reflections.turn) = (brightness, turn);
            (reflections.diffuse, reflections.toon) = (diffuse, toon);
            self.gpu.renderer.set_surroundings(reflections.tuned());
        }
    }

    /// Puts the camera at the eyes of an avatar, or back without one.
    #[wasm_bindgen(js_name = setEyes, skip_typescript)]
    pub fn set_eyes(&mut self, key: Option<u32>, fov: Option<f32>) {
        self.eyes = key.map(|key| (key, fov));
    }

    /// Switches the lamps of a prop on, or off without one.
    #[cfg(feature = "props")]
    #[wasm_bindgen(js_name = setLamps, skip_typescript)]
    pub fn set_lamps(&mut self, key: Option<u32>, brightness: Option<f32>) {
        self.lamps = key.map(|key| (key, brightness.unwrap_or(1.0)));
    }

    /// What is at a point of the canvas, in the pixels of the page. Uses the last picture's camera.
    #[cfg(feature = "touch")]
    #[wasm_bindgen(skip_typescript)]
    pub fn pick(&self, avatar: &Avatar, x: f32, y: f32) -> Result<JsValue, JsError> {
        let canvas =
            self.canvas.as_ref().ok_or_else(|| error("without a canvas of its own, use pickAlong"))?;
        let shown = (canvas.client_width().max(1) as u32, canvas.client_height().max(1) as u32);
        let (origin, direction) = self.scene.camera.ray(oxivrm::glam::Vec2::new(x, y), shown);
        hit(avatar, origin, direction)
    }

    /// What a ray hits first, which starts at the first three numbers and goes along the others.
    #[cfg(all(feature = "touch", feature = "share"))]
    #[wasm_bindgen(js_name = pickAlong, skip_typescript)]
    pub fn pick_along(&self, avatar: &Avatar, ray: &[f32]) -> Result<JsValue, JsError> {
        let &[x, y, z, right, up, back] = ray else { return Err(error("a ray has six numbers")) };
        hit(avatar, Vec3::new(x, y, z), Vec3::new(right, up, back))
    }

    /// Moves only the animations of all avatars on by `seconds`, and draws nothing. `frame` does it by itself.
    ///
    /// For pages that set the time of animations with `seek`: after `animate(0)`, `boneRotation` and
    /// `hipsPosition` tell the new pose, before the next picture. It takes back what `adjustBone` and `adjustHips`
    /// did for this frame, and `events` then has only what this call did.
    pub fn animate(&mut self, seconds: f32) {
        for character in &self.characters {
            character.borrow_mut().animate(seconds);
        }
    }

    /// Moves everything else on by `seconds` and draws it. Comes after `animate`.
    #[wasm_bindgen(skip_typescript)]
    pub fn draw(&mut self, seconds: f32) -> Result<(), JsValue> {
        self.advance(seconds);
        self.show(None).map(drop)
    }

    /// Like `draw`, into textures for another library. `whole` is the size of its picture.
    /// Returns `undefined` while the graphics card is lost, and otherwise an `Apart` of index.d.ts.
    /// `view` counts from 0 to `count`, for several cameras that see the same moment.
    #[cfg(feature = "share")]
    #[wasm_bindgen(js_name = drawApart, skip_typescript)]
    pub fn draw_apart(
        &mut self,
        seconds: f32,
        width: u32,
        height: u32,
        view: usize,
        count: usize,
    ) -> Result<JsValue, JsValue> {
        // The other views show the same moment.
        if view == 0 {
            self.advance(seconds);
        }
        self.gpu.choose_view(view, count);
        self.show(Some((width, height)))
    }
}

impl Viewer {
    /// Draws into the canvas, or into textures for a picture of that size.
    fn show(&mut self, apart: Option<(u32, u32)>) -> Result<JsValue, JsValue> {
        let characters: Vec<_> = self.characters.iter().map(|c| c.borrow()).collect();
        #[cfg(feature = "props")]
        let items: Vec<_> = self.items.iter().map(|i| i.borrow()).collect();
        self.scene.lighting.clone_from(&self.lighting);
        #[cfg(feature = "props")]
        if let Some((key, brightness)) = self.lamps
            && let Some(item) = items.iter().find(|i| i.key == key)
        {
            self.scene.lighting.lights.extend(oxivrm_wgpu::Light::from_prop(&item.prop, brightness));
        }

        self.scene.camera = self.camera;
        self.scene.first_person = None;
        let shown = || characters.iter().filter(|c| c.model.is_some());
        if let Some((key, fov)) = self.eyes
            && let Some(character) = characters.iter().find(|c| c.key == key)
            && let Some(eyes) = Camera::from_eyes(&character.vrm)
        {
            self.scene.camera = Camera { fov: fov.map_or(eyes.fov, f32::to_radians), ..eyes };
            self.scene.first_person = shown().position(|c| c.key == key);
        }

        if self.gpu.loss.has_happened() {
            return Ok(JsValue::UNDEFINED);
        }
        let Gpu {
            device,
            queue,
            window,
            renderer,
            #[cfg(all(feature = "share", feature = "webgl"))]
            depth_copies,
            #[cfg(all(feature = "share", feature = "webgl"))]
            view,
            ..
        } = &mut self.gpu;
        #[cfg(feature = "lines")]
        {
            let mut lines = Vec::new();
            for character in shown().filter(|c| c.shows_physics) {
                let vrm = &character.vrm;
                oxivrm::PhysicsView::default().lines(&vrm.springs, &vrm.nodes, &mut lines);
            }
            renderer.set_lines(device, queue, &lines, 0.3);
        }
        #[cfg(feature = "share")]
        if let Some(whole) = apart {
            let models: Vec<_> = shown().filter_map(|c| c.model.as_ref()).collect();
            #[cfg(not(feature = "props"))]
            let props = [];
            #[cfg(feature = "props")]
            let props: Vec<_> = items.iter().filter_map(|i| i.model.as_ref()).collect();
            #[cfg_attr(not(feature = "webgl"), allow(unused_mut))]
            let mut apart = renderer.render_apart(device, queue, whole, &self.scene, &models, &props);
            #[cfg(feature = "webgl")]
            if let Some(copy) = depth_copies.get_mut(*view)
                && apart.is_some_and(|apart| !copy.fill(device, &apart))
            {
                renderer.leave_apart_depth(false);
                apart = renderer.render_apart(device, queue, whole, &self.scene, &models, &props);
            }
            return Ok(apart.map_or(JsValue::UNDEFINED, |apart| crate::share::describe(device, &apart)));
        }
        let _ = apart;
        let (Some(canvas), Some((surface, config))) = (&self.canvas, window) else {
            return Err(error("without a canvas of its own, use drawApart").into());
        };
        let size = size_of(canvas, device);
        if size != (config.width, config.height) {
            (config.width, config.height) = size;
            surface.configure(device, config);
        }
        use wgpu::CurrentSurfaceTexture as Frame;
        let (Frame::Success(frame) | Frame::Suboptimal(frame)) = surface.get_current_texture() else {
            return Ok(JsValue::UNDEFINED);
        };
        let view = frame.texture.create_view(&Default::default());
        #[cfg(feature = "layers")]
        if let Some(layers) = &self.layers {
            // The page may change avatars and props while it draws, so nothing of them is borrowed then.
            drop(characters);
            let models: Vec<_> = self.characters.iter().map(|c| c.borrow_mut().model.take()).collect();
            let shown: Vec<_> = models.iter().flatten().collect();
            #[cfg(not(feature = "props"))]
            let props = [];
            #[cfg(feature = "props")]
            drop(items);
            #[cfg(feature = "props")]
            let prop_models: Vec<_> = self.items.iter().map(|i| i.borrow_mut().model.take()).collect();
            #[cfg(feature = "props")]
            let props: Vec<_> = prop_models.iter().flatten().collect();
            let samples = renderer.samples();
            let mut result = Ok(());
            renderer.render_with_layers(
                device,
                queue,
                &view,
                size,
                &self.scene,
                &shown,
                &props,
                &mut |layer| {
                    if result.is_ok() {
                        result = layers::call(layers, device, queue, samples, layer);
                    }
                },
            );
            queue.present(frame);
            for (character, model) in self.characters.iter().zip(models) {
                character.borrow_mut().model = model;
            }
            #[cfg(feature = "props")]
            for (item, model) in self.items.iter().zip(prop_models) {
                if let Some(model) = model {
                    item.borrow_mut().return_model(model);
                }
            }
            return result.map(|()| JsValue::UNDEFINED);
        }
        let models: Vec<_> = shown().filter_map(|c| c.model.as_ref()).collect();
        #[cfg(not(feature = "props"))]
        let props = [];
        #[cfg(feature = "props")]
        let props: Vec<_> = items.iter().filter_map(|i| i.model.as_ref()).collect();
        renderer.render_with_props(device, queue, &view, size, &self.scene, &models, &props);
        queue.present(frame);
        Ok(JsValue::UNDEFINED)
    }
}

/// The part of an avatar that a ray hits.
#[cfg(feature = "touch")]
fn hit(avatar: &Avatar, origin: Vec3, direction: Vec3) -> Result<JsValue, JsError> {
    let character = avatar.0.borrow();
    let body = character.body.as_ref();
    let body = body.ok_or_else(|| error("load the avatar with { touch: true } to use pick"))?;
    let Some(hit) = body.hit(&character.vrm.nodes, origin, direction) else {
        return Ok(JsValue::UNDEFINED);
    };
    Ok(object([
        ("bone", hit.bone.map_or(JsValue::UNDEFINED, |bone| bone.name().into())),
        ("position", list(hit.position.to_array())),
        ("normal", list(hit.normal.to_array())),
        ("distance", hit.distance.into()),
    ]))
}

impl Viewer {
    /// Moves everything on that comes after the animations.
    fn advance(&mut self, seconds: f32) {
        #[cfg(feature = "shaders")]
        self.shaders.iter().filter_map(|s| s.upgrade()).for_each(|s| s.borrow_mut().advance(seconds));
        let mut characters: Vec<_> = self.characters.iter().map(|c| c.borrow_mut()).collect();
        for character in &mut characters {
            #[cfg(feature = "shaders")]
            character.dress();
            let Character { vrm, model, .. } = &mut **character;
            vrm.update(seconds);
            if let Some(model) = model {
                model.update(&self.gpu.queue, vrm, seconds);
            }
            #[cfg(feature = "record")]
            if let Character { vrm, recorder: Some(recorder), .. } = &mut **character {
                recorder.record(seconds, vrm);
            }
        }
        #[cfg(feature = "props")]
        for item in &self.items {
            item.borrow_mut().update(&self.gpu.queue, seconds, characters.iter().map(|c| (c.key, &c.vrm)));
        }

        if let Some(fade) = &mut self.fade {
            fade.passed += seconds;
            let t = if fade.seconds > 0.0 { (fade.passed / fade.seconds).min(1.0) } else { 1.0 };
            self.lighting = fade.from.blend(&fade.to, t * t * (3.0 - 2.0 * t));
            if t >= 1.0 {
                self.fade = None;
            }
        }
    }
}

#[wasm_bindgen]
impl Viewer {
    /// Puts the camera at the first point, looking at the second. `fov` is the vertical
    /// field of view in degrees, 30 by default.
    #[wasm_bindgen(js_name = setCamera)]
    #[allow(clippy::too_many_arguments)]
    pub fn set_camera(&mut self, x: f32, y: f32, z: f32, to_x: f32, to_y: f32, to_z: f32, fov: Option<f32>) {
        let camera = Camera::look_at(Vec3::new(x, y, z), Vec3::new(to_x, to_y, to_z));
        self.camera = Camera { fov: fov.unwrap_or(30.0).to_radians(), ..camera };
    }

    /// Takes over the camera of another library: the matrix from the world to the camera, which looks
    /// along its -Z axis, the one from there to the picture, both column by column, and the
    /// closest distance that is drawn. Lens shifts and parts of a larger picture are fine.
    #[cfg(feature = "share")]
    #[wasm_bindgen(js_name = setCameraMatrices, skip_typescript)]
    pub fn set_camera_matrices(
        &mut self,
        view: &[f32],
        projection: &[f32],
        near: f32,
    ) -> Result<(), JsError> {
        let (Ok(view), Ok(p)) = (<[f32; 16]>::try_from(view), <[f32; 16]>::try_from(projection)) else {
            return Err(error("a matrix has 16 numbers"));
        };
        let camera = Camera { view: oxivrm::glam::Mat4::from_cols_array(&view), near, ..Camera::default() };
        self.camera = if p[11] == 0.0 {
            Camera { orthographic: Some(2.0 / p[5]), shift: Vec2::new(p[12], p[13]), ..camera }
        } else {
            Camera { fov: 2.0 * (1.0 / p[5]).atan(), shift: Vec2::new(-p[8], -p[9]), ..camera }
        };
        Ok(())
    }

    /// Lets objects of another library shade avatars, until it is called without a texture. For `View.objects`
    /// in index.d.ts, which describes them. Their texture has `side` pixels along each side.
    #[cfg(feature = "share")]
    #[wasm_bindgen(js_name = setObjects, skip_typescript)]
    pub fn set_objects(&mut self, depth: JsValue, side: u32, matrix: &[f32]) -> Result<(), JsError> {
        let Gpu { device, renderer, .. } = &mut self.gpu;
        if depth.is_undefined() {
            self.objects = None;
            renderer.set_apart_objects(device, None);
            return Ok(());
        }
        let depth: crate::share::Handle = depth.unchecked_into();
        let Ok(matrix) = <[f32; 16]>::try_from(matrix) else {
            return Err(error("a matrix has 16 numbers"));
        };
        if self.objects.as_ref().is_none_or(|(known, _)| *known != depth) {
            self.objects = Some((depth.clone(), crate::share::depth_of(device, depth, side)?));
        }
        let depth = self.objects.as_ref().map(|(_, view)| view);
        let matrix = oxivrm::glam::Mat4::from_cols_array(&matrix);
        renderer.set_apart_objects(device, depth.map(|depth| oxivrm_wgpu::ApartObjects { depth, matrix }));
        Ok(())
    }

    /// Like `setCamera`, but without perspective, as in side-scrolling games: everything is equally
    /// large at any distance, and the picture shows `height` meters from top to bottom.
    #[wasm_bindgen(js_name = setFlatCamera)]
    #[allow(clippy::too_many_arguments)]
    pub fn set_flat_camera(&mut self, x: f32, y: f32, z: f32, to_x: f32, to_y: f32, to_z: f32, height: f32) {
        let camera = Camera::look_at(Vec3::new(x, y, z), Vec3::new(to_x, to_y, to_z));
        self.camera = Camera { orthographic: Some(height), ..camera };
    }

    /// Changes the light to a mood, or to a `Light` of your own, over `seconds`.
    #[wasm_bindgen(js_name = setLighting, skip_typescript)]
    pub fn set_lighting(&mut self, light: &JsValue, seconds: Option<f32>) -> Result<(), JsError> {
        let (from, to) = (self.lighting.clone(), lighting(light)?);
        self.fade = Some(Fade { from, to, seconds: seconds.unwrap_or(0.0), passed: 0.0 });
        Ok(())
    }

    /// One color such as "#8090ff", or a second one for the bottom. Without any, the page
    /// shows through.
    #[wasm_bindgen(js_name = setBackground)]
    pub fn set_background(&mut self, top: Option<String>, bottom: Option<String>) -> Result<(), JsError> {
        self.scene.background = match (top, bottom) {
            (None, _) => Background::Transparent,
            (Some(color), None) => Background::Color(linear(&color)?),
            (Some(top), Some(bottom)) => Background::Gradient(linear(&top)?, linear(&bottom)?),
        };
        Ok(())
    }

    /// Plain MToon without extras, as other VRM viewers draw it.
    #[wasm_bindgen(js_name = setPlain)]
    pub fn set_plain(&mut self, plain: bool) {
        let lamp_shadows = self.scene.style.lamp_shadows;
        self.scene.style = Style { lamp_shadows, ..if plain { Style::PLAIN } else { Style::default() } };
        self.scene.glow = if plain { Glow { strength: 0.0, ..Glow::default() } } else { Glow::default() };
    }

    /// Changes parts of the style: those that a `Style` has.
    #[wasm_bindgen(js_name = setStyle, skip_typescript)]
    pub fn set_style(&mut self, style: &JsValue) -> Result<(), JsError> {
        restyle(style, &mut self.scene.style, &mut self.scene.glow)
    }

    /// For `frameApart`: whether your picture shows colors above 1 like 1, because it has no film curve or
    /// glow. Then the colors take half as much memory with the style `webMixing`, and the graphics card has
    /// less to do. Off by default. Say so before you load avatars. `film` is the exposure of the film curve in
    /// your picture, if it is the ACES curve. The colors then get it here, and `hasFilm` says so.
    #[cfg(feature = "share")]
    #[wasm_bindgen(js_name = clampColors)]
    pub fn clamp_colors(&mut self, clamps: bool, film: Option<f32>) {
        (self.clamps, self.film) = (clamps, film);
        self.gpu.renderer.clamp_apart_colors(clamps);
        self.gpu.renderer.film_apart_colors(film);
    }

    /// `Viewer.setLayers` in index.d.ts.
    #[cfg(feature = "layers")]
    #[wasm_bindgen(js_name = setLayers, skip_typescript)]
    pub fn set_layers(&mut self, layers: Option<js_sys::Object>) {
        self.layers = layers.map(Into::into);
    }

    /// Whether lamps cast shadows, besides the main light. Off by default. Each lamp takes about
    /// 4 MB of GPU memory. Does nothing at low quality.
    #[wasm_bindgen(js_name = setLampShadows)]
    pub fn set_lamp_shadows(&mut self, on: bool) {
        self.scene.style.lamp_shadows = on;
    }

    /// Bytes of GPU memory for the picture and the shadows, without avatars and props.
    #[wasm_bindgen(getter, js_name = gpuBytes)]
    pub fn gpu_bytes(&self) -> f64 {
        self.gpu.renderer.gpu_bytes() as f64
    }
}
