// MToon 1.0 (VRMC_materials_mtoon) with optional extras, a small PBR fallback
// for materials without MToon, and unlit materials.

struct Light {
  place: vec4f, // where it is and 1, or the direction to it and 0
  color: vec4f, // rgb, the first of its shadow maps plus 1, or 0 for none
  aim: vec4f, // where a spotlight shines to, -
  cone: vec4f, // factor and offset for the cone, 1 with six shadow maps, their texel at one meter
};
struct Frame {
  view_proj: mat4x4f,
  light_view_proj: mat4x4f,
  view: mat4x4f,
  eye: vec4f, // the place of the camera and 1, or the direction to it and 0 without perspective
  screen: vec4f, // width, height, cot(fov / 2) or 2 / height, near or the depth of the picture
  key_direction: vec4f, // and whether see-through parts mix as in web viewers
  key_color: vec4f,
  sky: vec4f, // and how much the surroundings light cel-shaded parts
  ground: vec4f,
  rim: vec4f, // rgb, width in meters
  shadow: vec4f, // enabled, texel in uv, texel in meters, light count
  style: vec4f, // extras on, outline min px, outline max px, how far a head casts no shadow on itself or 0
  lights: array<Light, 4>,
  body_shadow: vec4f, // rgb, softness in meters or 0 for none
  far_view_proj: mat4x4f, // of the shadow map for avatars farther away
  far_shadow: vec4f, // enabled, texel in uv, texel in meters, -
  room_view_proj: mat4x4f, // of the shadow map that covers the whole room
  room_shadow: vec4f, // as for far_shadow
  origin: vec4f, // top left corner of the picture in its texture, and in the whole picture, in pixels
  surroundings: vec4f, // brightness or 0 for none, cos and sin of their turn, how much they light
};
struct Lamps {
  views: array<mat4x4f, 24>, // of each shadow map
  step: vec4f, // between lookups, -, -, -
};
struct Material {
  color: vec4f,
  shade: vec4f, // rgb, shading shift
  emission: vec4f, // rgb, shading toony
  matcap: vec4f, // rgb, gi equalization
  rim: vec4f, // rgb, rim lighting mix
  outline: vec4f, // rgb, outline lighting mix
  numbers: vec4f, // rim power, rim lift, shading shift scale, normal scale
  surface: vec4f, // metallic, roughness, alpha cutoff, outline width
  uv_motion: vec4f, // scroll xy, rotation, avatar scale
  flags: vec4u, // bits, uv set bits, texture bits, -
  uv: array<vec4f, 20>, // two rows of a 2x3 matrix for each texture, then its size before packing
};
const TOON = 1u;
const UNLIT = 2u;
const BLEND = 8u;
const NORMAL_MAP = 16u;
const DOUBLE_SIDED = 32u;
const OUTLINE_SCREEN = 64u;
const SHADE_IS_COLOR = 128u; // the shade texture is the color texture
const NECK_APART = 256u; // the neck has less shadow
// How far from a neck everything still belongs to its own avatar, in meters: from the collar
// through the head and its hair.
const NECK_REACH = 0.45;

// Whether this pipeline draws cut-out parts. Solid ones must not contain a
// discard, because it stops GPUs from skipping hidden pixels early.
override CUTOUT = false;
// Which pixels of a cut-out part to draw: 0 all, 1 those that it covers fully, 2 its soft edge.
override PART = 0u;
// Whether the avatar has its own shadow strength on the neck, which needs more lookups.
override NECK = false;

const T_COLOR = 0u;
const T_SHADE = 1u;
const T_NORMAL = 2u;
const T_EMISSION = 3u;
const T_SHIFT = 4u;
const T_MATCAP = 5u;
const T_RIM = 6u;
const T_OUTLINE = 7u;
const T_UV_MASK = 8u;
const T_SURFACE = 9u;

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var shadow_map: texture_depth_2d;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;
@group(0) @binding(3) var scene_depth: texture_2d<f32>;
@group(0) @binding(4) var surroundings: texture_cube<f32>; // rougher in each level
@group(0) @binding(5) var surroundings_s: sampler;
@group(0) @binding(6) var lamp_map: texture_depth_2d_array;
@group(0) @binding(7) var<uniform> lamps: Lamps;
@group(0) @binding(8) var far_map: texture_depth_2d;
@group(1) @binding(0) var<uniform> material: Material;
@group(1) @binding(1) var color_t: texture_2d<f32>;
@group(1) @binding(2) var shade_t: texture_2d<f32>;
@group(1) @binding(3) var normal_t: texture_2d<f32>;
@group(1) @binding(4) var emission_t: texture_2d<f32>;
@group(1) @binding(5) var shift_t: texture_2d<f32>;
@group(1) @binding(6) var matcap_t: texture_2d<f32>;
@group(1) @binding(7) var rim_t: texture_2d<f32>;
@group(1) @binding(8) var outline_t: texture_2d<f32>;
@group(1) @binding(9) var uv_mask_t: texture_2d<f32>;
@group(1) @binding(10) var surface_t: texture_2d<f32>;
@group(1) @binding(11) var color_s: sampler;
@group(1) @binding(12) var shade_s: sampler;
@group(1) @binding(13) var normal_s: sampler;
@group(1) @binding(14) var emission_s: sampler;
@group(1) @binding(15) var shift_s: sampler;
@group(1) @binding(16) var matcap_s: sampler;
@group(1) @binding(17) var rim_s: sampler;
@group(1) @binding(18) var outline_s: sampler;
@group(1) @binding(19) var uv_mask_s: sampler;
@group(1) @binding(20) var surface_s: sampler;

