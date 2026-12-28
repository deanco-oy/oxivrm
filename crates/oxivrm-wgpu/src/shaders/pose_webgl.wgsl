// For WebGL 2: how far morphs move each vertex that has any, one per pixel. It runs only after a morph
// weight changed. avatar_webgl.wgsl adds the result, and moves the vertices with their bones.
@group(0) @binding(0) var first_delta: texture_2d<u32>;
@group(0) @binding(1) var deltas: texture_2d<u32>; // one number per pixel
@group(0) @binding(2) var weights: texture_2d<f32>;
@group(0) @binding(3) var<uniform> params: Params;

struct Params { count: u32, soften: f32, first_row: u32, first: u32, @size(16) joint_mask: u32 };

fn spot(i: u32, width: u32) -> vec2u { return vec2u(i % width, i / width); }

fn first_delta_at(i: u32) -> u32 { return textureLoad(first_delta, spot(i, textureDimensions(first_delta).x), 0).x; }

fn delta_at(i: u32) -> Delta {
  let width = textureDimensions(deltas).x;
  return Delta(
    textureLoad(deltas, spot(i * 3u, width), 0).x, textureLoad(deltas, spot(i * 3u + 1u, width), 0).x,
    textureLoad(deltas, spot(i * 3u + 2u, width), 0).x);
}

// The weight, and the weight times the largest movement of the target.
fn weight_at(i: u32) -> vec2f { return textureLoad(weights, spot(i, textureDimensions(weights).x), 0).xy; }

@vertex fn screen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
  return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

struct Pixel { @location(0) position: vec4u, @location(1) normal: vec4u };

@fragment fn morph_pixel(@builtin(position) at: vec4f) -> Pixel {
  let i = u32(at.x) + (u32(at.y) - params.first_row) * 2048u; // as in textures.rs
  if (i - params.first >= params.count) { discard; }
  let still = Morphed(vec3f(0.0), vec3f(0.0), vec3f(0.0));
  let morphed = morph(first_delta_at(i), first_delta_at(i + 1u), still);
  return Pixel(vec4u(bitcast<vec3u>(morphed.position), 0u), vec4u(bitcast<vec3u>(morphed.normal), 0u));
}
