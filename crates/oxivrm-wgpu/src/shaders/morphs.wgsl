// How morphs move a vertex. For pose.wgsl and pose_webgl.wgsl.

// target (16 bits), position xyz (3 x snorm16), normal xyz (3 x snorm10)
struct Delta { a: u32, b: u32, normal: u32 };
struct Morphed { position: vec3f, normal: vec3f, smooth_normal: vec3f };

// The top bits of `x` starting at `shift`, sign-extended.
fn signed_bits(x: u32, shift: u32, bits: u32) -> f32 {
  return f32(bitcast<i32>(x << (32u - shift - bits)) >> (32u - bits)) / f32((1u << (bits - 1u)) - 1u);
}

fn morph(first: u32, last: u32, start: Morphed) -> Morphed {
  var p = start.position;
  var n = start.normal;
  var s = start.smooth_normal;
  for (var k = first; k < last; k++) {
    let d = delta_at(k);
    let w = weight_at(d.a & 0xffffu);
    if (w.x == 0.0) { continue; }
    p += w.y * vec3f(signed_bits(d.a, 16u, 16u), signed_bits(d.b, 0u, 16u), signed_bits(d.b, 16u, 16u));
    let dn = 2.0 * w.x * vec3f(signed_bits(d.normal, 0u, 10u), signed_bits(d.normal, 10u, 10u), signed_bits(d.normal, 20u, 10u));
    n += dn;
    s += dn;
  }
  return Morphed(p, n, s);
}