// A vertex after the avatar has moved.
struct Vertex { position: vec3f, normal: u32, smooth_normal: u32, uv: vec4f };
struct VertexOut {
  // Exactly the same in every pass, so that the visible surface finds its own depth.
  @builtin(position) @invariant clip: vec4f,
  @location(0) world: vec3f,
  @location(1) normal: vec3f,
  @location(2) uv: vec4f,
  // 0 for the head and what hangs from it, 1 for the rest, soft along the chin. Then the same times
  // how much of its own shadows stays, which is less on some necks.
  @location(3) body: vec2f,
};

fn has(flag: u32) -> bool { return (material.flags.x & flag) != 0u; }
fn textured(slot: u32) -> bool { return (material.flags.z & (1u << slot)) != 0u; }

// Without a length there is no direction. GPUs differ in what `normalize` makes of that.
fn direction_of(v: vec3f) -> vec3f { return v * inverseSqrt(max(dot(v, v), 1e-20)); }

fn decode(e: vec2f) -> vec3f {
  var n = vec3f(e, 1.0 - abs(e.x) - abs(e.y));
  let t = max(-n.z, 0.0);
  n.x += select(t, -t, n.x >= 0.0);
  n.y += select(t, -t, n.y >= 0.0);
  return normalize(n);
}

fn unpack_normal(packed: u32) -> vec3f { return decode(unpack2x16snorm(packed)); }

// The top 8 bits hold something else.
fn unpack_smooth_normal(packed: u32) -> vec3f {
  return decode(vec2f(f32(bitcast<i32>(packed << 20u) >> 20u), f32(bitcast<i32>(packed << 8u) >> 20u)) / 2047.0);
}

fn place(uv: vec2f, slot: u32) -> vec2f {
  let p = vec3f(uv, 1.0);
  return vec2f(dot(material.uv[slot * 2u].xyz, p), dot(material.uv[slot * 2u + 1u].xyz, p));
}

fn pick(uv: vec4f, slot: u32) -> vec2f {
  return select(uv.xy, uv.zw, (material.flags.y & (1u << slot)) != 0u);
}

// Both UV sets after the UV animation, which comes before each texture's own transform.
fn animate(uv: vec4f) -> vec4f {
  let speed = material.uv_motion;
  if (all(speed.xyz == vec3f(0.0))) { return uv; }
  let mask = textureSampleLevel(uv_mask_t, uv_mask_s, place(pick(uv, T_UV_MASK), T_UV_MASK), 0.0).b;
  let c = cos(speed.z * mask);
  let s = sin(speed.z * mask);
  let q = uv - 0.5;
  let turned = vec4f(c * q.x + s * q.y, c * q.y - s * q.x, c * q.z + s * q.w, c * q.w - s * q.z);
  return turned + 0.5 + speed.xyxy * mask;
}

fn at(uv: vec4f, slot: u32) -> vec2f { return place(pick(uv, slot), slot); }

fn on_screen(position: vec3f) -> vec4f { return frame.view_proj * vec4f(position, 1.0); }
fn on_map(position: vec3f) -> vec4f { return frame.light_view_proj * vec4f(position, 1.0); }

// In the top 8 bits: one number for both, or 4 bits for each.
fn body_of(packed: u32) -> vec2f {
  let both = vec2f(vec2u(packed >> 28u, (packed >> 24u) & 15u)) / 15.0;
  return select(vec2f(f32(packed >> 24u) / 255.0), both, has(NECK_APART));
}

fn surface_of(at_rest: Vertex) -> VertexOut {
  let v = bent(at_rest);
  return VertexOut(on_screen(v.position), v.position, unpack_normal(v.normal), v.uv, body_of(v.smooth_normal));
}

fn shadow_of(at_rest: Vertex) -> VertexOut {
  let v = bent(at_rest);
  return VertexOut(on_map(v.position), v.position, vec3f(0.0), v.uv, vec2f(0.0));
}

