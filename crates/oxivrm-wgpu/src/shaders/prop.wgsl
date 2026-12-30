// Rooms and props: physically based, unlit, and a short form of MToon.

struct Light {
  place: vec4f, // where it is and 1, or the direction to it and 0
  color: vec4f, // rgb, the first of its shadow maps plus 1, or 0 for none
  aim: vec4f, // where a spotlight shines to, -
  cone: vec4f, // factor and offset for the cone, 1 with six shadow maps, their texel at one meter
};
// The same as in avatar.wgsl.
struct Frame {
  view_proj: mat4x4f,
  light_view_proj: mat4x4f,
  view: mat4x4f,
  eye: vec4f, // the place of the camera and 1, or the direction to it and 0 without perspective
  screen: vec4f,
  key_direction: vec4f, // and whether see-through parts mix as in web viewers
  key_color: vec4f,
  sky: vec4f,
  ground: vec4f,
  rim: vec4f,
  shadow: vec4f, // enabled, texel in uv, texel in meters, light count
  style: vec4f, // extras on, -, -, -
  lights: array<Light, 4>,
  body_shadow: vec4f,
  far_view_proj: mat4x4f, // of the shadow map for avatars farther away
  far_shadow: vec4f, // enabled, texel in uv, texel in meters, -
  room_view_proj: mat4x4f,
  room_shadow: vec4f,
  origin: vec4f,
  surroundings: vec4f, // brightness or 0 for none, cos and sin of their turn, how much they light
};
struct Lamps {
  views: array<mat4x4f, 24>, // of each shadow map
  step: vec4f, // between lookups, -, -, -
};
// The outline of a small prop from above.
struct Foot {
  place: vec4f, // middle of the lowest side, reach
  sides: vec4f, // direction of one side in x and z, half of both sizes
  corner: vec4f, // radius of the corners, -, -, -
};
struct Room {
  view_proj: mat4x4f, // of the shadow map that covers the whole room
  shadow: vec4f, // enabled, texel in uv, texel in meters, exponent for light on holdouts
  contact: vec4f, // number of balls, darkness on props, softness of shadows in meters, number of feet
  low: vec4f, // corners of the space that the balls darken
  high: vec4f,
  balls: array<vec4f, 30>, // the bodies of the avatars: middle, reach
  feet_low: vec4f, // corners of the space that the feet darken
  feet_high: vec4f,
  feet: array<Foot, 32>,
};
struct Material {
  color: vec4f,
  emission: vec4f, // rgb, normal scale
  shade: vec4f, // rgb, shading shift
  surface: vec4f, // metallic, roughness, alpha cutoff, occlusion strength
  numbers: vec4f, // shading toony, -, -, -
  flags: vec4u, // bits, uv set bits, -, -
  uv: array<vec4f, 10>, // two rows of a 2x3 matrix for each texture
};
const TOON = 1u;
const UNLIT = 2u;
const MASK = 4u;
const NORMAL_MAP = 16u;
const DOUBLE_SIDED = 32u;

const T_COLOR = 0u;
const T_NORMAL = 1u;
const T_EMISSION = 2u;
const T_SURFACE = 3u; // metallic and roughness, or the shade colors of MToon
const T_OCCLUSION = 4u;

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var near_map: texture_depth_2d; // around the avatars
@group(0) @binding(2) var room_map: texture_depth_2d;
@group(0) @binding(3) var shadow_sampler: sampler_comparison;
@group(0) @binding(4) var<uniform> room: Room;
@group(0) @binding(5) var<uniform> caster: mat4x4f; // of the shadow map being drawn
@group(0) @binding(6) var far_map: texture_depth_2d; // around avatars farther away
@group(0) @binding(7) var surroundings: texture_cube<f32>; // rougher in each level
@group(0) @binding(8) var surroundings_s: sampler;
@group(0) @binding(9) var lamp_map: texture_depth_2d_array;
@group(0) @binding(10) var<uniform> lamps: Lamps;
@group(1) @binding(0) var<uniform> material: Material;
@group(1) @binding(1) var color_t: texture_2d<f32>;
@group(1) @binding(2) var normal_t: texture_2d<f32>;
@group(1) @binding(3) var emission_t: texture_2d<f32>;
@group(1) @binding(4) var surface_t: texture_2d<f32>;
@group(1) @binding(5) var occlusion_t: texture_2d<f32>;
@group(1) @binding(6) var color_s: sampler;
@group(1) @binding(7) var normal_s: sampler;
@group(1) @binding(8) var emission_s: sampler;
@group(1) @binding(9) var surface_s: sampler;
@group(1) @binding(10) var occlusion_s: sampler;

