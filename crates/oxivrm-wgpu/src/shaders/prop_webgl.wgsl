// The other half of prop.wgsl for WebGL 2, where a shader can't choose the samples it covers.
@fragment fn prop_cut(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4f {
  let c = shade(in, front);
  if (c.a < 0.5) { discard; }
  return layer(c.rgb, 1.0);
}
