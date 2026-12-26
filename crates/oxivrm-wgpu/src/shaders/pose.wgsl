// Poses every vertex once per frame. The shadow, depth, surface and outline
// passes all read the result, so no pass has to skin again.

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
// target (16 bits), position xyz (3 x snorm16), normal xyz (3 x snorm10)
struct Delta { a: u32, b: u32, normal: u32 };
struct Params { count: u32, soften: f32 };

@group(0) @binding(0) var<storage, read> vertices: array<Vertex>;
@group(0) @binding(1) var<storage, read> joints: array<mat4x4f>;
@group(0) @binding(2) var<storage, read> first_delta: array<u32>;
@group(0) @binding(3) var<storage, read> deltas: array<Delta>;
// x: weight, y: weight times the largest movement of the target
@group(0) @binding(4) var<storage, read> weights: array<vec2f>;
@group(0) @binding(5) var<storage, read_write> posed: array<Posed>;
@group(0) @binding(6) var<uniform> params: Params;

fn decode(e: vec2f) -> vec3f {
  var n = vec3f(e, 1.0 - abs(e.x) - abs(e.y));
  let t = max(-n.z, 0.0);
  n.x += select(t, -t, n.x >= 0.0);
  n.y += select(t, -t, n.y >= 0.0);
  return normalize(n);
}

fn octahedral(n: vec3f) -> vec2f {
  let a = n / (abs(n.x) + abs(n.y) + abs(n.z));
  var e = a.xy;
  if (a.z < 0.0) { e = (1.0 - abs(a.yx)) * select(vec2f(-1.0), vec2f(1.0), a.xy >= vec2f(0.0)); }
  return e;
}

fn encode(n: vec3f) -> u32 { return pack2x16snorm(octahedral(n)); }

fn normalize_or(v: vec3f, fallback: vec3f) -> vec3f {
  let l = length(v);
  return select(fallback, v / l, l > 1e-12);
}

// The top bits of `x` starting at `shift`, sign-extended.
fn signed_bits(x: u32, shift: u32, bits: u32) -> f32 {
  return f32(extractBits(bitcast<i32>(x), shift, bits)) / f32((1u << (bits - 1u)) - 1u);
}

fn decode_12(x: u32) -> vec3f { return decode(vec2f(signed_bits(x, 0u, 12u), signed_bits(x, 12u, 12u))); }

fn encode_12(n: vec3f) -> u32 {
  let e = vec2i(round(octahedral(n) * 2047.0));
  return (u32(e.x) & 0xfffu) | ((u32(e.y) & 0xfffu) << 12u);
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let i = id.x + id.y * 65535u * 64u;
  if (i >= params.count) { return; }
  let v = vertices[i];
  var p = vec3f(v.position[0], v.position[1], v.position[2]);
  var n = decode(unpack2x16snorm(v.normal));
  var s = decode_12(v.smooth_normal);
  for (var k = first_delta[i]; k < first_delta[i + 1u]; k++) {
    let d = deltas[k];
    let w = weights[d.a & 0xffffu];
    if (w.x == 0.0) { continue; }
    p += w.y * vec3f(signed_bits(d.a, 16u, 16u), signed_bits(d.b, 0u, 16u), signed_bits(d.b, 16u, 16u));
    let dn = 2.0 * w.x * vec3f(signed_bits(d.normal, 0u, 10u), signed_bits(d.normal, 10u, 10u), signed_bits(d.normal, 20u, 10u));
    n += dn;
    s += dn;
  }
  let j = vec4u(v.joints[0] & 0xffffu, v.joints[0] >> 16u, v.joints[1] & 0xffffu, v.joints[1] >> 16u);
  let w = vec4f(unpack2x16unorm(v.weights[0]), unpack2x16unorm(v.weights[1]));
  let m = joints[j.x] * w.x + joints[j.y] * w.y + joints[j.z] * w.z + joints[j.w] * w.w;
  let world = (m * vec4f(p, 1.0)).xyz;
  let egg = decode_12(v.egg);
  let face = f32(v.egg >> 24u) / 255.0;
  n = mix(normalize_or(n, egg), egg, face * params.soften);
  let m3 = mat3x3f(m[0].xyz, m[1].xyz, m[2].xyz);
  let world_n = normalize_or(m3 * n, vec3f(0.0, 1.0, 0.0));
  let world_s = normalize_or(m3 * s, world_n);
  posed[i] = Posed(array<f32, 3>(world.x, world.y, world.z), encode(world_n), encode_12(world_s) | (v.smooth_normal & 0xff000000u));
}
