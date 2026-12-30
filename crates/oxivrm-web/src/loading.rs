use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
};

use oxivrm::{Gltf, Vrm};
use oxivrm_wgpu::{Compression, GpuImages, ImageJob, Loader, Meshes, ReadyImage, UploadedImage, wgpu};
use wasm_bindgen::prelude::*;

#[cfg(feature = "webgpu")]
use crate::values::object;
use crate::{avatar::Extras, error, viewer::Gpu};

/// An avatar or a prop that is not complete yet. index.js drives it.
#[wasm_bindgen(skip_typescript)]
pub struct Loading {
    /// What `gltf` reads from.
    file: js_sys::Uint8Array,
    pub(crate) gltf: Gltf,
    pub(crate) what: What,
    pub(crate) loader: Loader,
    pub(crate) jobs: Vec<ImageJob>,
    pub(crate) images: Vec<Result<UploadedImage, String>>,
    queue: wgpu::Queue,
    /// Works on the images that the browser has read, and where each belongs. `None` where the
    /// processor is faster, because there is no graphics card.
    gpu: Option<(GpuImages, Vec<usize>)>,
    steps: VecDeque<Step>,
}

#[allow(clippy::large_enum_variant)]
pub(crate) enum What {
    Avatar {
        vrm: Vrm,
        meshes: Meshes,
        extras: Extras,
    },
    #[cfg(feature = "props")]
    Prop(oxivrm::Prop),
}

thread_local! {
    /// The files that are being read. [`Gltf`] can go to other threads and objects of JavaScript
    /// can't, so it only knows the number of its file.
    static FILES: RefCell<HashMap<u32, js_sys::Uint8Array>> = RefCell::default();
}

/// Forgets a file once nothing reads it anymore.
struct FileNumber(u32);

impl Drop for FileNumber {
    fn drop(&mut self) {
        FILES.with_borrow_mut(|files| files.remove(&self.0));
    }
}

/// Reads a file that stays with JavaScript. The memory of WebAssembly never shrinks, so it should
/// not grow by a whole file.
pub(crate) fn open(file: &js_sys::Uint8Array) -> Result<Gltf, JsError> {
    let number = FILES.with_borrow_mut(|files| {
        let number = (0..).find(|number| !files.contains_key(number)).unwrap_or_default();
        files.insert(number, file.clone());
        FileNumber(number)
    });
    let read = move |start: usize, part: &mut [u8]| {
        // The closure has to own all of `number`, and not only what is in it.
        let FileNumber(number) = &number;
        let file = FILES.with_borrow(|files| files[number].clone());
        file.subarray(start as u32, (start + part.len()) as u32).copy_to(part);
    };
    Gltf::from_parts(file.length() as usize, read).map_err(error)
}

/// What there is to do besides the images. Each takes a moment, and `Meshes` several.
enum Step {
    Meshes,
    #[cfg(feature = "props")]
    Top,
    #[cfg(feature = "touch")]
    Body,
}

impl Loading {
    pub(crate) fn avatar(
        file: js_sys::Uint8Array,
        gltf: Gltf,
        vrm: Vrm,
        loader: Loader,
        gpu: &Gpu,
        extras: bool,
        touch: bool,
    ) -> Self {
        let steps = [
            Some(Step::Meshes),
            #[cfg(feature = "props")]
            extras.then_some(Step::Top),
            #[cfg(feature = "touch")]
            (extras && touch).then_some(Step::Body),
        ];
        let _ = (extras, touch);
        let jobs = loader.images(&gltf, &vrm);
        let what = What::Avatar { vrm, meshes: Meshes::default(), extras: Extras::default() };
        Self::new(file, gltf, what, loader, jobs, gpu, steps.into_iter().flatten().collect())
    }

    #[cfg(feature = "props")]
    pub(crate) fn prop(
        file: js_sys::Uint8Array,
        gltf: Gltf,
        prop: oxivrm::Prop,
        loader: Loader,
        jobs: Vec<ImageJob>,
        gpu: &Gpu,
    ) -> Self {
        Self::new(file, gltf, What::Prop(prop), loader, jobs, gpu, VecDeque::new())
    }

