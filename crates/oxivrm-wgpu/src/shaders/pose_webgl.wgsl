// The other half of pose.wgsl for WebGL 2: reads all numbers from textures, row by row, and writes
// each vertex into a pixel.
@group(0) @binding(0) var vertices: texture_2d<u32>; // two numbers per pixel
@group(0) @binding(1) var joints: texture_2d<f32>; // a column per pixel
@group(0) @binding(2) var first_delta: texture_2d<u32>;
@group(0) @binding(3) var deltas: texture_2d<u32>; // one number per pixel
@group(0) @binding(4) var weights: texture_2d<f32>;

fn spot(i: u32, width: u32) -> vec2u { return vec2u(i % width, i / width); }

fn vertex_at(i: u32) -> Vertex {
  let width = textureDimensions(vertices).x;
  let a = textureLoad(vertices, spot(i * 5u, width), 0).xy;
  let b = textureLoad(vertices, spot(i * 5u + 1u, width), 0).xy;
  let c = textureLoad(vertices, spot(i * 5u + 2u, width), 0).xy;
  let d = textureLoad(vertices, spot(i * 5u + 3u, width), 0).xy;
  let e = textureLoad(vertices, spot(i * 5u + 4u, width), 0).xy;
  let position = array<f32, 3>(bitcast<f32>(a.x), bitcast<f32>(a.y), bitcast<f32>(b.x));
  return Vertex(position, b.y, c.x, c.y, array<u32, 2>(d.x, d.y), array<u32, 2>(e.x, e.y));
}

fn joint_at(i: u32) -> mat4x4f {
  let width = textureDimensions(joints).x;
  return mat4x4f(
    textureLoad(joints, spot(i * 4u, width), 0), textureLoad(joints, spot(i * 4u + 1u, width), 0),
    textureLoad(joints, spot(i * 4u + 2u, width), 0), textureLoad(joints, spot(i * 4u + 3u, width), 0));
}

fn first_delta_at(i: u32) -> u32 { return textureLoad(first_delta, spot(i, textureDimensions(first_delta).x), 0).x; }

fn delta_at(i: u32) -> Delta {
  let width = textureDimensions(deltas).x;
  return Delta(
    textureLoad(deltas, spot(i * 3u, width), 0).x, textureLoad(deltas, spot(i * 3u + 1u, width), 0).x,
    textureLoad(deltas, spot(i * 3u + 2u, width), 0).x);
}

fn weight_at(i: u32) -> vec2f { return textureLoad(weights, spot(i, textureDimensions(weights).x), 0).xy; }

@vertex fn screen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
  return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

struct Pixel { @location(0) place: vec4u, @location(1) more: vec4u };

@fragment fn pose_pixel(@builtin(position) at: vec4f) -> Pixel {
  let i = u32(at.x) + u32(at.y) * 2048u; // as in textures.rs
  if (i >= params.count) { discard; }
  let p = pose(i);
  let place = vec4u(bitcast<u32>(p.position[0]), bitcast<u32>(p.position[1]), bitcast<u32>(p.position[2]), p.normal);
  return Pixel(place, vec4u(p.smooth_normal, 0u, 0u, 0u));
}
