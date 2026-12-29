//! Prepares images on the GPU, for browsers, which read image files much faster than Rust can
//! in a web page and send them there directly. The results are the same as [`ReadyImage`]s.

use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Poll, Waker};

use bytemuck::{Pod, Zeroable, bytes_of, cast_slice};
use wgpu::{BindingResource, BindingType, BufferUsages, ShaderStages, TextureFormat, TextureUsages};

use crate::{
    Compression, ImageJob, Loader, ReadyImage, UploadedImage,
    blocks::BLOCK,
    lazy::Lazy,
    memory::{Memory, Owned},
    posing::filled_buffer,
    renderer::{group, layout},
    texture::{DAMAGED, READABLE, SMALL, Tables},
};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    size: [u32; 2],
    start: u32,
    row: u32,
    slot: u32,
    level: u32,
    unused: [u32; 2],
}

/// What the GPU says about an image.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Report {
    first: [u8; 4],
    differs: u32,
    damaged: u32,
}

/// What every image needs. Loaders share it.
pub(crate) struct ImagePipelines {
    image_layout: wgpu::BindGroupLayout,
    blocks_layout: wgpu::BindGroupLayout,
    smaller_layout: wgpu::BindGroupLayout,
    halve: Lazy<wgpu::ComputePipeline>,
    inspect: Lazy<wgpu::ComputePipeline>,
    compress: Lazy<wgpu::ComputePipeline>,
}

impl ImagePipelines {
    pub fn new(device: &wgpu::Device) -> Self {
        let buffer = |ty| BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None };
        let storage = |read_only| buffer(wgpu::BufferBindingType::Storage { read_only });
        let image = BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let target = BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: TextureFormat::Rgba8Unorm,
            view_dimension: wgpu::TextureViewDimension::D2,
        };
        let compute = ShaderStages::COMPUTE;
        let uniform = buffer(wgpu::BufferBindingType::Uniform);
        let image_layout = layout(device, compute, &[uniform, image, storage(false)]);
        let blocks_layout = layout(device, compute, &[storage(false)]);
        let smaller_layout = layout(device, compute, &[target, storage(true)]);
        let shader = device.create_shader_module(wgpu::include_wgsl!("shaders/images.wgsl"));
        let pipeline = |entry: &'static str, layouts: &[Option<&wgpu::BindGroupLayout>]| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("oxivrm images"),
                bind_group_layouts: layouts,
                immediate_size: 0,
            });
            let (device, shader) = (device.clone(), shader.clone());
            Lazy::new(move || {
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(entry),
                    layout: Some(&layout),
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: None,
                })
            })
        };
        Self {
            halve: pipeline("halve", &[Some(&image_layout), Some(&smaller_layout)]),
            inspect: pipeline("inspect", &[Some(&image_layout)]),
            compress: pipeline("compress", &[Some(&image_layout), Some(&blocks_layout)]),
            image_layout,
            blocks_layout,
            smaller_layout,
        }
    }

    /// See [`Renderer::rehearse`](crate::Renderer::rehearse).
    pub fn rehearse(&self, compresses: bool) {
        self.halve.rehearse();
        self.inspect.rehearse();
        if compresses {
            self.compress.rehearse();
        }
    }
}

/// An image that the GPU works on.
struct Work {
    job: ImageJob,
    image: UploadedImage,
    /// For small images that were compressed: the number of blocks, and what to go back to if it
    /// did them no good.
    compressed: Option<(u32, Kept)>,
}

/// A copy of an uncompressed image, with its smaller copies.
struct Kept {
    width: u32,
    height: u32,
    /// Which of [`GpuImages::kept`] it is in, and where each level starts there.
    buffer: usize,
    starts: Vec<u64>,
}

/// The size of the texture that all images take turns with. Larger ones get a larger one.
const COMMON: u32 = 2048;
/// The least that buffers take, so that a few serve all images.
const LARGE: u64 = 8 << 20;

/// Compresses images with the GPU and makes their smaller copies. This is for programs that have
/// something faster than Rust to read image files, such as browsers. For each of
/// [`Loader::images`], write into the top left corner of the [`texture`](Self::texture) and
/// [`add`](Self::add) it. Give [`Loader::load_with`] what [`finish`](Self::finish) returns.
///
/// It needs compute shaders, which WebGL 2 lacks.
pub struct GpuImages {
    loader: Loader,
    reports: wgpu::Buffer,
    works: Vec<Work>,
    most: u32,
    /// What the images take turns with, so that all of them together need little memory.
    texture: Option<wgpu::Texture>,
    blocks: Option<wgpu::Buffer>,
    /// Small images that may go back to being uncompressed, and how much of the last buffer is used.
    kept: Vec<wgpu::Buffer>,
    used: u64,
    /// By whether the image holds colors.
    tables: [Option<wgpu::Buffer>; 2],
    /// For when loading ends early.
    memory: Memory,
}

