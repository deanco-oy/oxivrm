//! Decodes images and uploads them, with mipmaps if the file asks for them.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
};

use image::ImageDecoder;
use oxivrm::Gltf;
use wgpu::util::DeviceExt;

#[cfg(feature = "astc")]
use crate::astc;
#[cfg(feature = "pack")]
use crate::pack::Layout;
use crate::{
    Quality, bc7, blocks, ktx2,
    memory::{Keeper, Memory, Owned},
};

/// Without the feature, no image is packed, and the compiler leaves out what is for them.
#[cfg(not(feature = "pack"))]
enum Layout {}

#[cfg(not(feature = "pack"))]
impl Layout {
    fn arrange(&self, _: &[u8], _: u32, _: u32) -> Vec<u8> {
        match *self {}
    }

    fn size(&self, _: u32, _: u32) -> (u32, u32) {
        match *self {}
    }
}

/// Uploads each image once, in the encoding it is used with.
pub(crate) struct Textures<'a> {
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    gltf: &'a Gltf,
    max_size: u32,
    compress: Option<Compression>,
    views: HashMap<(usize, bool), Option<UploadedImage>>,
    /// The first image with the same file, for images that the avatar holds more than once.
    originals: Vec<usize>,
    samplers: HashMap<Option<usize>, wgpu::Sampler>,
    /// How to pack images, and which of these each packed image uses.
    layouts: Vec<Layout>,
    packed: HashMap<usize, usize>,
    /// Whether to send images off as soon as they are ready.
    pub submits: bool,
    pub bytes: u64,
    pub warnings: Vec<String>,
}

impl<'a> Textures<'a> {
    pub fn new(device: &'a wgpu::Device, queue: &'a wgpu::Queue, gltf: &'a Gltf, quality: Quality) -> Self {
        let compress = Compression::of(device.features()).filter(|_| quality != Quality::High);
        let max_size = quality.texture_size().min(device.limits().max_texture_dimension_2d);
        let (views, samplers) = (HashMap::new(), HashMap::new());
        let sizes: Vec<_> = (0..gltf.json.images.len()).map(|image| gltf.image_size(image)).collect();
        let mut same_size: HashMap<usize, u32> = HashMap::new();
        sizes.iter().flatten().for_each(|size| *same_size.entry(*size).or_insert(0) += 1);
        // Only files of the same size can be equal, and most have a size of their own.
        let mut first = HashMap::new();
        let mut originals: Vec<usize> = (0..sizes.len()).collect();
        for (i, size) in sizes.iter().enumerate() {
            if size.is_some_and(|size| same_size[&size] > 1)
                && let Ok(file) = gltf.image_bytes(i)
            {
                originals[i] = *first.entry(file).or_insert(i);
            }
        }
        Self {
            device,
            queue,
            gltf,
            max_size,
            compress,
            views,
            originals,
            samplers,
            layouts: Vec::new(),
            packed: HashMap::new(),
            submits: true,
            bytes: 0,
            warnings: Vec::new(),
        }
    }

    /// The images that textures need. The flags say which hold colors.
    pub fn jobs(&self, textures: impl Iterator<Item = (usize, bool)>) -> Vec<ImageJob> {
        let mut images: Vec<_> = textures.filter_map(|(t, srgb)| Some((self.image(t)?, srgb))).collect();
        images.sort_unstable();
        images.dedup();
        let (max_size, compress) = (self.max_size, self.compress);
        let job =
            |(image, srgb)| ImageJob { image, srgb, mipmaps: self.needs_mipmaps(image), max_size, compress };
        images.into_iter().map(job).collect()
    }

