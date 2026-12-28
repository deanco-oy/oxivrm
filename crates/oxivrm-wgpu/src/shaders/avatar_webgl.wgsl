// The other half of avatar.wgsl for WebGL 2. Shaders can't write into buffers there, so every pass moves
// the vertices that it draws, instead of a step before them. That also needs less of the graphics card's
// memory and power than moved vertices in a texture, although each vertex is moved several times.
@group(2) @binding(0) var moves: texture_2d_array<u32>; // see textures.rs
@group(2) @binding(1) var nearest_s: sampler;
@group(2) @binding(2) var<uniform> params: Params;

struct Params { count: u32, soften: f32, first_row: u32, first: u32, @size(16) joint_mask: u32 };

struct VertexIn {
  @builtin(vertex_index) index: u32,
  @builtin(instance_index) base: u32,
  @location(0) position: vec3f,
  @location(1) normal: u32,
  @location(2) smooth_normal: u32,
  @location(3) uv: vec2f,
  @location(4) second_uv: vec2f,
  @location(5) joints: vec4u,
  // The first three. The last is the lower half of the number that says which morphs it has.
  @location(6) weights: vec4u,
  @location(7) egg: u32,
};

// The upper three rows, because the last is always the same.
fn joint_at(i: u32) -> mat3x4f {
  let at = vec2u((i * 4u) & 2047u, i >> 9u); // as in textures.rs
  return mat3x4f(
    bitcast<vec4f>(textureLoad(moves, at, 0, 0)), bitcast<vec4f>(textureLoad(moves, at + vec2u(1u, 0u), 0, 0)),
    bitcast<vec4f>(textureLoad(moves, at + vec2u(2u, 0u), 0, 0)));
}

fn rows_of(all_joints: vec4u, weights: vec4u) -> mat3x4f {
  let joints = all_joints & vec4u(params.joint_mask);
  // Together they are always 65535.
  let w = vec4f(vec4u(weights.xyz, 65535u - weights.x - weights.y - weights.z)) / 65535.0;
  return joint_at(joints.x) * w.x + joint_at(joints.y) * w.y + joint_at(joints.z) * w.z + joint_at(joints.w) * w.w;
}

// Where to read what morphs do to a vertex.
fn morph_place(joints: vec4u, weights: vec4u, index: u32) -> u32 {
  // Many joints leave no room for larger numbers, so there each vertex has a place.
  if (params.joint_mask == 0xffffu) { return select(weights.w - 1u, index, weights.w == 65535u); }
  let upper = joints >> vec4u(12u);
  return (weights.w | (upper.x << 16u) | (upper.y << 20u) | (upper.z << 24u) | (upper.w << 28u)) - 1u;
}

// How far morphs move the position (0) or the normal (1).
fn morphed(i: u32, layer: u32) -> vec3f {
  // Also true without any morphs, which is -1.
  if (i - params.first >= params.count) { return vec3f(0.0); }
  return bitcast<vec3f>(textureLoad(moves, vec2u(i & 2047u, params.first_row + (i >> 11u)), layer, 0).xyz);
}

fn vertex(in: VertexIn) -> Vertex {
  let m = rows_of(in.joints, in.weights);
  let place = morph_place(in.joints, in.weights, in.index + in.base);
  let position = vec4f(in.position + morphed(place, 0u), 1.0) * m;
  let change = morphed(place, 1u);
  let normals = turned(
    transpose(mat3x3f(m[0].xyz, m[1].xyz, m[2].xyz)), unpack_normal(in.normal) + change,
    unpack_smooth_normal(in.smooth_normal) + change, unpack_smooth_normal(in.egg), f32(in.egg >> 24u) / 255.0 * params.soften);
  return Vertex(position, normals.x, normals.y | (in.smooth_normal & 0xff000000u), vec4f(in.uv, in.second_uv));
}

@vertex fn surface_vertex(in: VertexIn) -> VertexOut { return surface_of(vertex(in)); }
@vertex fn shadow_vertex(in: VertexIn) -> VertexOut { return shadow_of(vertex(in)); }
@vertex fn outline_vertex(in: VertexIn) -> VertexOut { return outline_of(vertex(in)); }

// All that says where a vertex is.
struct PlaceIn {
  @builtin(vertex_index) index: u32,
  @builtin(instance_index) base: u32,
  @location(0) position: vec3f,
  @location(5) joints: vec4u,
  @location(6) weights: vec4u,
};

fn position_of(in: PlaceIn) -> vec3f {
  let place = morph_place(in.joints, in.weights, in.index + in.base);
  return vec4f(in.position + morphed(place, 0u), 1.0) * rows_of(in.joints, in.weights);
}

@vertex fn surface_depth(in: PlaceIn) -> @builtin(position) @invariant vec4f { return on_screen(position_of(in)); }
@vertex fn shadow_depth(in: PlaceIn) -> @builtin(position) vec4f { return on_map(position_of(in)); }

// There is no texture left for the shadows of the room.
fn room_shadow_at(world: vec3f, normal: vec3f) -> f32 { return 1.0; }

// Browsers read nothing from a depth texture that has no sampler.
fn depth_at(pixel: vec2f, last: vec2i) -> f32 {
  let spot = vec2f(clamp(vec2i(pixel), vec2i(0), last)) + 0.5;
  return textureSampleLevel(scene_depth, nearest_s, spot / vec2f(textureDimensions(scene_depth)), 0.0).x;
}
