// How normals turn with a vertex, and how they are packed. For pose.wgsl and avatar_webgl.wgsl.

fn octahedral(n: vec3f) -> vec2f {
  let a = n / (abs(n.x) + abs(n.y) + abs(n.z));
  var e = a.xy;
  if (a.z < 0.0) { e = (1.0 - abs(a.yx)) * select(vec2f(-1.0), vec2f(1.0), a.xy >= vec2f(0.0)); }
  return e;
}

fn encode(n: vec3f) -> u32 { return pack2x16snorm(octahedral(n)); }

fn encode_12(n: vec3f) -> u32 {
  let e = vec2i(round(octahedral(n) * 2047.0));
  return (u32(e.x) & 0xfffu) | ((u32(e.y) & 0xfffu) << 12u);
}

fn normalize_or(v: vec3f, fallback: vec3f) -> vec3f {
  let l = length(v);
  return select(fallback, v / l, l > 1e-12);
}

// The normal in 16 + 16 bits and the smooth one in 12 + 12. `egg` is the normal of an egg shape around
// the head, and `face` how much of it to use.
fn turned(m: mat3x3f, normal: vec3f, smooth_normal: vec3f, egg: vec3f, face: f32) -> vec2u {
  let n = mix(normalize_or(normal, egg), egg, face);
  let world = normalize_or(m * n, vec3f(0.0, 1.0, 0.0));
  return vec2u(encode(world), encode_12(normalize_or(m * smooth_normal, world)));
}