fn outline_of(at_rest: Vertex) -> VertexOut {
  let in = bent(at_rest);
  let extras = frame.style.x > 0.5;
  let normal = unpack_normal(in.normal);
  let direction = select(normal, unpack_smooth_normal(in.smooth_normal), extras);
  let clip = frame.view_proj * vec4f(in.position, 1.0);
  let meters_per_pixel = 2.0 * clip.w / (frame.screen.z * frame.screen.y);
  var width = material.surface.w;
  if (has(OUTLINE_SCREEN)) {
    width *= frame.screen.y * meters_per_pixel; // a share of the screen height
  } else {
    width *= material.uv_motion.w; // meters, for an avatar at its normal size
  }
  if (extras) { // never thinner than a line can be drawn, never clumsy up close
    width = clamp(width, frame.style.y * meters_per_pixel, max(frame.style.y, frame.style.z) * meters_per_pixel);
  }
  if (textured(T_OUTLINE)) {
    width *= textureSampleLevel(outline_t, outline_s, at(animate(in.uv), T_OUTLINE), 0.0).g;
  }
  let world = in.position + direction * width;
  var out = VertexOut(frame.view_proj * vec4f(world, 1.0), world, normal, in.uv, vec2f(0.0));
  // A hair behind the surface, for places where the outline has no width.
  out.clip.z = select(out.clip.z - 3e-4 / frame.screen.w, out.clip.z * 0.9999, frame.eye.w > 0.5);
  return out;
}

// not on WebGL {
struct VertexIn {
  @location(0) position: vec3f,
  @location(1) normal: u32,
  @location(2) smooth_normal: u32,
  @location(3) uv: vec2f,
  @location(4) second_uv: vec2f,
};

fn vertex(in: VertexIn) -> Vertex {
  return Vertex(in.position, in.normal, in.smooth_normal, vec4f(in.uv, in.second_uv));
}

@vertex fn surface_vertex(in: VertexIn) -> VertexOut { return surface_of(vertex(in)); }
@vertex fn shadow_vertex(in: VertexIn) -> VertexOut { return shadow_of(vertex(in)); }
@vertex fn outline_vertex(in: VertexIn) -> VertexOut { return outline_of(vertex(in)); }
// Solid parts need nothing but their depth.
@vertex fn surface_depth(@location(0) position: vec3f) -> @builtin(position) @invariant vec4f { return on_screen(position); }
@vertex fn shadow_depth(@location(0) position: vec3f) -> @builtin(position) vec4f { return on_map(position); }
// }

fn lit_at(uv: vec2f, depth: f32) -> f32 {
  return textureSampleCompareLevel(shadow_map, shadow_sampler, uv, depth);
}

// How much of a pixel a cut-out part covers.
fn coverage(alpha: f32, width: f32) -> f32 {
  let cutoff = material.surface.z;
  if (frame.style.x > 0.5) { return saturate((alpha - cutoff) / max(width, 1e-4) + 0.5); }
  return select(0.0, 1.0, alpha >= cutoff);
}

// For drawing only depth in a pass that has colors.
@fragment fn nothing() {}

// Lookups are written out instead of looped over, so that a GPU can start them all at once.
fn four(uv: vec2f, depth: f32, x: vec4f, y: vec4f) -> f32 {
  return lit_at(uv + vec2f(x.x, y.x), depth) + lit_at(uv + vec2f(x.y, y.y), depth)
    + lit_at(uv + vec2f(x.z, y.z), depth) + lit_at(uv + vec2f(x.w, y.w), depth);
}

fn five(uv: vec2f, depth: f32, step: f32) -> f32 {
  return lit_at(uv, depth) + four(uv, depth, step * vec4f(-2.0, -1.0, 1.0, 2.0), vec4f(0.0));
}

fn coarse(map: texture_depth_2d, view_proj: mat4x4f, shadow: vec4f, world: vec3f, normal: vec3f) -> f32 {
  let light = frame.key_direction.xyz;
  let slope = 1.0 - saturate(dot(normal, light));
  let q = view_proj * vec4f(world + (normal * (2.0 + 2.0 * slope) + light * 2.0) * shadow.z, 1.0);
  let uv = vec2f(0.5 + 0.5 * q.x, 0.5 - 0.5 * q.y);
  if (any(uv < vec2f(0.0)) || any(uv > vec2f(1.0))) { return 1.0; }
  let depth = min(q.z, 0.99999); // past the end of the map, everything in it is in front
  var lit = 0.0;
  for (var y = -1; y <= 1; y++) {
    for (var x = -1; x <= 1; x++) {
      lit += textureSampleCompareLevel(map, shadow_sampler, uv + vec2f(f32(x), f32(y)) * shadow.y, depth);
    }
  }
  return lit / 9.0;
}

