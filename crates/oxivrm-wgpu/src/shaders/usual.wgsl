// The last part of avatar.wgsl. Shaders of an app have own.wgsl in its place.
fn bent(v: Vertex) -> Vertex { return v; }

// Only cut-out parts need a fragment shader for depth.
@fragment fn cutout(in: VertexOut) {
  let alpha = textureSample(color_t, color_s, at(animate(in.uv), T_COLOR)).a * material.color.a;
  if (alpha < material.surface.z) { discard; }
}

// Leaves only what hides everything behind it, without the soft edge.
@fragment fn cutout_core(in: VertexOut) {
  var alpha = material.color.a;
  if (textured(T_COLOR)) { alpha *= textureSample(color_t, color_s, at(animate(in.uv), T_COLOR)).a; }
  if (coverage(alpha, fwidth(alpha)) < 1.0) { discard; }
}

@fragment fn surface_fragment(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4f {
  let c = shade(in, front, false);
  return layer(c.rgb, c.a);
}

@fragment fn outline_fragment(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4f {
  let c = shade(in, front, true);
  return layer(c.rgb, c.a);
}