impl GpuImages {
    /// For up to `most` images.
    pub fn new(loader: &Loader, most: usize) -> Self {
        let most = most.max(1) as u32;
        let reports = loader.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("oxivrm reports"),
            size: u64::from(most) * size_of::<Report>() as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        Self {
            memory: loader.keeper.keep([Owned::from(&reports)]),
            loader: loader.clone(),
            reports,
            works: Vec::new(),
            most,
            texture: None,
            blocks: None,
            kept: Vec::new(),
            used: 0,
            tables: [None, None],
        }
    }

    /// Whether the GPU can do this job. It has no ASTC encoder.
    pub fn can_prepare(job: &ImageJob) -> bool {
        job.compress != Some(Compression::Astc)
    }

    /// A texture with room for an image of this size, and that of the one before in it. What gets
    /// written must not be multiplied with alpha, and stay as it is in the file, without a
    /// conversion of its colors.
    pub fn texture(&mut self, width: u32, height: u32) -> Result<&wgpu::Texture, String> {
        let device = &self.loader.device;
        let most = device.limits().max_texture_dimension_2d;
        if !(1..=most).contains(&width) || !(1..=most).contains(&height) {
            return Err(format!("images of {width}x{height} pixels are not possible"));
        }
        let fits = |t: &wgpu::Texture| t.width() >= width && t.height() >= height;
        if !self.texture.as_ref().is_some_and(fits) {
            let old = self.texture.take();
            let size = old.as_ref().map_or((COMMON.min(most), COMMON.min(most)), |t| (t.width(), t.height()));
            let size = (size.0.max(width), size.1.max(height));
            if let Some(old) = old {
                old.destroy();
            }
            let usage = TextureUsages::TEXTURE_BINDING
                | TextureUsages::STORAGE_BINDING
                | TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::COPY_SRC
                | TextureUsages::COPY_DST;
            let levels = size.0.max(size.1).ilog2() + 1;
            let texture = texture(device, size, levels, TextureFormat::Rgba8Unorm, usage);
            self.memory.add([Owned::Texture(&texture)]);
            self.texture = Some(texture);
        }
        self.texture.as_ref().ok_or_else(|| "there is no texture".into())
    }