// In a wide crowd, the fine shadow map only covers the avatars closest to the camera.
fn far_shadow_at(world: vec3f, normal: vec3f) -> f32 {
  if (frame.far_shadow.x < 0.5) { return 1.0; }
  let lit = coarse(far_map, frame.far_view_proj, frame.far_shadow, world, normal);
  if (frame.room_shadow.x < 0.5 || lit <= 0.0) { return lit; }
  return min(lit, room_shadow_at(world, normal));
}

// not on WebGL {
@group(0) @binding(9) var room_map: texture_depth_2d;

fn room_shadow_at(world: vec3f, normal: vec3f) -> f32 {
  return coarse(room_map, frame.room_view_proj, frame.room_shadow, world, normal);
}

fn depth_at(pixel: vec2f, last: vec2i) -> f32 {
  return textureLoad(scene_depth, clamp(vec2i(pixel), vec2i(0), last), 0).x;
}
// }

// `sharp` is for shadows that the caller turns into a crisp edge. Most pixels are
// far from one, and for those five samples give the same result as 25.
fn shadow_at(world: vec3f, normal: vec3f, sharp: bool) -> f32 {
  let light = frame.key_direction.xyz;
  let slope = 1.0 - saturate(dot(normal, light));
  let p = world + normal * frame.shadow.z * (2.0 + 5.0 * slope) + light * frame.shadow.z * 2.0;
  let q = frame.light_view_proj * vec4f(p, 1.0);
  let uv = vec2f(0.5 + 0.5 * q.x, 0.5 - 0.5 * q.y);
  if (any(uv < vec2f(0.0)) || any(uv > vec2f(1.0))) { return far_shadow_at(world, normal); }
  if (sharp) {
    let d = 2.4 * frame.shadow.y;
    let corners = four(uv, q.z, vec4f(-d, d, -d, d), vec4f(-d, -d, d, d));
    let probes = corners + lit_at(uv, q.z);
    if (probes <= 0.0 || probes >= 5.0) { return probes / 5.0; }
  }
  let step = 1.2 * frame.shadow.y;
  var lit = five(uv - vec2f(0.0, 2.0 * step), q.z, step) + five(uv - vec2f(0.0, step), q.z, step);
  lit += five(uv, q.z, step);
  lit += five(uv + vec2f(0.0, step), q.z, step) + five(uv + vec2f(0.0, 2.0 * step), q.z, step);
  return lit / 25.0;
}

// The direction to a lamp, and how much of its light arrives.
struct Ray { direction: vec3f, strength: f32 };
fn ray_from(light: Light, world: vec3f) -> Ray {
  if (light.place.w < 0.5) { return Ray(light.place.xyz, 1.0); }
  let way = light.place.xyz - world;
  let direction = normalize(way);
  let cone = saturate(light.cone.y - dot(direction, light.aim.xyz) * light.cone.x);
  return Ray(direction, cone * cone / max(dot(way, way), 0.01));
}

// How much of a lamp is not hidden, from 0 to 1. What is closer than `skipped` does not count.
fn lamp_shadow(light: Light, world: vec3f, normal: vec3f, skipped: f32) -> f32 {
  if (light.color.w < 0.5) { return 1.0; }
  let away = world - light.place.xyz;
  var layer = u32(light.color.w) - 1u;
  if (light.cone.z > 0.5) { // one for each side of a cube
    let a = abs(away);
    if (a.x >= a.y && a.x >= a.z) { layer += select(0u, 1u, away.x < 0.0); }
    else if (a.y >= a.z) { layer += select(2u, 3u, away.y < 0.0); }
    else { layer += select(4u, 5u, away.z < 0.0); }
  }
  let far = max(length(away), 1e-3);
  let toward = -away / far;
  let slope = 1.0 - saturate(dot(normal, toward));
  let p = world + (normal * (2.0 + 3.0 * slope) + toward * 2.0) * light.cone.w * far + toward * min(skipped, 0.5 * far);
  let q = lamps.views[layer] * vec4f(p, 1.0);
  if (q.w <= 0.0) { return 1.0; }
  let uv = vec2f(0.5 + 0.5 * q.x / q.w, 0.5 - 0.5 * q.y / q.w);
  if (any(uv < vec2f(0.0)) || any(uv > vec2f(1.0))) { return 1.0; }
  var lit = 0.0;
  for (var y = -1; y <= 1; y++) {
    for (var x = -1; x <= 1; x++) {
      let at = uv + vec2f(f32(x), f32(y)) * lamps.step.x;
      lit += textureSampleCompareLevel(lamp_map, shadow_sampler, at, layer, q.z / q.w);
    }
  }
  return lit / 9.0;
}