    /// Reads and uploads images, several at a time, except those that are `uploaded`.
    pub fn load(&mut self, mut jobs: Vec<ImageJob>, uploaded: &mut dyn Iterator<Item = Uploaded>) {
        let gltf = self.gltf;
        let (layouts, packed) = (std::mem::take(&mut self.layouts), std::mem::take(&mut self.packed));
        let prepare = |job: ImageJob| {
            let file = gltf.image_bytes(job.image).map_err(|e| e.to_string());
            let layout = packed.get(&job.image).map(|&layout| &layouts[layout]);
            (job, file.and_then(|file| job.prepare_packed(&file, layout)))
        };
        let mut store = |(job, image): Uploaded| {
            let view = match image {
                Ok(image) => {
                    self.bytes += image.bytes;
                    Some(image)
                }
                Err(error) => {
                    self.warnings
                        .push(format!("image {} cannot be read and is left out: {error}", job.image));
                    None
                }
            };
            self.views.insert((job.image, job.srgb), view);
        };
        let (device, queue, submits) = (self.device, self.queue, self.submits);
        let send_off = |(job, ready): (ImageJob, Result<ReadyImage, String>)| {
            (job, ready.and_then(|ready| UploadedImage::new(device, queue, submits, job, ready)))
        };
        for (job, image) in uploaded {
            let wanted = |other: &ImageJob| *other == job && !packed.contains_key(&job.image);
            if let Some(at) = jobs.iter().position(wanted) {
                jobs.remove(at);
                store((job, image));
            }
        }
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let workers = cores.min(WORKERS).min(jobs.len());
        // Browsers have no threads.
        if workers < 2 {
            jobs.into_iter().map(prepare).map(send_off).for_each(store);
        } else {
            let jobs = Mutex::new(jobs.into_iter());
            let next = || jobs.lock().ok()?.next();
            std::thread::scope(|scope| {
                // Without room to queue, no more images are in memory than there are workers.
                let (send, receive) = mpsc::sync_channel(0);
                for _ in 0..workers {
                    let (send, next, prepare) = (send.clone(), &next, &prepare);
                    scope.spawn(move || {
                        while let Some(job) = next() {
                            if send.send(prepare(job)).is_err() {
                                break;
                            }
                        }
                    });
                }
                drop(send);
                receive.into_iter().map(send_off).for_each(&mut store);
            });
        }
        self.warnings.sort();
    }

    /// Packs images that share texture coordinates.
    #[cfg(feature = "pack")]
    pub fn pack(&mut self, images: impl IntoIterator<Item = usize>, layout: Layout) {
        self.packed.extend(images.into_iter().map(|image| (image, self.layouts.len())));
        self.layouts.push(layout);
    }

    /// The size that an image gets before it is packed. `None` if it cannot be
    /// read or has a single color, so that packing makes no difference to it.
    #[cfg(feature = "pack")]
    pub fn size(&self, image: usize) -> Option<(u32, u32)> {
        let bytes = self.gltf.image_bytes(image).ok()?;
        let reader = || image::ImageReader::new(std::io::Cursor::new(&bytes[..])).with_guessed_format();
        let size = ktx2::size(&bytes).or_else(|| reader().ok()?.into_dimensions().ok());
        let (mut width, mut height) = size?;
        if width.min(height) < 64 && single_color(&decode(&bytes).ok()?) {
            return None;
        }
        while width.max(height) > self.max_size {
            (width, height) = ((width / 2).max(1), (height / 2).max(1));
        }
        Some((width, height))
    }

    /// The image of a texture, or the first one with the same file.
    pub fn image(&self, texture: usize) -> Option<usize> {
        let image = self.gltf.json.textures.get(texture)?.source?;
        Some(self.originals.get(image).copied().unwrap_or(image))
    }

    /// The view of a loaded glTF texture, or `None` if it cannot be read.
    pub fn view(&self, texture: usize, srgb: bool) -> Option<UploadedImage> {
        self.views.get(&(self.image(texture)?, srgb))?.clone()
    }

    pub fn needs_mipmaps(&self, image: usize) -> bool {
        let json = &self.gltf.json;
        let filter = |sampler: Option<usize>| json.samplers.get(sampler?)?.min_filter;
        let shows = |t: &oxivrm::gltf::Texture| t.source.and_then(|i| self.originals.get(i)) == Some(&image);
        json.textures.iter().any(|t| shows(t) && uses_mipmaps(filter(t.sampler)))
    }

