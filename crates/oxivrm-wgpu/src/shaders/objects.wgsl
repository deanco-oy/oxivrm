// Copies what the main light sees of an engine's objects into a shadow map for avatars. Both look
// along the same direction, so every pixel of ours is one place in theirs, whatever its depth.

struct Settings {
  to_theirs: mat4x4f, // from the clip space of our map to places in theirs, from 0 to 1, and its depth
};

@group(0) @binding(0) var<uniform> settings: Settings;
// OpenGL can't read single pixels of what is declared as depth.
@group(0) @binding(1) var theirs: texture_2d<f32>;

struct Screen { @builtin(position) clip: vec4f, @location(0) place: vec2f };

@vertex fn screen(@builtin(vertex_index) i: u32) -> Screen {
  let place = vec2f(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
  return Screen(vec4f(place, 0.0, 1.0), place);
}

@fragment fn objects_depth(in: Screen) -> @builtin(frag_depth) f32 {
  let near = settings.to_theirs * vec4f(in.place, 0.0, 1.0);
  let far = settings.to_theirs * vec4f(in.place, 1.0, 1.0);
  if (any(near.xy < vec2f(0.0)) || any(near.xy >= vec2f(1.0))) { discard; }
  let depth = textureLoad(theirs, vec2i(near.xy * vec2f(textureDimensions(theirs))), 0).x;
  // Their depth may grow or shrink on the way from the light. At its end, there is nothing.
  let is_empty = select(depth <= 0.0, depth >= 1.0, far.z > near.z);
  if (is_empty) { discard; }
  return saturate((depth - near.z) / (far.z - near.z));
}