fn crisp(open: f32, sharp: bool) -> f32 { return select(open, smoothstep(0.3, 0.7, open), sharp); }

// How far a part of an avatar looks past itself for shadows, and how much of that counts on its neck,
// where it looks farther.
struct Skip { near: f32, neck: f32 };

// Where the collar and the jaw fade into the neck, both ways of looking count. All other places need
// only one of them. In a loop, the lookup is in the shader once: some graphics drivers write every
// call out in full, and browsers would then take much longer to start. The bound must not be a
// constant, or they do the same with the loop. Without `NECK` there is no loop either, which is ready
// even sooner.
fn ways(skip: Skip) -> u32 { return select(1u, 2u, skip.neck > 0.0 && skip.neck < 1.0); }

// How far to look past the avatar in one of these ways, and how much it counts.
fn way(skip: Skip, i: u32) -> vec2f {
  if (i == 1u || skip.neck >= 1.0) { return vec2f(NECK_REACH * material.uv_motion.w, skip.neck); }
  return vec2f(skip.near, 1.0 - skip.neck);
}

// How much of the main light arrives. Looking for shadows from a point closer to the light skips what
// is in between.
fn key_open(world: vec3f, normal: vec3f, sharp: bool, skip: Skip) -> f32 {
  var open = 0.0;
  if (NECK) {
    for (var i = 0u; i < ways(skip); i++) {
      let way = way(skip, i);
      open += crisp(shadow_at(world + frame.key_direction.xyz * way.x, normal, sharp), sharp) * way.y;
    }
  } else {
    open = crisp(shadow_at(world + frame.key_direction.xyz * skip.near, normal, sharp), sharp);
  }
  return open;
}

// The same for a lamp.
fn lamp_open(light: Light, world: vec3f, normal: vec3f, sharp: bool, skip: Skip) -> f32 {
  var open = 0.0;
  if (NECK) {
    for (var i = 0u; i < ways(skip); i++) {
      let way = way(skip, i);
      open += crisp(lamp_shadow(light, world, normal, way.x), sharp) * way.y;
    }
  } else {
    open = crisp(lamp_shadow(light, world, normal, skip.near), sharp);
  }
  return open;
}

// A wide, soft shadow for the body, which also falls on what faces away from the light.
fn body_shadow_at(world: vec3f, normal: vec3f) -> f32 {
  let light = frame.key_direction.xyz;
  // The light fades out over what turns away from it. A sudden end would draw a line on round arms.
  let facing = smoothstep(-0.7, -0.2, dot(normal, light));
  if (facing <= 0.0) { return 0.0; }
  let radius = frame.body_shadow.w * material.uv_motion.w;
  let q = frame.light_view_proj * vec4f(world + normal * radius * 0.5 + light * frame.shadow.z * 2.0, 1.0);
  let uv = vec2f(0.5 + 0.5 * q.x, 0.5 - 0.5 * q.y);
  if (any(uv < vec2f(0.0)) || any(uv > vec2f(1.0))) { return facing * far_shadow_at(world, normal); }
  let wide = radius / frame.shadow.z * frame.shadow.y;
  // The 32 points are spread evenly over a disk. Most of the body is fully lit
  // or fully dark. The first 8 points go around the rim of the disk, where any edge
  // that crosses it shows up.
  var lit = four(uv, q.z, wide * vec4f(0.849905, -0.944037, 0.536604, -0.357895), wide * vec4f(0.446696, 0.248836, -0.834525, 0.855153));
  lit += four(uv, q.z, wide * vec4f(-0.319400, 0.826105, 0.435028, -0.850446), wide * vec4f(-0.888036, -0.381674, 0.759194, -0.271323));
  if (lit <= 0.0 || lit >= 8.0) { return facing * lit / 8.0; }
  lit += four(uv, q.z, wide * vec4f(-0.159645, 0.349803, -0.503642, 0.634370), wide * vec4f(0.146248, -0.222515, 0.207894, -0.139462));
  lit += four(uv, q.z, wide * vec4f(-0.738879, 0.812359, 0.125000, 0.024436), wide * vec4f(0.030551, 0.109307, 0.000000, -0.278438));
  lit += four(uv, q.z, wide * vec4f(0.201222, -0.369267, -0.117003, -0.223135), wide * vec4f(0.262459, -0.065319, 0.435242, -0.429635));
  lit += four(uv, q.z, wide * vec4f(0.484115, 0.242790, 0.179412, -0.540756), wide * vec4f(0.176799, -0.518824, 0.572002, -0.313382));
  lit += four(uv, q.z, wide * vec4f(-0.387148, -0.089437, 0.549070, 0.538958), wide * vec4f(0.550674, -0.690200, 0.462761, -0.536329));
  lit += four(uv, q.z, wide * vec4f(-0.036063, -0.512814, -0.688314, 0.188092), wide * vec4f(0.779791, -0.614530, 0.478904, -0.836060));
  return facing * lit / 32.0;
}