    /// Starts to prepare the image of this size in the [`texture`](Self::texture), which is then
    /// free for the next one.
    pub fn add(&mut self, job: ImageJob, width: u32, height: u32) {
        let slot = self.works.len() as u32;
        assert!(slot < self.most, "there are more images than announced");
        let fits = |t: &&wgpu::Texture| t.width() >= width && t.height() >= height;
        let source = self.texture.as_ref().filter(fits).expect("the image was written into the texture");
        let Loader { device, queue, images: pipelines, .. } = &self.loader;
        let pipelines = pipelines.get_or_init(|| ImagePipelines::new(device));
        let (skip, levels) = levels(&job, width, height);
        let size = |level: u32| ((width >> level).max(1), (height >> level).max(1));
        let view = |level| {
            source.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        // Small ones, needed only until the GPU has done this.
        let mut passing = self.loader.keeper.keep([]);
        let mut image_group = |level: u32, (start, row): (u32, u32)| {
            let (width, height) = size(level);
            let level_shown = level - level.min(skip);
            let params =
                Params { size: [width, height], start, row, slot, level: level_shown, unused: [0; 2] };
            let params =
                filled_buffer(device, queue, "oxivrm image", bytes_of(&params), BufferUsages::UNIFORM);
            passing.add([Owned::from(&params)]);
            let view = view(level);
            let resources = [
                params.as_entire_binding(),
                BindingResource::TextureView(&view),
                self.reports.as_entire_binding(),
            ];
            group(device, &pipelines.image_layout, &resources)
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        let (full_width, full_height) = size(skip);
        let fits = full_width % 4 == 0 && full_height % 4 == 0 && full_width.min(full_height) >= 16;
        let compression = job.compress.filter(|_| fits && Self::can_prepare(&job));
        // Where each compressed level starts and how long its rows are, in blocks. Copies want
        // rows of 256 bytes.
        let mut places = Vec::new();
        let mut blocks = 0;
        for level in 0..levels {
            let (width, height) = size(skip + level);
            let row = width.div_ceil(4).next_multiple_of(256 / BLOCK as u32);
            places.push((blocks, row));
            blocks += row * height.div_ceil(4);
        }
        let needed = u64::from(blocks) * BLOCK as u64;
        if compression.is_some() && self.blocks.as_ref().is_none_or(|b| b.size() < needed) {
            let larger = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("oxivrm blocks"),
                size: needed.max(LARGE),
                usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            self.memory.add([Owned::from(&larger)]);
            if let Some(old) = self.blocks.replace(larger) {
                old.destroy();
            }
        }
        let blocks = self.blocks.as_ref().filter(|_| compression.is_some());
        let tables = &*self.tables[usize::from(job.srgb)].get_or_insert_with(|| {
            let Tables { to_linear, from_linear } = Tables::new(job.srgb);
            let tables: Vec<f32> =
                to_linear.into_iter().chain(from_linear.into_iter().map(f32::from)).collect();
            let tables =
                filled_buffer(device, queue, "oxivrm brightness", cast_slice(&tables), BufferUsages::STORAGE);
            self.memory.add([Owned::from(&tables)]);
            tables
        });
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            for level in 1..skip + levels {
                let view = view(level);
                let resources = [BindingResource::TextureView(&view), tables.as_entire_binding()];
                pass.set_pipeline(&pipelines.halve);
                pass.set_bind_group(0, &image_group(level - 1, (0, 0)), &[]);
                pass.set_bind_group(1, &group(device, &pipelines.smaller_layout, &resources), &[]);
                let (width, height) = size(level);
                pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
            }
            pass.set_pipeline(&pipelines.inspect);
            pass.set_bind_group(0, &image_group(skip, (0, 0)), &[]);
            pass.dispatch_workgroups(full_width.div_ceil(8), full_height.div_ceil(8), 1);
            if let Some(blocks) = blocks {
                pass.set_pipeline(&pipelines.compress);
                pass.set_bind_group(
                    1,
                    &group(device, &pipelines.blocks_layout, &[blocks.as_entire_binding()]),
                    &[],
                );
                for (level, place) in places.iter().enumerate() {
                    let level = skip + level as u32;
                    let (width, height) = size(level);
                    pass.set_bind_group(0, &image_group(level, *place), &[]);
                    pass.dispatch_workgroups(width.div_ceil(32), height.div_ceil(32), 1);
                }
            }
        }
        let (image, compressed) = match (compression, blocks) {
            (Some(compression), Some(buffer)) => {
                let usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | READABLE;
                let format = compression.format(job.srgb);
                let texture = texture(device, (full_width, full_height), levels, format, usage);
                let mut bytes = 0;
                for (level, (start, row)) in places.iter().enumerate() {
                    let (width, height) = size(skip + level as u32);
                    let (width, height) = (width.div_ceil(4), height.div_ceil(4));
                    let layout = wgpu::TexelCopyBufferLayout {
                        offset: u64::from(*start) * BLOCK as u64,
                        bytes_per_row: Some(row * BLOCK as u32),
                        rows_per_image: None,
                    };
                    let mut target = texture.as_image_copy();
                    target.mip_level = level as u32;
                    let extent =
                        wgpu::Extent3d { width: width * 4, height: height * 4, depth_or_array_layers: 1 };
                    encoder.copy_buffer_to_texture(
                        wgpu::TexelCopyBufferInfo { buffer, layout },
                        target,
                        extent,
                    );
                    bytes += u64::from(width * height) * BLOCK as u64;
                }
                let count = full_width.div_ceil(4) * full_height.div_ceil(4);
                (UploadedImage::of(&self.loader.keeper, &texture, bytes), Some(count))
            }
            _ => {
                let texture = plain(device, (full_width, full_height), levels, job.srgb);
                let mut bytes = 0;
                for level in 0..levels {
                    let (mut from, mut to) = (source.as_image_copy(), texture.as_image_copy());
                    (from.mip_level, to.mip_level) = (skip + level, level);
                    let (width, height) = size(skip + level);
                    let extent = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
                    encoder.copy_texture_to_texture(from, to, extent);
                    bytes += u64::from(width * height) * 4;
                }
                (UploadedImage::of(&self.loader.keeper, &texture, bytes), None)
            }
        };
        let is_small = full_width * full_height <= SMALL;
        let compressed = compressed.filter(|_| is_small).map(|count| {
            let mut kept = Kept { width: full_width, height: full_height, buffer: 0, starts: Vec::new() };
            let mut length = 0;
            for level in 0..levels {
                let (width, height) = size(skip + level);
                kept.starts.push(length);
                length += u64::from(row_of(width) * height);
            }
            if self.kept.is_empty() || self.used + length > LARGE {
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("oxivrm kept images"),
                    size: LARGE,
                    usage: BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.memory.add([Owned::from(&buffer)]);
                self.kept.push(buffer);
                self.used = 0;
            }
            kept.starts.iter_mut().for_each(|start| *start += self.used);
            self.used += length;
            kept.buffer = self.kept.len() - 1;
            for level in 0..levels {
                let mut from = source.as_image_copy();
                from.mip_level = skip + level;
                let (to, extent) = kept.level(&self.kept, level);
                encoder.copy_texture_to_buffer(from, to, extent);
            }
            (count, kept)
        });
        queue.submit([encoder.finish()]);
        self.works.push(Work { job, image, compressed });
    }

    /// Waits until the GPU is done, and returns the images. On a computer it blocks meanwhile.
    pub async fn finish(self) -> Vec<(ImageJob, Result<UploadedImage, String>)> {
        let reports = self.reports().await;
        let Self { loader, works, texture, blocks, kept: buffers, .. } = self;
        let Loader { device, queue, .. } = &loader;
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut old: Vec<_> = texture.into_iter().collect();
        let mut done = Vec::new();
        for (i, Work { job, mut image, compressed }) in works.into_iter().enumerate() {
            let Some(report) = reports.as_ref().and_then(|reports| reports.get(i)) else {
                done.push((job, Err("the GPU did not answer".into())));
                continue;
            };
            let Report { first, differs, damaged } = *report;
            let is_damaged = |count: u32| damaged as f32 / count as f32 >= DAMAGED;
            if let Some((_, kept)) = compressed.filter(|(count, _)| differs != 0 && is_damaged(*count)) {
                old.push(image.texture().clone());
                image = kept.restore(&loader, &mut encoder, &buffers, job.srgb);
            }
            if differs == 0 {
                // Some files hold large images of a single color.
                old.push(image.texture().clone());
                let one =
                    ReadyImage { data: first.to_vec(), width: 1, height: 1, levels: 1, compressed: None };
                done.push((job, loader.upload(job, one)));
            } else {
                done.push((job, Ok(image)));
            }
        }
        queue.submit([encoder.finish()]);
        // Browsers would keep them until they clean up at some later time.
        old.iter().for_each(wgpu::Texture::destroy);
        blocks.iter().chain(&buffers).for_each(wgpu::Buffer::destroy);
        done
    }

    async fn reports(&self) -> Option<Vec<Report>> {
        let Loader { device, queue, .. } = &self.loader;
        let copy = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("oxivrm reports"),
            size: self.reports.size(),
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.reports, 0, &copy, 0, self.reports.size());
        queue.submit([encoder.finish()]);
        let state = Arc::new(Mutex::new((None, None::<Waker>)));
        copy.map_async(wgpu::MapMode::Read, .., {
            let state = state.clone();
            move |result| {
                let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
                state.0 = Some(result.is_ok());
                if let Some(waker) = state.1.take() {
                    waker.wake();
                }
            }
        });
        // Browsers do this on their own.
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let is_mapped = std::future::poll_fn(|context| {
            let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
            state.1 = Some(context.waker().clone());
            state.0.map_or(Poll::Pending, Poll::Ready)
        });
        if !is_mapped.await {
            return None;
        }
        let reports = bytemuck::pod_collect_to_vec(&copy.get_mapped_range(..).ok()?);
        copy.destroy();
        Some(reports)
    }
}