    #[allow(clippy::too_many_arguments)]
    fn new(
        file: js_sys::Uint8Array,
        gltf: Gltf,
        what: What,
        loader: Loader,
        jobs: Vec<ImageJob>,
        gpu: &Gpu,
        steps: VecDeque<Step>,
    ) -> Self {
        let images = vec![Err("it is damaged".into()); jobs.len()];
        let queue = gpu.queue.clone();
        let gpu = gpu.is_real.then(|| (GpuImages::new(&loader, jobs.len()), Vec::new()));
        Self { file, gltf, what, loader, jobs, images, queue, gpu, steps }
    }
}

#[wasm_bindgen]
impl Loading {
    /// How many images there are to prepare.
    #[wasm_bindgen(getter)]
    pub fn count(&self) -> usize {
        self.jobs.len()
    }

    /// Whether there are images in KTX2 files, which browsers cannot read.
    #[cfg(feature = "unpack")]
    #[wasm_bindgen(getter, js_name = hasKtx2)]
    pub fn has_ktx2(&self) -> bool {
        let json = &self.gltf.json;
        let is_ktx2 = |image: &oxivrm::gltf::Image| image.mime_type.as_deref() == Some("image/ktx2");
        json.images.iter().any(is_ktx2)
            || json.textures.iter().any(|texture| texture.extensions.contains_key("KHR_texture_basisu"))
    }

    /// The content of an image file.
    pub fn file(&self, index: usize) -> Option<js_sys::Uint8Array> {
        let image = self.jobs.get(index)?.image;
        if let Some(place) = self.gltf.image_place(image) {
            return Some(self.file.slice(place.start as u32, place.end as u32));
        }
        let bytes = self.gltf.image_bytes(image).ok()?;
        Some(js_sys::Uint8Array::from(&bytes[..]))
    }

    /// The size of an image file in bytes.
    pub fn size(&self, index: usize) -> usize {
        self.jobs.get(index).and_then(|job| self.gltf.image_size(job.image)).unwrap_or(0)
    }

    /// Whether `addBitmap` can take an image.
    #[wasm_bindgen(js_name = takesBitmap)]
    pub fn takes_bitmap(&self, index: usize) -> bool {
        self.gpu.is_some() && self.jobs.get(index).is_some_and(GpuImages::can_prepare)
    }

    /// Sends an image that the browser has read to the GPU, which does the rest. Its alpha must not
    /// be multiplied in, and its colors must be as they are in the file. If it fails, `add` can still
    /// take the image.
    #[wasm_bindgen(js_name = addBitmap)]
    pub fn add_bitmap(&mut self, index: usize, bitmap: web_sys::ImageBitmap) -> Result<(), JsValue> {
        let (Some(job), Some((images, places))) = (self.jobs.get(index), &mut self.gpu) else {
            return Err(error("it cannot take this image").into());
        };
        let (width, height) = (bitmap.width(), bitmap.height());
        let texture = images.texture(width, height).map_err(|e| JsValue::from(error(e)))?;
        copy(&self.queue, &bitmap, texture)?;
        images.add(*job, width, height);
        places.push(index);
        Ok(())
    }

    /// Waits for the images of `addBitmap`. Nothing else may be called meanwhile. Returns whether the
    /// GPU did them, which it doesn't if it was taken away.
    pub async fn settle(&mut self) -> bool {
        let used = self.gpu.take().filter(|(_, places)| !places.is_empty());
        let Some((images, places)) = used else { return true };
        let mut any = false;
        for (place, (_, image)) in places.into_iter().zip(images.finish().await) {
            any |= image.is_ok();
            self.images[place] = image;
        }
        any
    }

    /// Does a part of the work that needs no images. Returns whether there is more.
    pub fn step(&mut self) -> bool {
        #[cfg_attr(not(feature = "props"), allow(irrefutable_let_patterns))]
        let What::Avatar { vrm, meshes, extras } = &mut self.what else { return false };
        let _ = &extras;
        let done = match self.steps.front() {
            None => return false,
            Some(Step::Meshes) => !meshes.read_next(&self.gltf, vrm),
            #[cfg(feature = "props")]
            Some(Step::Top) => {
                extras.top = oxivrm::Mount::on_head(&self.gltf, vrm);
                true
            }
            #[cfg(feature = "touch")]
            Some(Step::Body) => {
                extras.body = Some(oxivrm::Body::new(&self.gltf, vrm));
                true
            }
        };
        if done {
            self.steps.pop_front();
        }
        !self.steps.is_empty()
    }