// Meters from the camera, apart from a number that is the same everywhere.
fn distance_of(depth: vec4f) -> vec4f {
  if (frame.eye.w > 0.5) { return frame.screen.w / max(depth, vec4f(1e-7)); }
  return (1.0 - depth) * frame.screen.w;
}

// How much open space lies just past this pixel's edge, in 0..1. Gives a rim of even width.
fn edge(clip: vec4f, normal: vec3f) -> f32 {
  let n = (frame.view * vec4f(normal, 0.0)).xy;
  let l = length(n);
  if (l <= 0.35) { return 0.0; }
  let width = frame.rim.w * material.uv_motion.w;
  let depth = distance_of(clip.zzzz).x;
  let pixels = width * frame.screen.z * frame.screen.y * 0.5 / select(1.0, depth, frame.eye.w > 0.5);
  let direction = vec2f(n.x, -n.y) / l;
  // A part of the picture may be all there is.
  let last = vec2i(textureDimensions(scene_depth)) - 1;
  let way = direction * pixels;
  let here = clip.xy - frame.origin.xy;
  let there = vec4f(
    depth_at(here + way * 0.125, last), depth_at(here + way * 0.375, last),
    depth_at(here + way * 0.625, last), depth_at(here + way * 0.875, last));
  let gaps = distance_of(there) - depth;
  let open = dot(smoothstep(vec4f(5.0 * width), vec4f(12.0 * width), gaps), vec4f(0.25));
  return smoothstep(0.1, 0.7, open) * smoothstep(0.35, 0.75, l);
}

fn ramp(x: f32) -> f32 {
  let feather = 1.0 - material.emission.w;
  return saturate((x + feather) / max(2.0 * feather, 1e-4));
}

struct Surface { diffuse: vec3f, f0: vec3f, rough: f32 };

// Light that a physically based surface sends toward the camera.
fn reflected(s: Surface, n: vec3f, v: vec3f, l: vec3f) -> vec3f {
  let h = direction_of(l + v);
  let nl = saturate(dot(n, l));
  let nv = saturate(dot(n, v)) + 1e-3;
  let a2 = pow(s.rough, 4.0);
  let nh = saturate(dot(n, h));
  let spread = nh * nh * (a2 - 1.0) + 1.0;
  let k = s.rough * s.rough * 0.5;
  let specular = a2 / (spread * spread) * 0.25 / ((nl * (1.0 - k) + k) * (nv * (1.0 - k) + k));
  let fresnel = s.f0 + (1.0 - s.f0) * pow(1.0 - saturate(dot(h, v)), 5.0);
  return (s.diffuse + specular * fresnel) * nl;
}

fn pbr(color: vec3f, uv: vec4f, world: vec3f, smooth_n: vec3f, n: vec3f, v: vec3f, shadow: f32, ambient: vec3f, skip: Skip) -> vec3f {
  let map = textureSample(surface_t, surface_s, at(uv, T_SURFACE));
  let metallic = material.surface.x * map.b;
  let rough = clamp(material.surface.y * map.g, 0.08, 1.0);
  let f0 = mix(vec3f(0.04), color, metallic);
  let diffuse = color * (1.0 - metallic);
  let surface = Surface(diffuse, f0, rough);
  var out = reflected(surface, n, v, frame.key_direction.xyz) * shadow * frame.key_color.rgb;
  for (var i = 0u; i < u32(frame.shadow.w); i++) {
    let light = frame.lights[i];
    let ray = ray_from(light, world);
    let lit = ray.strength * lamp_open(light, world, smooth_n, false, skip);
    out += reflected(surface, n, v, ray.direction) * light.color.rgb * lit;
  }
  if (frame.surroundings.x > 0.0) { return out + (ambient + around(n, frame.surroundings.x * frame.surroundings.w)) * diffuse + mirrored(f0, rough, n, v); }
  return out + ambient * (diffuse + f0 * (1.0 - 0.5 * rough));
}

// From the world to the directions in the texture of what is around.
fn turned_back(d: vec3f) -> vec3f {
  let turn = frame.surroundings.yz;
  return vec3f(turn.x * d.x - turn.y * d.z, d.y, turn.y * d.x + turn.x * d.z);
}

// What the surroundings light a dull surface with. Their roughest reflection gathers light from almost the same
// directions.
fn around(n: vec3f, strength: f32) -> vec3f {
  if (strength == 0.0) { return vec3f(0.0); }
  return strength * textureSampleLevel(surroundings, surroundings_s, turned_back(n), 5.0).rgb;
}

