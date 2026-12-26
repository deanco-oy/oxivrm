// Copies what another engine's shadow maps show into a shadow map for avatars. Both look along
// the same direction, so every pixel of ours is one place in theirs, whatever its depth.

struct Import {
  to_theirs: array<mat4x4f, 4>,
  numbers: vec4f, // how many maps there are, room between a shadow and what casts it, -, -
};

@group(0) @binding(0) var<uniform> maps: Import;
@group(0) @binding(1) var map_0: texture_depth_2d;
@group(0) @binding(2) var map_1: texture_depth_2d;
@group(0) @binding(3) var map_2: texture_depth_2d;
@group(0) @binding(4) var map_3: texture_depth_2d;

struct Screen { @builtin(position) clip: vec4f, @location(0) place: vec2f };

@vertex fn screen(@builtin(vertex_index) i: u32) -> Screen {
  let place = vec2f(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
  return Screen(vec4f(place, 0.0, 1.0), place);
}

// The farthest of the four pixels around a place. A slope is then never in front of itself.
fn farthest(map: texture_depth_2d, uv: vec2f) -> f32 {
  let size = vec2f(textureDimensions(map));
  let last = vec2i(size) - 1;
  let corner = vec2i(floor(uv * size - 0.5));
  let a = textureLoad(map, clamp(corner, vec2i(0), last), 0);
  let b = textureLoad(map, clamp(corner + vec2i(1, 0), vec2i(0), last), 0);
  let c = textureLoad(map, clamp(corner + vec2i(0, 1), vec2i(0), last), 0);
  let d = textureLoad(map, clamp(corner + vec2i(1, 1), vec2i(0), last), 0);
  return min(min(a, b), min(c, d));
}

fn farthest_in(i: u32, uv: vec2f) -> f32 {
  switch i {
    case 0u: { return farthest(map_0, uv); }
    case 1u: { return farthest(map_1, uv); }
    case 2u: { return farthest(map_2, uv); }
    default: { return farthest(map_3, uv); }
  }
}

@fragment fn import_depth(in: Screen) -> @builtin(frag_depth) f32 {
  let count = u32(maps.numbers.x);
  for (var i = 0u; i < count; i++) {
    let near = maps.to_theirs[i] * vec4f(in.place, 0.0, 1.0);
    let far = maps.to_theirs[i] * vec4f(in.place, 1.0, 1.0);
    // Their depth is 1 near the light. This map must reach as deep as ours, except the last one.
    if (any(abs(near.xy) > vec2f(1.0)) || (far.z < 0.0 && i + 1u < count)) { continue; }
    let depth = farthest_in(i, vec2f(0.5 + 0.5 * near.x, 0.5 - 0.5 * near.y));
    if (depth <= 0.0) { break; }
    return saturate((depth - near.z) / (far.z - near.z) + maps.numbers.y);
  }
  discard;
  return 1.0;
}