struct VertexIn {
  @location(0) position: vec3f,
  @location(1) normal: vec2f,
  @location(2) color: vec4f,
  @location(3) uv: vec4f,
  // Rows of the matrix from the mesh to the world.
  @location(4) row0: vec4f,
  @location(5) row1: vec4f,
  @location(6) row2: vec4f,
  @location(7) look: vec4f, // darkness of cast and contact shadows on a holdout, -, -
};
struct VertexOut {
  @builtin(position) clip: vec4f,
  @location(0) world: vec3f,
  @location(1) normal: vec3f,
  @location(2) uv: vec4f,
  @location(3) color: vec4f,
  @location(4) @interpolate(flat) look: vec4f,
};

fn has(flag: u32) -> bool { return (material.flags.x & flag) != 0u; }

// Without a length there is no direction. GPUs differ in what `normalize` makes of that.
fn direction_of(v: vec3f) -> vec3f { return v * inverseSqrt(max(dot(v, v), 1e-20)); }

fn decode(e: vec2f) -> vec3f {
  var n = vec3f(e, 1.0 - abs(e.x) - abs(e.y));
  let t = max(-n.z, 0.0);
  n.x += select(t, -t, n.x >= 0.0);
  n.y += select(t, -t, n.y >= 0.0);
  return normalize(n);
}

fn at(uv: vec4f, slot: u32) -> vec2f {
  let p = vec3f(select(uv.xy, uv.zw, (material.flags.y & (1u << slot)) != 0u), 1.0);
  return vec2f(dot(material.uv[slot * 2u].xyz, p), dot(material.uv[slot * 2u + 1u].xyz, p));
}

fn placed(in: VertexIn, view_proj: mat4x4f) -> VertexOut {
  let p = vec4f(in.position, 1.0);
  let world = vec3f(dot(in.row0, p), dot(in.row1, p), dot(in.row2, p));
  // Normals need the cofactors of the matrix, or uneven scales would tilt them.
  let a = cross(in.row1.xyz, in.row2.xyz);
  let b = cross(in.row2.xyz, in.row0.xyz);
  let c = cross(in.row0.xyz, in.row1.xyz);
  let mirrored = select(1.0, -1.0, dot(in.row0.xyz, a) < 0.0);
  let n = decode(in.normal);
  var normal = mirrored * vec3f(dot(a, n), dot(b, n), dot(c, n));
  let size = max(abs(normal.x), max(abs(normal.y), abs(normal.z)));
  normal = select(vec3f(0.0, 1.0, 0.0), normal / size, size > 0.0);
  return VertexOut(view_proj * vec4f(world, 1.0), world, normalize(normal), in.uv, in.color, in.look);
}

@vertex fn prop_vertex(in: VertexIn) -> VertexOut { return placed(in, frame.view_proj); }

@vertex fn prop_shadow(in: VertexIn) -> VertexOut { return placed(in, caster); }

@fragment fn prop_cutout(in: VertexOut) {
  let alpha = textureSample(color_t, color_s, at(in.uv, T_COLOR)).a * material.color.a * in.color.a;
  if (alpha < material.surface.z) { discard; }
}

// `spread` is the radius of the blur, as a share of the map.
fn lit_in(map: texture_depth_2d, q: vec3f, spread: f32) -> f32 {
  let uv = vec2f(0.5 + 0.5 * q.x, 0.5 - 0.5 * q.y);
  if (any(uv <= vec2f(0.0)) || any(uv >= vec2f(1.0))) { return 1.0; }
  let depth = min(q.z, 0.99999); // past the end of the map, everything in it is in front
  // A ring first. Most places are fully lit or fully dark, and need nothing else.
  var lit = textureSampleCompareLevel(map, shadow_sampler, uv, depth);
  for (var i = 0; i < 5; i++) {
    let angle = f32(i) * 1.2566371;
    lit += textureSampleCompareLevel(map, shadow_sampler, uv + vec2f(cos(angle), sin(angle)) * spread, depth);
  }
  if (lit <= 0.0 || lit >= 6.0) { return lit / 6.0; }
  lit = 0.0;
  for (var i = 0; i < 24; i++) { // evenly spread over a disk
    let angle = f32(i) * 2.3999632;
    let p = uv + vec2f(cos(angle), sin(angle)) * sqrt((f32(i) + 0.5) / 24.0) * spread;
    lit += textureSampleCompareLevel(map, shadow_sampler, p, depth);
  }
  return lit / 24.0;
}