impl Kept {
    /// Where a level is, and its size.
    fn level<'a>(
        &self,
        buffers: &'a [wgpu::Buffer],
        level: u32,
    ) -> (wgpu::TexelCopyBufferInfo<'a>, wgpu::Extent3d) {
        let (width, height) = ((self.width >> level).max(1), (self.height >> level).max(1));
        let layout = wgpu::TexelCopyBufferLayout {
            offset: self.starts[level as usize],
            bytes_per_row: Some(row_of(width)),
            rows_per_image: None,
        };
        let extent = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        (wgpu::TexelCopyBufferInfo { buffer: &buffers[self.buffer], layout }, extent)
    }

    fn restore(
        &self,
        loader: &Loader,
        encoder: &mut wgpu::CommandEncoder,
        buffers: &[wgpu::Buffer],
        srgb: bool,
    ) -> UploadedImage {
        let texture = plain(&loader.device, (self.width, self.height), self.starts.len() as u32, srgb);
        let mut bytes = 0;
        for level in 0..self.starts.len() as u32 {
            let (from, extent) = self.level(buffers, level);
            let mut to = texture.as_image_copy();
            to.mip_level = level;
            encoder.copy_buffer_to_texture(from, to, extent);
            bytes += u64::from(extent.width * extent.height) * 4;
        }
        UploadedImage::of(&loader.keeper, &texture, bytes)
    }
}

