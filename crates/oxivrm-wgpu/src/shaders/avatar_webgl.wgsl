// The other half of avatar.wgsl for WebGL 2: vertices that pose_webgl.wgsl has moved.
@group(2) @binding(0) var posed: texture_2d_array<u32>;
@group(2) @binding(1) var nearest_s: sampler;

struct VertexIn {
  @builtin(vertex_index) index: u32,
  @location(3) uv: vec2f,
  @location(4) second_uv: vec2f,
};

fn read(index: u32, layer: u32) -> vec4u {
  return textureLoad(posed, vec2u(index & 2047u, index >> 11u), layer, 0); // as in textures.rs
}

fn vertex(in: VertexIn) -> Vertex {
  let place = read(in.index, 0u);
  return Vertex(bitcast<vec3f>(place.xyz), place.w, read(in.index, 1u).x, vec4f(in.uv, in.second_uv));
}

@vertex fn surface_vertex(in: VertexIn) -> VertexOut { return surface_of(vertex(in)); }
@vertex fn shadow_vertex(in: VertexIn) -> VertexOut { return shadow_of(vertex(in)); }
@vertex fn outline_vertex(in: VertexIn) -> VertexOut { return outline_of(vertex(in)); }
@vertex fn surface_depth(@builtin(vertex_index) index: u32) -> @builtin(position) @invariant vec4f {
  return on_screen(bitcast<vec3f>(read(index, 0u).xyz));
}
@vertex fn shadow_depth(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
  return on_map(bitcast<vec3f>(read(index, 0u).xyz));
}

// There is no texture left for the shadows of the room.
fn room_shadow_at(world: vec3f, normal: vec3f) -> f32 { return 1.0; }

// Browsers read nothing from a depth texture that has no sampler.
fn depth_at(pixel: vec2f, last: vec2i) -> f32 {
  let spot = vec2f(clamp(vec2i(pixel), vec2i(0), last)) + 0.5;
  return textureSampleLevel(scene_depth, nearest_s, spot / vec2f(textureDimensions(scene_depth)), 0.0).x;
}