fn shadow_at(world: vec3f, normal: vec3f) -> f32 {
  let light = frame.key_direction.xyz;
  let facing = saturate(dot(normal, light));
  let slope = sqrt(1.0 - facing * facing);
  var lit = 1.0;
  if (frame.shadow.x > 0.5) {
    let texel = frame.shadow.z;
    let radius = max(room.contact.z, 2.2 * texel);
    let p = world + normal * (2.0 * texel + radius * slope) + light * 2.0 * texel;
    let q = (frame.light_view_proj * vec4f(p, 1.0)).xyz;
    if (frame.far_shadow.x > 0.5 && any(abs(q.xy) >= vec2f(1.0))) {
      let texel = frame.far_shadow.z;
      let radius = max(room.contact.z, 1.5 * texel);
      let p = world + normal * (2.0 * texel + radius * slope) + light * 2.0 * texel;
      let q = (frame.far_view_proj * vec4f(p, 1.0)).xyz;
      lit = lit_in(far_map, q, radius / texel * frame.far_shadow.y);
    } else {
      lit = lit_in(near_map, q, radius / texel * frame.shadow.y);
    }
  }
  if (room.shadow.x > 0.5 && lit > 0.0) {
    let texel = room.shadow.z;
    let radius = max(room.contact.z, 2.2 * texel);
    let p = world + normal * (2.0 * texel + radius * slope) + light * 2.0 * texel;
    lit = min(lit, lit_in(room_map, (room.view_proj * vec4f(p, 1.0)).xyz, radius / texel * room.shadow.y));
  }
  return lit;
}

// These two are the same as in avatar.wgsl.
// The direction to a lamp, and how much of its light arrives.
struct Ray { direction: vec3f, strength: f32 };
fn ray_from(light: Light, world: vec3f) -> Ray {
  if (light.place.w < 0.5) { return Ray(light.place.xyz, 1.0); }
  let way = light.place.xyz - world;
  let direction = normalize(way);
  let cone = saturate(light.cone.y - dot(direction, light.aim.xyz) * light.cone.x);
  return Ray(direction, cone * cone / max(dot(way, way), 0.01));
}