    /// Sends the result of `prepareImage` to the GPU. One at a time, because the memory of a
    /// tab grows but never shrinks, and so that the page can draw in between.
    pub fn add(&mut self, index: usize, image: &js_sys::Array) {
        if let Some(job) = self.jobs.get(index) {
            self.images[index] = self.loader.upload(*job, unpack(image));
        }
    }

    /// What `prepareImage` needs to know about it.
    pub fn settings(&self, index: usize) -> Option<Vec<u32>> {
        let job = self.jobs.get(index)?;
        Some(vec![job.srgb.into(), job.mipmaps.into(), job.max_size, number_of(job.compress)])
    }
}

/// Copies an image of the browser into the corner of a texture. wgpu can do this too, but it crashes if
/// the browser refuses, as browsers do when they are short of memory.
#[cfg(feature = "webgpu")]
fn copy(queue: &wgpu::Queue, bitmap: &web_sys::ImageBitmap, texture: &wgpu::Texture) -> Result<(), JsValue> {
    let queue = queue.as_webgpu().map(AsRef::<JsValue>::as_ref).ok_or("there is no WebGPU")?;
    let texture = texture.as_webgpu().map(AsRef::<JsValue>::as_ref);
    let source = object([("source", bitmap.into())]);
    let target = object([("texture", texture.into())]);
    let size = js_sys::Array::of2(&bitmap.width().into(), &bitmap.height().into());
    let copy = js_sys::Reflect::get(queue, &"copyExternalImageToTexture".into())?;
    copy.dyn_into::<js_sys::Function>()?.call3(queue, &source, &target, &size).map(drop)
}

/// WebGL never gets that far.
#[cfg(not(feature = "webgpu"))]
fn copy(_: &wgpu::Queue, _: &web_sys::ImageBitmap, _: &wgpu::Texture) -> Result<(), JsValue> {
    Err("there is no WebGPU".into())
}

/// Reads a PNG file and compresses the image, which is the slow part of loading. Works in a web
/// worker, and returns what `add` wants.
#[wasm_bindgen(js_name = prepareImage, skip_typescript)]
pub fn prepare_image(file: &[u8], settings: &[u32]) -> Result<js_sys::Array, JsError> {
    Ok(pack(job(settings)?.prepare(file).map_err(error)?))
}

/// Like `prepareImage`, for an image that the browser has read.
#[wasm_bindgen(js_name = preparePixels, skip_typescript)]
pub fn prepare_pixels(
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    settings: &[u32],
) -> Result<js_sys::Array, JsError> {
    Ok(pack(job(settings)?.prepare_pixels(width, height, pixels).map_err(error)?))
}

fn job(settings: &[u32]) -> Result<ImageJob, JsError> {
    let &[srgb, mipmaps, max_size, compress] = settings else { return Err(error("wrong settings")) };
    let compress = compression(compress);
    Ok(ImageJob { image: 0, srgb: srgb != 0, mipmaps: mipmaps != 0, max_size, compress })
}

fn pack(image: ReadyImage) -> js_sys::Array {
    let numbers = [image.width, image.height, image.levels, number_of(image.compressed)];
    let numbers = numbers.into_iter().map(JsValue::from);
    numbers.chain([js_sys::Uint8Array::from(&image.data[..]).into()]).collect()
}

const COMPRESSIONS: [Option<Compression>; 3] = [None, Some(Compression::Bc7), Some(Compression::Astc)];

/// JavaScript carries it between workers as a number.
fn number_of(compression: Option<Compression>) -> u32 {
    COMPRESSIONS.iter().position(|c| *c == compression).unwrap_or(0) as u32
}

fn compression(number: u32) -> Option<Compression> {
    COMPRESSIONS.get(number as usize).copied().flatten()
}

fn unpack(image: &js_sys::Array) -> ReadyImage {
    let number = |index| image.get(index).as_f64().unwrap_or(0.0) as u32;
    ReadyImage {
        width: number(0),
        height: number(1),
        levels: number(2),
        compressed: compression(number(3)),
        data: js_sys::Uint8Array::new(&image.get(4)).to_vec(),
    }
}