    pub fn sampler(&mut self, texture: Option<usize>) -> wgpu::Sampler {
        let json = &self.gltf.json;
        let index = texture.and_then(|t| json.textures.get(t)?.sampler);
        let create = || {
            let settings = index.and_then(|i| json.samplers.get(i).cloned()).unwrap_or_default();
            let wrap = |mode: Option<u32>| match mode {
                Some(33071) => wgpu::AddressMode::ClampToEdge,
                Some(33648) => wgpu::AddressMode::MirrorRepeat,
                _ => wgpu::AddressMode::Repeat,
            };
            let filter = |nearest| if nearest { wgpu::FilterMode::Nearest } else { wgpu::FilterMode::Linear };
            let mag_nearest = settings.mag_filter == Some(9728);
            let min_nearest = matches!(settings.min_filter, Some(9728 | 9984 | 9986));
            let mipmaps = uses_mipmaps(settings.min_filter);
            self.device.create_sampler(&wgpu::SamplerDescriptor {
                address_mode_u: wrap(settings.wrap_s),
                address_mode_v: wrap(settings.wrap_t),
                mag_filter: filter(mag_nearest),
                min_filter: filter(min_nearest),
                // Some files ask for a sudden change between mipmaps, but that only shows as edges.
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                lod_max_clamp: if mipmaps { 32.0 } else { 0.0 },
                // The GPU allows this only if everything is blended.
                anisotropy_clamp: if mag_nearest || min_nearest { 1 } else { 4 },
                ..Default::default()
            })
        };
        self.samplers.entry(index).or_insert_with(create).clone()
    }
}

/// How many images are decoded at once. More would be faster, but each takes about
/// 25 MB of memory while it is worked on.
const WORKERS: usize = 4;

/// An image of an avatar that has to be read, and in which form the GPU wants it.
/// [`Loader::images`](crate::Loader::images) lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageJob {
    /// Index of the glTF image.
    pub image: usize,
    /// Whether it holds colors, and not directions or amounts.
    pub srgb: bool,
    /// Whether it needs smaller copies of itself.
    pub mipmaps: bool,
    /// Larger images are halved until they fit.
    pub max_size: u32,
    /// How to compress it, if it can be.
    pub compress: Option<Compression>,
}

/// A form in which GPUs read textures that take a quarter of the memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    /// For desktop GPUs and some phones.
    Bc7,
    /// For phones and tablets. Blocks have 4x4 pixels. Needs the feature `astc`.
    Astc,
}

impl Compression {
    /// The one to use on a device with these features.
    pub(crate) fn of(features: wgpu::Features) -> Option<Self> {
        let all = [Self::Bc7, Self::Astc];
        all.into_iter().find(|c| Self::features().contains(c.feature()) && features.contains(c.feature()))
    }

    fn feature(self) -> wgpu::Features {
        match self {
            Self::Bc7 => wgpu::Features::TEXTURE_COMPRESSION_BC,
            Self::Astc => wgpu::Features::TEXTURE_COMPRESSION_ASTC,
        }
    }

    /// What devices need for the forms that are built in.
    pub(crate) fn features() -> wgpu::Features {
        match cfg!(feature = "astc") {
            true => Self::Bc7.feature() | Self::Astc.feature(),
            false => Self::Bc7.feature(),
        }
    }

    pub(crate) fn format(self, srgb: bool) -> wgpu::TextureFormat {
        match self {
            Self::Bc7 if srgb => wgpu::TextureFormat::Bc7RgbaUnormSrgb,
            Self::Bc7 => wgpu::TextureFormat::Bc7RgbaUnorm,
            Self::Astc => wgpu::TextureFormat::Astc {
                block: wgpu::AstcBlock::B4x4,
                channel: if srgb { wgpu::AstcChannel::UnormSrgb } else { wgpu::AstcChannel::Unorm },
            },
        }
    }

    /// Compresses an RGBA8 image. Also returns the share of blocks that lost a visible amount
    /// of color. `None` if this form is not built in.
    fn compress(self, pixels: &[u8], width: u32, height: u32) -> Option<(Vec<u8>, f32)> {
        match self {
            Self::Bc7 => Some(blocks::compress(pixels, width, height, bc7::encode)),
            #[cfg(feature = "astc")]
            Self::Astc => Some(blocks::compress(pixels, width, height, astc::encode)),
            #[cfg(not(feature = "astc"))]
            Self::Astc => None,
        }
    }
}