// How a surface reflects what is around it. The numbers were fitted to the same formula as the
// light above, summed up over all directions: rows go with powers of roughness, columns with
// powers of the slant.
fn mirrored(f0: vec3f, rough: f32, n: vec3f, v: vec3f) -> vec3f {
  let nv = saturate(dot(n, v));
  let slant = vec4f(1.0, nv, nv * nv, nv * nv * nv);
  let r = vec4f(1.0, rough, rough * rough, rough * rough * rough);
  let own = dot(r, slant * mat4x4f(
    -0.052, 5.335, -8.406, 4.081, 0.541, -12.865, 30.423, -17.441,
    2.399, 3.713, -28.677, 20.558, -2.353, 3.601, 6.575, -7.148));
  let white = exp2(-8.0 * nv) * dot(r, slant * mat4x4f(
    0.998, 4.504, -18.476, 14.243, -4.11, -5.725, 65.57, -66.094,
    6.088, -8.17, -68.306, 89.706, -2.997, 9.852, 20.578, -37.741));
  let d = reflect(-v, n);
  let light = textureSampleLevel(surroundings, surroundings_s, turned_back(d), rough * 5.0).rgb;
  let once = f0 * saturate(own) + saturate(white);
  // The rest bounces inside a rough surface before it leaves, and takes on more of its color.
  let again = 1.0 + f0 * (1.0 / clamp(own + white, 0.2, 1.0) - 1.0);
  return light * frame.surroundings.x * once * again;
}