// How much of a lamp is not hidden, from 0 to 1.
fn lamp_shadow(light: Light, world: vec3f, normal: vec3f) -> f32 {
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
  let p = world + (normal * (2.0 + 3.0 * slope) + toward * 2.0) * light.cone.w * far;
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

// How much bodies close by keep light away, from 0 to 1.
fn body_contact(world: vec3f, normal: vec3f) -> f32 {
  if (any(world < room.low.xyz) || any(world > room.high.xyz)) { return 0.0; }
  var open = 1.0;
  for (var i = 0u; i < u32(room.contact.x); i++) {
    let ball = room.balls[i];
    let d = ball.xyz - world;
    let far = dot(d, d);
    // Elbows sink into a bed, so what is a little below the surface still counts. What
    // is farther behind it, like somebody on the other side of a wall, does not.
    let toward = saturate(1.0 + dot(normal, d) / (0.8 * ball.w));
    open *= 1.0 - toward * exp(-far / (ball.w * ball.w));
  }
  return 1.0 - open;
}

// The same for small props. They only darken what is below them, so never themselves.
fn prop_contact(world: vec3f, normal: vec3f) -> f32 {
  if (normal.y <= 0.0 || any(world < room.feet_low.xyz) || any(world > room.feet_high.xyz)) { return 0.0; }
  var most = 0.0;
  for (var i = 0u; i < u32(room.contact.w); i++) {
    let foot = room.feet[i];
    let reach = foot.place.w;
    let d = world - foot.place.xyz;
    let p = vec2f(dot(d.xz, foot.sides.xy), dot(d.xz, vec2f(-foot.sides.y, foot.sides.x)));
    let outside = max(length(max(abs(p) - foot.sides.zw + foot.corner.x, vec2f(0.0))) - foot.corner.x, 0.0);
    // A prop may stand a little too deep.
    let below = saturate(1.0 - 2.0 * d.y / reach);
    let gap = min(d.y, 0.0);
    most = max(most, below * exp(-(outside * outside + gap * gap) / (reach * reach)));
  }
  return most * saturate(2.0 * normal.y);
}

fn contact(world: vec3f, normal: vec3f) -> f32 {
  return 1.0 - (1.0 - body_contact(world, normal)) * (1.0 - prop_contact(world, normal));
}

struct Surface { diffuse: vec3f, f0: vec3f, rough: f32 };

// Light that a physically based surface sends toward the camera.
fn reflected(s: Surface, n: vec3f, v: vec3f, l: vec3f) -> vec3f {
  let h = direction_of(l + v);
  let nl = saturate(dot(n, l));
  let nv = saturate(dot(n, v)) + 1e-3;
  let nh = saturate(dot(n, h));
  let a2 = pow(s.rough, 4.0);
  let spread = nh * nh * (a2 - 1.0) + 1.0;
  let k = s.rough * s.rough * 0.5;
  let specular = a2 / (spread * spread) * 0.25 / ((nl * (1.0 - k) + k) * (nv * (1.0 - k) + k));
  let fresnel = s.f0 + (1.0 - s.f0) * pow(1.0 - saturate(dot(h, v)), 5.0);
  return (s.diffuse + min(specular, 16.0) * fresnel) * nl;
}

// From the world to the directions in the texture of what is around.
fn turned_back(d: vec3f) -> vec3f {
  let turn = frame.surroundings.yz;
  return vec3f(turn.x * d.x - turn.y * d.z, d.y, turn.y * d.x + turn.x * d.z);
}

// What the surroundings light a dull surface with. Their roughest reflection gathers light from almost the same
// directions.
fn around(n: vec3f) -> vec3f {
  let strength = frame.surroundings.x * frame.surroundings.w;
  if (strength == 0.0) { return vec3f(0.0); }
  return strength * textureSampleLevel(surroundings, surroundings_s, turned_back(n), 5.0).rgb;
}

// How a surface reflects what is around it. The same as in avatar.wgsl. The numbers were fitted to the
// formula of the light above, summed up over all directions: rows go with powers of roughness, columns with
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

// Straight alpha, which only means something for cut-out and see-through parts.
fn shade(in: VertexOut, front: bool) -> vec4f {
  // Sample everything first: derivatives are only valid before any branch.
  var base = material.color * in.color * textureSample(color_t, color_s, at(in.uv, T_COLOR));
  let emission = material.emission.rgb * textureSample(emission_t, emission_s, at(in.uv, T_EMISSION)).rgb;
  let map = textureSample(surface_t, surface_s, at(in.uv, T_SURFACE)).rgb;
  let creases = textureSample(occlusion_t, occlusion_s, at(in.uv, T_OCCLUSION)).r;
  let normal_uv = at(in.uv, T_NORMAL);
  let bump = textureSample(normal_t, normal_s, normal_uv).xyz * 2.0 - 1.0;
  let alpha_width = fwidth(base.a);
  let p1 = dpdx(in.world);
  let p2 = -dpdy(in.world);
  let uv1 = dpdx(normal_uv);
  let uv2 = -dpdy(normal_uv);

  if (has(MASK)) {
    base.a = saturate((base.a - material.surface.z) / max(alpha_width, 1e-4) + 0.5);
  }
  if (has(UNLIT)) { return base; }

  let side = select(-1.0, 1.0, front || !has(DOUBLE_SIDED));
  let smooth_n = direction_of(in.normal) * side;
  var n = smooth_n;
  if (has(NORMAL_MAP)) {
    let a = cross(p2, n);
    let b = cross(n, p1);
    let t = a * uv1.x + b * uv2.x;
    let u = a * uv1.y + b * uv2.y;
    let size = max(dot(t, t), dot(u, u));
    if (size > 0.0) {
      let k = side * material.emission.w * inverseSqrt(size);
      n = normalize(t * k * bump.x + u * k * bump.y + n * bump.z);
    }
  }
  let v = normalize(frame.eye.xyz - in.world * frame.eye.w);
  let l = frame.key_direction.xyz;
  let shadow = shadow_at(in.world, smooth_n);
  let occlusion = 1.0 + material.surface.w * (creases - 1.0);
  let ambient = mix(frame.ground.rgb, frame.sky.rgb, 0.5 + 0.5 * n.y) * occlusion;

  var surface = Surface(base.rgb, vec3f(0.0), 1.0);
  var color = vec3f(0.0);
  if (has(TOON)) {
    let shade = material.shade.rgb * map;
    let feather = 1.0 - material.numbers.x;
    let lit = saturate((dot(n, l) + material.shade.w + feather) / max(2.0 * feather, 1e-4));
    color = frame.key_color.rgb * mix(shade, base.rgb, min(lit, shadow)) + ambient * base.rgb;
  } else {
    let metallic = material.surface.x * map.b;
    surface.rough = clamp(material.surface.y * map.g, 0.08, 1.0);
    surface.f0 = mix(vec3f(0.04), base.rgb, metallic);
    surface.diffuse = base.rgb * (1.0 - metallic);
    color = reflected(surface, n, v, l) * shadow * frame.key_color.rgb;
    if (frame.surroundings.x > 0.0) {
      color += (ambient + around(n) * occlusion) * surface.diffuse;
      color += mirrored(surface.f0, surface.rough, n, v) * occlusion;
    } else {
      color += ambient * (surface.diffuse + surface.f0 * (1.0 - 0.5 * surface.rough));
    }
  }
  for (var i = 0u; i < u32(frame.shadow.w); i++) {
    let light = frame.lights[i];
    let ray = ray_from(light, in.world);
    let lit = ray.strength * lamp_shadow(light, in.world, smooth_n);
    color += reflected(surface, n, v, ray.direction) * light.color.rgb * lit;
  }
  if (room.contact.y > 0.0) { color *= 1.0 - room.contact.y * contact(in.world, smooth_n); }
  if (frame.style.x > 0.5) { // as for avatars, many lights at once must not burn out
    let brightest = max(color.r, max(color.g, color.b));
    if (brightest > 1.1) { color *= (1.4 - 0.3 * exp((1.1 - brightest) / 0.3)) / brightest; }
  }
  return vec4f(color + emission, base.a);
}

// The color to mix with what is behind it, multiplied by its opacity.
fn layer(c: vec3f, alpha: f32) -> vec4f {
  if (frame.key_direction.w > 0.5) {
    let light = max(c, vec3f(0.0));
    return vec4f(select(1.055 * pow(light, vec3f(1.0 / 2.4)) - 0.055, light * 12.92, light <= vec3f(0.0031308)) * alpha, alpha);
  }
  return vec4f(c * alpha, alpha);
}

@fragment fn prop_solid(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4f {
  return layer(shade(in, front).rgb, 1.0);
}

@fragment fn prop_see_through(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4f {
  let c = shade(in, front);
  return layer(c.rgb, c.a);
}

// not on WebGL {
override samples: u32 = 4u;
struct Covered { @location(0) color: vec4f, @builtin(sample_mask) mask: u32 };

// Leaves cover a part of each pixel instead of blending, so that what is behind them shows between them.
@fragment fn prop_cut(in: VertexOut, @builtin(front_facing) front: bool) -> Covered {
  let c = shade(in, front);
  let count = u32(c.a * f32(samples) + 0.5);
  if (count == 0u) { discard; }
  return Covered(layer(c.rgb, 1.0), (1u << count) - 1u);
}
// }

// Hides what is behind it, but shows nothing itself except the shadows that fall on it.
@fragment fn prop_holdout(in: VertexOut) -> @location(0) vec4f {
  let n = direction_of(in.normal);
  var light = 1.0;
  if (in.look.x > 0.0) { light -= saturate(in.look.x) * (1.0 - shadow_at(in.world, n)); }
  if (in.look.y > 0.0) { light *= 1.0 - saturate(in.look.y) * contact(in.world, n); }
  return vec4f(0.0, 0.0, 0.0, 1.0 - pow(light, room.shadow.w));
}