impl ImageJob {
    /// Reads the content of a PNG, JPEG, WebP or KTX2 file. This is the slow part of loading,
    /// and needs nothing but the file.
    pub fn prepare(&self, file: &[u8]) -> Result<ReadyImage, String> {
        self.prepare_packed(file, None)
    }

    /// Like [`prepare`](Self::prepare), for an image that something else has read, such as a
    /// browser. `pixels` holds red, green, blue and alpha, not multiplied, from the top left
    /// corner row by row.
    pub fn prepare_pixels(&self, width: u32, height: u32, mut pixels: Vec<u8>) -> Result<ReadyImage, String> {
        let count = (width as usize).checked_mul(height as usize).and_then(|count| count.checked_mul(4));
        let count =
            count.filter(|count| (1..=pixels.len()).contains(count)).ok_or("it has too few pixels")?;
        pixels.truncate(count);
        let image = image::RgbaImage::from_raw(width, height, pixels).ok_or("it has too few pixels")?;
        Ok(ReadyImage::new(image, self.srgb, self.mipmaps, self.max_size, self.compress, None))
    }

    fn prepare_packed(&self, file: &[u8], layout: Option<&Layout>) -> Result<ReadyImage, String> {
        let image = decode(file).map_err(|e| e.to_string())?;
        Ok(ReadyImage::new(image, self.srgb, self.mipmaps, self.max_size, self.compress, layout))
    }
}

/// An image and what became of it.
pub(crate) type Uploaded = (ImageJob, Result<UploadedImage, String>);

/// An image on the GPU, from [`Loader::upload`](crate::Loader::upload).
#[derive(Debug, Clone)]
pub struct UploadedImage {
    pub(crate) view: wgpu::TextureView,
    bytes: u64,
    /// Shared by all materials that show it, also those of copies.
    _memory: Arc<Memory>,
}

impl UploadedImage {
    pub(crate) fn texture(&self) -> &wgpu::Texture {
        self.view.texture()
    }

    #[cfg(test)]
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }

    pub(crate) fn of(keeper: &Keeper, texture: &wgpu::Texture, bytes: u64) -> Self {
        let memory = Arc::new(keeper.keep([Owned::Texture(texture)]));
        Self { view: texture.create_view(&Default::default()), bytes, _memory: memory }
    }

    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        submits: bool,
        job: ImageJob,
        ready: ReadyImage,
    ) -> Result<Self, String> {
        ready.check(device)?;
        let format = match ready.compressed {
            Some(compression) => compression.format(job.srgb),
            None if job.srgb => wgpu::TextureFormat::Rgba8UnormSrgb,
            None => wgpu::TextureFormat::Rgba8Unorm,
        };
        let ReadyImage { data, width, height, levels, .. } = ready;
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let bytes = data.len() as u64;
        let descriptor = wgpu::TextureDescriptor {
            label: Some("oxivrm texture"),
            size,
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | READABLE,
            view_formats: &[],
            #[cfg(not(oxivrm_wgpu30))]
            texture_binding_view_dimension: None,
        };
        let order = wgpu::util::TextureDataOrder::MipMajor;
        let texture = device.create_texture_with_data(queue, &descriptor, order, &data);
        // Sends the image off now, so that the copies of all images are not in memory at once.
        if submits {
            queue.submit([]);
            let _ = device.poll(wgpu::PollType::Poll);
        }
        Ok(Self::of(&Keeper::new(device, queue), &texture, bytes))
    }
}

/// An image in the form that the GPU stores, from [`ImageJob::prepare`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct ReadyImage {
    /// Every mipmap, from large to small.
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// How many mipmaps there are, with the image itself.
    pub levels: u32,
    /// The form of the data, or `None` for RGBA8.
    pub compressed: Option<Compression>,
}