fn shade(in: VertexOut, front: bool, outline: bool) -> vec4f {
  let extras = frame.style.x > 0.5;
  let uv = animate(in.uv);
  // Sample everything first: derivatives are only valid before any branch.
  let color_uv = at(uv, T_COLOR);
  var painted = vec4f(1.0);
  if (textured(T_COLOR)) { painted = textureSample(color_t, color_s, color_uv); }
  var base = material.color * painted;
  var emission = material.emission.rgb;
  if (textured(T_EMISSION) && any(emission != vec3f(0.0))) {
    emission *= textureSample(emission_t, emission_s, at(uv, T_EMISSION)).rgb;
  }
  var shade_color = material.shade.rgb;
  if (has(SHADE_IS_COLOR)) { shade_color *= painted.rgb; }
  else if (textured(T_SHADE)) { shade_color *= textureSample(shade_t, shade_s, at(uv, T_SHADE)).rgb; }
  var shift = material.shade.w;
  if (textured(T_SHIFT)) {
    shift += textureSample(shift_t, shift_s, at(uv, T_SHIFT)).r * material.numbers.z;
  }
  var rim_mask = vec3f(1.0);
  if (textured(T_RIM)) { rim_mask = textureSample(rim_t, rim_s, at(uv, T_RIM)).rgb; }
  let normal_uv = at(uv, T_NORMAL);
  var bump = vec3f(0.0, 0.0, 1.0);
  if (has(NORMAL_MAP)) { bump = textureSample(normal_t, normal_s, normal_uv).xyz * 2.0 - 1.0; }
  let alpha_width = fwidth(base.a);
  let p1 = dpdx(in.world);
  let p2 = -dpdy(in.world);
  // Packed textures are scaled, but the directions of their normals are not.
  let unpacked = vec2f(material.uv[T_NORMAL * 2u].w, material.uv[T_NORMAL * 2u + 1u].w);
  let uv1 = dpdx(normal_uv) * unpacked;
  let uv2 = -dpdy(normal_uv) * unpacked;

  if (CUTOUT) {
    base.a = coverage(base.a, alpha_width);
    if (base.a < 0.02 || (PART == 1u && base.a < 1.0) || (PART == 2u && base.a >= 1.0)) { discard; }
  } else if (!has(BLEND)) {
    base.a = 1.0;
  }
  if (has(UNLIT)) { return vec4f(base.rgb, base.a); }
  if (outline && material.outline.w == 0.0) { return vec4f(material.outline.rgb, base.a); }

  let side = select(-1.0, 1.0, front || outline || !has(DOUBLE_SIDED));
  let smooth_n = direction_of(in.normal) * side;
  var n = smooth_n;
  if (has(NORMAL_MAP)) {
    let a = cross(p2, n);
    let b = cross(n, p1);
    let t = a * uv1.x + b * uv2.x;
    let u = a * uv1.y + b * uv2.y;
    let size = max(dot(t, t), dot(u, u));
    if (size > 0.0) {
      let k = side * material.numbers.w * inverseSqrt(size);
      n = normalize(t * k * bump.x + u * k * bump.y + n * bump.z);
    }
  }
  let v = normalize(frame.eye.xyz - in.world * frame.eye.w);
  let l = frame.key_direction.xyz;
  let ambient_here = mix(frame.ground.rgb, frame.sky.rgb, 0.5 + 0.5 * n.y);
  let ambient_even = 0.5 * (frame.ground.rgb + frame.sky.rgb);
  let shadowed = frame.shadow.x > 0.5 && !outline;
  let near = frame.style.w * smoothstep(0.0, 0.25, 1.0 - in.body.x) * material.uv_motion.w;
  let skip = Skip(near, in.body.x - in.body.y);

  var lit = ramp(dot(n, l) + shift);
  var open = 1.0;
  if (shadowed && (lit > 0.0 || !has(TOON))) {
    open = key_open(in.world, smooth_n, extras && has(TOON), skip);
  }
  if (!has(TOON)) {
    return vec4f(pbr(base.rgb, uv, in.world, smooth_n, n, v, open, ambient_here, skip) + emission, base.a);
  }

  if (extras) { lit = min(lit, open); } else { lit *= open; }
  let key = frame.key_color.rgb;
  var ambient = mix(ambient_here, ambient_even, material.matcap.w);
  if (frame.sky.w > 0.0) {
    let up = vec3f(0.0, 1.0, 0.0);
    let even = 0.5 * (around(up, frame.sky.w) + around(-up, frame.sky.w));
    ambient += mix(around(n, frame.sky.w), even, material.matcap.w);
  }
  var color = key * mix(shade_color, base.rgb, lit) + ambient * base.rgb;
  var around = key + ambient;
  for (var i = 0u; i < u32(frame.shadow.w); i++) {
    let light = frame.lights[i];
    let ray = ray_from(light, in.world);
    let facing = dot(n, ray.direction);
    var received = light.color.rgb * ray.strength;
    if (light.color.w > 0.5 && !outline && facing > -0.1) {
      received *= lamp_open(light, in.world, smooth_n, extras, skip);
    }
    if (extras) { // tints the side it hits, and leaves the painted shade colors of the rest alone
      let hit = smoothstep(-0.1, 0.35, facing) * received;
      color += hit * mix(shade_color, base.rgb, 0.7) * 0.8;
      around += hit;
    } else {
      color += received * mix(shade_color, base.rgb, ramp(facing + shift));
      around += received;
    }
  }
  if (extras) { // many lights at once must not burn out, or make plain cloth glow
    let brightest = max(color.r, max(color.g, color.b));
    if (brightest > 1.1) { color *= (1.4 - 0.3 * exp((1.1 - brightest) / 0.3)) / brightest; }
  }

  var rim = vec3f(0.0);
  if (textured(T_MATCAP)) {
    let x = direction_of(vec3f(v.z, 0.0, -v.x));
    let y = cross(v, x);
    let ball = vec2f(0.5 + 0.495 * dot(x, n), 0.5 - 0.495 * dot(y, n));
    rim = material.matcap.rgb * textureSampleLevel(matcap_t, matcap_s, place(ball, T_MATCAP), 0.0).rgb;
  }
  let fresnel = saturate(1.0 - dot(n, v) + material.numbers.y);
  rim += material.rim.rgb * pow(fresnel, max(material.numbers.x, 1e-5));
  color += rim * rim_mask * mix(vec3f(1.0), around, material.rim.w);
  if (shadowed && frame.body_shadow.w > 0.0 && in.body.y > 0.0) {
    // Strands of fur and hair have the normals of what they grow on, so the light is on that side of
    // them, whichever side the camera sees.
    let outward = select(smooth_n, smooth_n * side, CUTOUT);
    let dark = (1.0 - body_shadow_at(in.world, outward)) * in.body.y;
    color *= mix(vec3f(1.0), frame.body_shadow.rgb, dark);
  }
  color += emission;

  if (outline) { return vec4f(material.outline.rgb * mix(vec3f(1.0), color, material.outline.w), base.a); }
  if (frame.rim.w > 0.0) {
    let behind = normalize(l * vec3f(-1.0, 1.0, -1.0));
    let reached = smoothstep(-0.35, 0.5, dot(smooth_n, behind));
    if (reached > 0.0) {
      color += edge(in.clip, smooth_n) * reached * frame.rim.rgb * (0.25 + 0.75 * base.rgb);
    }
  }
  return vec4f(color, base.a);
}

// The color to mix with what is behind it, multiplied by its opacity.
fn layer(c: vec3f, alpha: f32) -> vec4f {
  if (frame.key_direction.w > 0.5) {
    var light = max(c, vec3f(0.0));
    // More than 1 is the exposure of a film curve on top.
    if (frame.key_direction.w > 1.0) { light = film(light * (frame.key_direction.w - 1.0)); }
    return vec4f(select(1.055 * pow(light, vec3f(1.0 / 2.4)) - 0.055, light * 12.92, light <= vec3f(0.0031308)) * alpha, alpha);
  }
  return vec4f(c * alpha, alpha);
}
