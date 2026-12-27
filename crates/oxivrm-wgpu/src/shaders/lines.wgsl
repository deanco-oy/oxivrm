// Lines with the same width at any distance.

struct Frame { // the start of what avatar.wgsl has
  view_proj: mat4x4f,
  light_view_proj: mat4x4f,
  view: mat4x4f,
  eye: vec4f,
  screen: vec4f, // width, height, -, -
  key_direction: vec4f, // and whether see-through parts mix as in web viewers
};
struct Corner {
  @builtin(position) position: vec4f,
  @location(0) @interpolate(flat) color: vec3f,
};

const HALF_WIDTH = 0.75; // in pixels

@group(0) @binding(0) var<uniform> frame: Frame;

@vertex
fn line_vertex(
  @builtin(vertex_index) index: u32,
  @location(0) start: vec3f,
  @location(1) end: vec3f,
  @location(2) color: vec3f,
) -> Corner {
  var a = frame.view_proj * vec4f(start, 1.0);
  var b = frame.view_proj * vec4f(end, 1.0);
  // Cut off what is in front of the near plane, where directions on the screen make no sense.
  let inside = vec2f(a.w - a.z, b.w - b.z);
  if inside.x < 0.0 && inside.y < 0.0 {
    return Corner(vec4f(2.0, 2.0, 0.0, 1.0), color);
  }
  if inside.x < 0.0 {
    a = mix(a, b, inside.x / (inside.x - inside.y));
  } else if inside.y < 0.0 {
    b = mix(b, a, inside.y / (inside.y - inside.x));
  }
  let pixels = frame.screen.xy * 0.5;
  let way = (b.xy / b.w - a.xy / a.w) * pixels;
  let size = length(way);
  let along = select(vec2f(1.0, 0.0), way / max(size, 1e-6), size > 1e-6);
  // Four corners as a strip.
  let at_end = index > 1u;
  let side = select(-1.0, 1.0, (index & 1u) == 1u);
  var place = select(a, b, at_end);
  // The ends stick out by half a width, so that lines that meet have no gap.
  let outward = select(-along, along, at_end);
  place = vec4f(place.xy + (outward + vec2f(-along.y, along.x) * side) * HALF_WIDTH / pixels * place.w, place.zw);
  return Corner(place, color);
}

// The color to mix with what is behind it, multiplied by its opacity.
fn layer(c: vec3f, alpha: f32) -> vec4f {
  if (frame.key_direction.w > 0.5) {
    let light = max(c, vec3f(0.0));
    return vec4f(select(1.055 * pow(light, vec3f(1.0 / 2.4)) - 0.055, light * 12.92, light <= vec3f(0.0031308)) * alpha, alpha);
  }
  return vec4f(c * alpha, alpha);
}

@fragment
fn line_fragment(corner: Corner) -> @location(0) vec4f {
  return layer(corner.color, 1.0);
}