/// How far apart the rows of an uncompressed image are in a buffer.
fn row_of(width: u32) -> u32 {
    (width * 4).next_multiple_of(256)
}

/// An uncompressed texture for drawing.
fn plain(device: &wgpu::Device, size: (u32, u32), levels: u32, srgb: bool) -> wgpu::Texture {
    let format = if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm };
    let usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | READABLE;
    texture(device, size, levels, format, usage)
}

/// How often to halve an image before it is small enough, and how many levels it has then.
fn levels(job: &ImageJob, width: u32, height: u32) -> (u32, u32) {
    let longest = width.max(height);
    let skip = (0..longest.ilog2()).find(|skip| longest >> skip <= job.max_size).unwrap_or(longest.ilog2());
    (skip, if job.mipmaps { (longest >> skip).ilog2() + 1 } else { 1 })
}

fn texture(
    device: &wgpu::Device,
    (width, height): (u32, u32),
    levels: u32,
    format: TextureFormat,
    usage: TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("oxivrm texture"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
        #[cfg(not(oxivrm_wgpu30))]
        texture_binding_view_dimension: None,
    })
}

#[cfg(test)]
#[path = "../examples/common/turns.rs"]
mod turns;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{Quality, Renderer};

    pub fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
        turns::wait();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
        let required_features = adapter.features() & wgpu::Features::TEXTURE_COMPRESSION_BC;
        let descriptor = wgpu::DeviceDescriptor { required_features, ..Default::default() };
        pollster::block_on(adapter.request_device(&descriptor)).ok()
    }

    /// All levels in a row, like `ReadyImage::data`.
    fn read((device, queue): &(wgpu::Device, wgpu::Queue), image: &UploadedImage) -> ReadyImage {
        let texture = image.texture();
        let compressed = texture.format().is_compressed();
        let mut data = Vec::new();
        for level in 0..texture.mip_level_count() {
            let size = |full: u32| (full >> level).max(1);
            let (width, height) = (size(texture.width()), size(texture.height()));
            let (row, rows) = match compressed {
                true => (width.div_ceil(4) * 16, height.div_ceil(4)),
                false => (width * 4, height),
            };
            let padded = row.next_multiple_of(256);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(padded * rows),
                usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let mut from = texture.as_image_copy();
            from.mip_level = level;
            let layout =
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: None };
            let to = wgpu::TexelCopyBufferInfo { buffer: &buffer, layout };
            let (width, height) = match compressed {
                true => (width.next_multiple_of(4), height.next_multiple_of(4)),
                false => (width, height),
            };
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(from, to, wgpu::Extent3d { width, height, ..Default::default() });
            queue.submit([encoder.finish()]);
            buffer.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let bytes = buffer.get_mapped_range(..).unwrap();
            bytes.chunks(padded as usize).for_each(|line| data.extend_from_slice(&line[..row as usize]));
        }
        let (width, height) = (texture.width(), texture.height());
        let compressed = compressed.then_some(Compression::Bc7);
        ReadyImage { data, width, height, levels: texture.mip_level_count(), compressed }
    }

    /// The squared error of the largest level.
    fn error(image: &ReadyImage, pixels: &[u8]) -> f64 {
        let width = image.width as usize;
        let mut error = 0.0;
        let blocks = &image.data.as_chunks::<16>().0[..width * image.height as usize / 16];
        for (i, block) in blocks.iter().enumerate() {
            let mut shown = [0; 64];
            bcdec_rs::bc7(block, &mut shown, 16);
            for (p, shown) in shown.into_iter().enumerate() {
                let (x, y) = (i % (width / 4) * 4 + p / 4 % 4, i / (width / 4) * 4 + p / 16);
                error += f64::from(pixels[(y * width + x) * 4 + p % 4].abs_diff(shown)).powi(2);
            }
        }
        error
    }

    #[test]
    fn the_gpu_does_the_same_as_the_processor() {
        let Some(gpu) = gpu() else {
            assert!(std::env::var_os("SKIP_MISSING").is_some(), "no GPU or software renderer found");
            return;
        };
        let (device, queue) = &gpu;
        let bc7 = Compression::of(device.features()).filter(|c| *c == Compression::Bc7);
        let renderer = Renderer::new(device, queue, TextureFormat::Rgba8Unorm, Quality::Medium);
        let loader = renderer.loader(device, queue);
        let noise = |i: usize, k: usize| ((i / 3).wrapping_mul(2_654_435_761).wrapping_mul(k) >> 13) as u8;
        let paint = |kind: u32, width: usize, i: usize| {
            let (x, y) = (i % width, i / width);
            match kind {
                0 => [(x * 2) as u8, 255 - (y / 4) as u8, 90, 255],
                1 => [(x / 2) as u8, 40, y as u8, if (x / 7 + y / 5) % 3 == 0 { (x * 9) as u8 } else { 255 }],
                2 => [noise(i, 1), noise(i, 3) / 2, noise(i, 7) / 4, 255],
                3 => [[255, 0, 200, 255], [0, 200, 80, 255], [20, 20, 90, 255]][(i / 2 + y / 2) % 3],
                4 => [x as u8 / 8 * 8, 3, 100, (y / 8) as u8],
                _ => [9, 130, 77, 3],
            }
        };
        let sizes = [(1024, 1024), (128, 128), (64, 32), (37, 21), (1, 3), (8, 8), (4096, 64)];
        let mut jobs = Vec::new();
        for (width, height) in sizes {
            for kind in 0..6 {
                for (srgb, mipmaps, compress) in [(true, true, bc7), (false, false, bc7), (false, true, None)]
                {
                    let job = ImageJob { image: jobs.len(), srgb, mipmaps, max_size: 512, compress };
                    let pixels: Vec<_> =
                        (0..width * height).flat_map(|i| paint(kind, width as usize, i as usize)).collect();
                    jobs.push((job, width, height, pixels));
                }
            }
        }
        let mut images = GpuImages::new(&loader, jobs.len());
        for (job, width, height, pixels) in &jobs {
            let texture = images.texture(*width, *height).unwrap();
            let layout = wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: None,
            };
            let size = wgpu::Extent3d { width: *width, height: *height, depth_or_array_layers: 1 };
            queue.write_texture(texture.as_image_copy(), pixels, layout, size);
            images.add(*job, *width, *height);
        }
        let done = pollster::block_on(images.finish());
        assert_eq!(done.len(), jobs.len());
        let (mut same, mut blocks) = (0, 0);
        for ((job, width, height, pixels), (done_job, image)) in jobs.into_iter().zip(done) {
            assert_eq!(job, done_job);
            let image = image.unwrap();
            let shown = read(&gpu, &image);
            let expected = job.prepare_pixels(width, height, pixels.clone()).unwrap();
            assert_eq!(image.bytes(), expected.data.len() as u64, "{job:?} {width}x{height}");
            let about = |r: &ReadyImage| (r.width, r.height, r.levels, r.compressed);
            assert_eq!(about(&shown), about(&expected), "{job:?} {width}x{height}");
            if expected.compressed.is_none() {
                assert!(shown == expected, "{job:?} {width}x{height}");
                continue;
            }
            let pairs = shown.data.as_chunks::<16>().0.iter().zip(expected.data.as_chunks::<16>().0);
            blocks += pairs.len();
            same += pairs.filter(|(a, b)| a == b).count();
            // Where no level was left out, the original is known.
            if (shown.width, shown.height) == (width, height) {
                let (ours, theirs) = (error(&shown, &pixels), error(&expected, &pixels));
                // Cards round differently, which makes some pixels of a smooth gradient miss by one more step
                // out of 255. One in 50 numbers may, which nobody can see.
                let limit = theirs * 1.001 + pixels.len() as f64 / 50.0;
                assert!(ours <= limit, "{job:?} {width}x{height}: {ours} instead of {theirs}");
            }
        }
        // Rounding differs a little between processors and GPUs: 1 to 2 in 100 blocks on the cards tried so far.
        // What other blocks look like is checked above, so this only finds a shader that does something else.
        eprintln!("{same} of {blocks} blocks are the same");
        assert!(same as f32 >= blocks as f32 * 0.9, "only {same} of {blocks} blocks are the same");
    }
}
