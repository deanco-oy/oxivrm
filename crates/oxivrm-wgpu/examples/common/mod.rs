//! A GPU without a window, and reading pictures back from it.
#![allow(dead_code)]

#[cfg(test)]
mod turns;

use std::time::Instant;

use oxivrm_wgpu::{Avatar, Background, Lighting, Model, Renderer, Scene, wgpu};

pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// `None` if this computer has no usable GPU or software renderer.
pub fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    gpu_with(wgpu::Features::TEXTURE_COMPRESSION_BC | wgpu::Features::TEXTURE_COMPRESSION_ASTC)
}

/// Turns on those of the features that the GPU has. With the feature `webgl`, the environment
/// variable `LIKE_WEBGL` leaves out all that WebGL 2 lacks. Its value `gl` also draws with OpenGL.
pub fn gpu_with(features: wgpu::Features) -> Option<(wgpu::Device, wgpu::Queue)> {
    #[cfg(test)]
    turns::wait();
    let like_webgl = std::env::var("LIKE_WEBGL").ok().filter(|_| cfg!(feature = "webgl"));
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: match like_webgl.as_deref() {
            Some("gl") => wgpu::Backends::GL,
            _ => wgpu::Backends::PRIMARY,
        },
        flags: wgpu::InstanceFlags::default(),
        memory_budget_thresholds: Default::default(),
        backend_options: Default::default(),
        display: None,
    });
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
    let required_features = adapter.features() & features;
    let mut device = wgpu::DeviceDescriptor { required_features, ..oxivrm_wgpu::device_descriptor(&adapter) };
    if like_webgl.is_some() {
        device.required_limits = wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
    }
    pollster::block_on(adapter.request_device(&device)).ok()
}

const WARM_UP: usize = 30;
const FILLER: u64 = 1 << 28;

/// The features that [`time`] needs.
pub const TIMING: wgpu::Features =
    wgpu::Features::TIMESTAMP_QUERY.union(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);

/// The median times of a frame on the graphics card and on the processor, in milliseconds.
pub fn time(
    (device, queue): &(wgpu::Device, wgpu::Queue),
    size: (u32, u32),
    frames: usize,
    mut draw: impl FnMut(&wgpu::TextureView),
) -> [f64; 2] {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("picture"),
        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&Default::default());
    let queries = device.create_query_set(&wgpu::QuerySetDescriptor {
        label: None,
        ty: wgpu::QueryType::Timestamp,
        count: 2,
    });
    let buffer = |usage| {
        let descriptor = wgpu::BufferDescriptor { label: None, size: 16, usage, mapped_at_creation: false };
        device.create_buffer(&descriptor)
    };
    let resolved = buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC);
    let readable = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    // The first time stamp comes after some filler work. Otherwise it would be taken early,
    // and the wait for the processor to finish its commands would count too.
    let filler = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: FILLER,
        usage: wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let software = device.adapter_info().device_type == wgpu::DeviceType::Cpu;
    let mut times = [Vec::new(), Vec::new()];
    for _ in 0..WARM_UP.min(frames) + frames {
        let mut before = device.create_command_encoder(&Default::default());
        for _ in 0..if software { 0 } else { 6 } {
            before.clear_buffer(&filler, 0, None);
        }
        before.write_timestamp(&queries, 0);
        queue.submit([before.finish()]);
        let start = Instant::now();
        draw(&view);
        times[1].push(start.elapsed().as_secs_f64() * 1e3);
        let mut after = device.create_command_encoder(&Default::default());
        after.write_timestamp(&queries, 1);
        after.resolve_query_set(&queries, 0..2, &resolved, 0);
        after.copy_buffer_to_buffer(&resolved, 0, &readable, 0, 16);
        queue.submit([after.finish()]);
        readable.map_async(wgpu::MapMode::Read, .., |result| result.expect("the times can be read"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("the GPU finishes");
        let bytes = readable.get_mapped_range(..).expect("the times are mapped").to_vec();
        readable.unmap();
        let [start, end] = [0, 8].map(|i| u64::from_le_bytes(bytes[i..i + 8].try_into().expect("8 bytes")));
        times[0].push(end.saturating_sub(start) as f64 * queue.get_timestamp_period() as f64 / 1e6);
    }
    times.map(|mut times| {
        times.drain(..WARM_UP.min(frames));
        times.sort_by(f64::total_cmp);
        times[times.len() / 2]
    })
}

/// Draws one picture and returns its RGBA pixels.
pub fn picture(
    gpu: &(wgpu::Device, wgpu::Queue),
    renderer: &mut Renderer,
    size: (u32, u32),
    scene: &Scene,
    avatars: &[&Avatar],
) -> Vec<u8> {
    picture_with_props(gpu, renderer, size, scene, avatars, &[])
}

pub fn picture_with_props(
    gpu: &(wgpu::Device, wgpu::Queue),
    renderer: &mut Renderer,
    size: (u32, u32),
    scene: &Scene,
    avatars: &[&Avatar],
    props: &[&Model],
) -> Vec<u8> {
    picture_of(gpu, size, |view| {
        renderer.render_with_props(&gpu.0, &gpu.1, view, size, scene, avatars, props);
    })
}

/// The pixels of what `draw` puts into a texture.
pub fn picture_of(
    (device, queue): &(wgpu::Device, wgpu::Queue),
    size: (u32, u32),
    draw: impl FnOnce(&wgpu::TextureView),
) -> Vec<u8> {
    let extent = wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("picture"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&Default::default());
    draw(&view);
    let row = (size.0 * 4).next_multiple_of(256);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("picture"),
        size: (row * size.1) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None };
    let target = wgpu::TexelCopyBufferInfo { buffer: &buffer, layout };
    encoder.copy_texture_to_buffer(texture.as_image_copy(), target, extent);
    queue.submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("the picture can be read"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("the GPU finishes");
    let mapped = buffer.get_mapped_range(..).expect("the picture is mapped");
    mapped.chunks(row as usize).flat_map(|line| &line[..size.0 as usize * 4]).copied().collect()
}

/// A lighting mood and a background that suits it.
pub fn mood(name: &str) -> (Lighting, Background) {
    match name {
        "day" => (Lighting::DAY, Background::Gradient([0.25, 0.45, 0.75], [0.75, 0.85, 0.92])),
        "sunset" => (Lighting::SUNSET, Background::Gradient([0.1, 0.07, 0.25], [0.95, 0.33, 0.12])),
        "night" => (Lighting::NIGHT, Background::Gradient([0.004, 0.006, 0.02], [0.02, 0.03, 0.08])),
        "candle" => (Lighting::CANDLE, Background::Gradient([0.012, 0.01, 0.018], [0.06, 0.024, 0.01])),
        "neon" => (Lighting::neon(), Background::Gradient([0.008, 0.006, 0.03], [0.09, 0.012, 0.11])),
        _ => (Lighting::STUDIO, Background::Color([0.216; 3])),
    }
}
