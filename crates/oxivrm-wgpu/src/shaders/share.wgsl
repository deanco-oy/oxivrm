// The opposite of import.wgsl: copies what our shadow map shows into one of another engine, so
// that avatars need not be drawn again. Both look along the same direction.

struct Share {
  to_theirs: mat4x4f,
};

@group(0) @binding(0) var<uniform> share: Share;
@group(0) @binding(1) var map: texture_depth_2d;

struct Part { @builtin(position) clip: vec4f, @location(0) uv: vec2f, @location(1) depths: vec2f };

// The part of their map that ours covers.
@vertex fn part(@builtin(vertex_index) i: u32) -> Part {
  let place = vec2f(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
  let near = share.to_theirs * vec4f(place, 0.0, 1.0);
  let far = share.to_theirs * vec4f(place, 1.0, 1.0);
  let uv = vec2f(0.5 + 0.5 * place.x, 0.5 - 0.5 * place.y);
  return Part(vec4f(near.xy, 0.5, 1.0), uv, vec2f(near.z, far.z));
}

@fragment fn share_depth(in: Part) -> @builtin(frag_depth) f32 {
  let size = vec2f(textureDimensions(map));
  let depth = textureLoad(map, clamp(vec2i(in.uv * size), vec2i(0), vec2i(size) - 1), 0);
  if (depth >= 1.0) { discard; }
  // Whatever is closer to the light than their map still casts a shadow.
  return saturate(mix(in.depths.x, in.depths.y, depth));
}
