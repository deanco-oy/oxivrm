// Poses every vertex once per frame. The shadow, depth, surface and outline
// passes all read the result, so no pass has to skin again. WebGL 2 does it in another way, see
// avatar_webgl.wgsl. normals.wgsl and morphs.wgsl have what both need.

struct Vertex {
  position: array<f32, 3>,
  normal: u32,
  // Normal averaged over all vertices at this position, for gap-free outlines (12 + 12 bits),
  // and how much this belongs to the body instead of the head (8 bits).
  smooth_normal: u32,
  // Normal of an egg shape around the head (12 + 12 bits) and how much of a face this is (8 bits).
  egg: u32,
  joints: array<u32, 2>,
  weights: array<u32, 2>,
};
struct Posed { position: array<f32, 3>, normal: u32, smooth_normal: u32 };
struct Params { count: u32, soften: f32, unused: vec2u };

@group(0) @binding(5) var<uniform> params: Params;

@group(0) @binding(0) var<storage, read> vertices: array<Vertex>;
@group(0) @binding(1) var<storage, read> joints: array<mat4x4f>;
@group(0) @binding(2) var<storage, read> first_delta: array<u32>;
@group(0) @binding(3) var<storage, read> deltas: array<Delta>;
@group(0) @binding(4) var<storage, read> weights: array<vec2f>;
@group(0) @binding(6) var<storage, read_write> posed: array<Posed>;

fn vertex_at(i: u32) -> Vertex { return vertices[i]; }
fn joint_at(i: u32) -> mat4x4f { return joints[i]; }
fn first_delta_at(i: u32) -> u32 { return first_delta[i]; }
fn delta_at(i: u32) -> Delta { return deltas[i]; }
// The weight, and the weight times the largest movement of the target.
fn weight_at(i: u32) -> vec2f { return weights[i]; }

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let i = id.x + id.y * 65535u * 64u;
  if (i < params.count) { posed[i] = pose(i); }
}

fn decode(e: vec2f) -> vec3f {
  var n = vec3f(e, 1.0 - abs(e.x) - abs(e.y));
  let t = max(-n.z, 0.0);
  n.x += select(t, -t, n.x >= 0.0);
  n.y += select(t, -t, n.y >= 0.0);
  return normalize(n);
}

fn decode_12(x: u32) -> vec3f { return decode(vec2f(signed_bits(x, 0u, 12u), signed_bits(x, 12u, 12u))); }

fn pose(i: u32) -> Posed {
  let v = vertex_at(i);
  let start = Morphed(
    vec3f(v.position[0], v.position[1], v.position[2]), decode(unpack2x16snorm(v.normal)), decode_12(v.smooth_normal));
  let morphed = morph(first_delta_at(i), first_delta_at(i + 1u), start);
  let j = vec4u(v.joints[0] & 0xffffu, v.joints[0] >> 16u, v.joints[1] & 0xffffu, v.joints[1] >> 16u);
  let w = vec4f(unpack2x16unorm(v.weights[0]), unpack2x16unorm(v.weights[1]));
  let m = joint_at(j.x) * w.x + joint_at(j.y) * w.y + joint_at(j.z) * w.z + joint_at(j.w) * w.w;
  let world = (m * vec4f(morphed.position, 1.0)).xyz;
  let face = f32(v.egg >> 24u) / 255.0 * params.soften;
  let normals = turned(mat3x3f(m[0].xyz, m[1].xyz, m[2].xyz), morphed.normal, morphed.smooth_normal, decode_12(v.egg), face);
  return Posed(array<f32, 3>(world.x, world.y, world.z), normals.x, normals.y | (v.smooth_normal & 0xff000000u));
}