impl ReadyImage {
    /// It may have come from elsewhere, and wgpu panics if anything is wrong.
    fn check(&self, device: &wgpu::Device) -> Result<(), String> {
        let Self { width, height, levels, compressed, .. } = *self;
        let sizes = 1..=device.limits().max_texture_dimension_2d;
        let blocks = width % 4 == 0 && height % 4 == 0;
        let can_read = |c: Compression| blocks && device.features().contains(c.feature());
        let fits = sizes.contains(&width)
            && sizes.contains(&height)
            && (1..=width.max(height).ilog2() + 1).contains(&levels)
            && compressed.is_none_or(can_read);
        let bytes = |level: u32| {
            let (width, height) = ((width >> level).max(1) as usize, (height >> level).max(1) as usize);
            if compressed.is_some() {
                width.div_ceil(4) * height.div_ceil(4) * 16
            } else {
                width * height * 4
            }
        };
        match fits && (0..levels).map(bytes).sum::<usize>() == self.data.len() {
            true => Ok(()),
            false => Err("its prepared data is wrong".into()),
        }
    }

    fn new(
        image: image::RgbaImage,
        srgb: bool,
        mipmaps: bool,
        max_size: u32,
        compress: Option<Compression>,
        layout: Option<&Layout>,
    ) -> Self {
        let (mut width, mut height) = image.dimensions();
        let mut level = image.into_raw();
        let tables = Tables::new(srgb);
        while width.max(height) > max_size {
            level = tables.halve(&level, width, height);
            (width, height) = ((width / 2).max(1), (height / 2).max(1));
        }
        let large = width * height > SMALL;
        if let Some(layout) = layout {
            level = layout.arrange(&level, width, height);
            (width, height) = layout.size(width, height);
        }
        // Some files hold large images of a single color.
        if single_color(&level) {
            level.truncate(4);
            (width, height) = (1, 1);
        }
        // The GPU takes compressed images only in whole blocks, and tiny ones gain nothing.
        let fits = width % 4 == 0 && height % 4 == 0 && width.min(height) >= 16;
        let size = (width, height);
        let levels = if mipmaps { width.max(height).ilog2() + 1 } else { 1 };
        let first = compress.filter(|_| fits).and_then(|c| Some((c, c.compress(&level, width, height)?)));
        // Small palettes put unrelated colors next to each other, which blocks cannot keep apart.
        let first = first.filter(|(_, (_, damaged))| large || *damaged < DAMAGED);
        let (compressed, mut data) = match first {
            Some((compression, (data, _))) => (Some(compression), data),
            None if levels == 1 => (None, std::mem::take(&mut level)),
            None => (None, level.clone()),
        };
        for _ in 1..levels {
            level = tables.halve(&level, width, height);
            (width, height) = ((width / 2).max(1), (height / 2).max(1));
            match compressed.and_then(|c| c.compress(&level, width, height)) {
                Some((blocks, _)) => data.extend(blocks),
                None => data.extend_from_slice(&level),
            }
        }
        Self { data, width: size.0, height: size.1, levels, compressed }
    }
}

/// The number of pixels, if that many fit into memory.
fn size_of_image(width: u32, height: u32) -> image::ImageResult<usize> {
    // In 32 bits, as in browsers, the product of the sides could overflow.
    let count = (width as usize).saturating_mul(height as usize);
    if count >= 1 << 27 {
        let kind = image::error::LimitErrorKind::InsufficientMemory;
        return Err(image::ImageError::Limits(image::error::LimitError::from_kind(kind)));
    }
    Ok(count)
}

fn decode(file: &[u8]) -> image::ImageResult<image::RgbaImage> {
    let wrong = || image::ImageError::IoError(std::io::ErrorKind::InvalidData.into());
    if let Some((width, height)) = ktx2::size(file) {
        size_of_image(width, height)?;
        let pixels = ktx2::decode(file).map_err(|e| image::ImageError::IoError(std::io::Error::other(e)))?;
        return image::RgbaImage::from_raw(width, height, pixels).ok_or_else(wrong);
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(file)).with_guessed_format()?;
    let decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    let count = size_of_image(width, height)?;
    // The common formats are read in place, because a second copy of a large image adds up.
    let mut pixels = match decoder.color_type() {
        image::ColorType::Rgb8 | image::ColorType::Rgba8 => vec![0; count * 4],
        _ => return Ok(image::DynamicImage::from_decoder(decoder)?.into_rgba8()),
    };
    let size = decoder.total_bytes() as usize;
    decoder.read_image(&mut pixels[..size])?;
    if size == count * 3 {
        for i in (0..count).rev() {
            let [r, g, b] = [pixels[i * 3], pixels[i * 3 + 1], pixels[i * 3 + 2]];
            pixels[i * 4..i * 4 + 4].copy_from_slice(&[r, g, b, 255]);
        }
    }
    image::RgbaImage::from_raw(width, height, pixels).ok_or_else(wrong)
}

fn single_color(pixels: &[u8]) -> bool {
    pixels.as_chunks::<4>().0.iter().all(|pixel| *pixel == pixels[..4])
}

/// Avatars often ask for none, because their textures hold parts that must not blend.
fn uses_mipmaps(min_filter: Option<u32>) -> bool {
    !matches!(min_filter, Some(9728 | 9729))
}

/// Tests look at the results.
pub(crate) const READABLE: wgpu::TextureUsages =
    if cfg!(test) { wgpu::TextureUsages::COPY_SRC } else { wgpu::TextureUsages::empty() };
/// Up to this many pixels, a texture is only compressed if that hardly changes it.
pub(crate) const SMALL: u32 = 512 * 512;
/// The share of damaged blocks from which small textures stay as they are.
pub(crate) const DAMAGED: f32 = 0.002;

/// Lookup tables that let mipmaps average colors in linear light.
pub(crate) struct Tables {
    pub to_linear: [f32; 256],
    pub from_linear: [u8; 4096],
}

impl Tables {
    pub fn new(srgb: bool) -> Self {
        let decode = |c: f32| match srgb {
            false => c,
            true if c <= 0.04045 => c / 12.92,
            true => ((c + 0.055) / 1.055).powf(2.4),
        };
        let encode = |c: f32| match srgb {
            false => c,
            true if c <= 0.0031308 => c * 12.92,
            true => 1.055 * c.powf(1.0 / 2.4) - 0.055,
        };
        Self {
            to_linear: std::array::from_fn(|i| decode(i as f32 / 255.0)),
            from_linear: std::array::from_fn(|i| (encode(i as f32 / 4095.0) * 255.0).round() as u8),
        }
    }

    /// Half the size, averaging each block of four pixels.
    fn halve(&self, pixels: &[u8], width: u32, height: u32) -> Vec<u8> {
        let (row, height) = (width as usize * 4, height as usize);
        let new_row = (width as usize / 2).max(1) * 4;
        let mut out = vec![0; new_row * (height / 2).max(1)];
        for (y, line) in out.chunks_exact_mut(new_row).enumerate() {
            let [above, below] = [y * 2, (y * 2 + 1).min(height - 1)].map(|y| &pixels[y * row..][..row]);
            self.halve_row(above, below, line);
        }
        out
    }

    /// A function of its own, because browsers replace slow code with fast code only between two calls.
    #[inline(never)]
    fn halve_row(&self, above: &[u8], below: &[u8], out: &mut [u8]) {
        let average = |four: [&[u8; 4]; 4]| {
            let color = |channel: usize| {
                let [a, b, c, d] = four.map(|pixel| self.to_linear[usize::from(pixel[channel])]);
                let share = (a + b + c + d) * 0.25 * 4095.0;
                // Like `round`, which WebAssembly has no instruction for.
                let whole = share as usize;
                self.from_linear[(whole + usize::from(share - whole as f32 >= 0.5)).min(4095)]
            };
            let alpha = four.iter().map(|pixel| u32::from(pixel[3])).sum::<u32>();
            [color(0), color(1), color(2), ((alpha + 2) / 4) as u8]
        };
        let [above, below] = [above, below].map(|line| line.as_chunks::<4>().0);
        let out = out.as_chunks_mut::<4>().0;
        if let ([a], [b]) = (above, below) {
            out[0] = average([a, a, b, b]);
            return;
        }
        let pairs = above.as_chunks::<2>().0.iter().zip(below.as_chunks::<2>().0);
        for (([a, b], [c, d]), pixel) in pairs.zip(out) {
            *pixel = average([a, b, c, d]);
        }
    }
}
