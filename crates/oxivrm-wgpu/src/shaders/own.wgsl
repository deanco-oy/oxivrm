// The last part of avatar.wgsl for the shaders of an app, whose code follows it. own.rs renames
// everything before this line, so that an app can use the same names, and nothing after it.
// The docs of `Shader` describe the first part.

// A pixel of an avatar.
struct Here {
  uv: vec2f, // where in the textures, with the animation and movement that the material has
  second_uv: vec2f,
  place: vec3f, // in the world, in meters
  normal: vec3f, // of the side that is seen, without the normal map
  to_eye: vec3f, // the direction to the camera
  pixel: vec2f, // from the top left corner of the picture
  front: bool, // whether it is the front of a triangle
  outline: bool, // whether it belongs to the outline
};
// What `keep` gets.
struct Spot { place: vec3f, uv: vec2f, second_uv: vec2f };
// What `bend` gets: a vertex after the avatar has moved.
struct Point { place: vec3f, normal: vec3f, uv: vec2f, second_uv: vec2f };

// Seconds, as the app counts them.
fn time() -> f32 { return oxi_settings[0].x; }

// The color that this pixel would have without a shader of the app, and how opaque it would be.
fn usual() -> vec4f { return oxi_shade(oxi_in, oxi_front, oxi_outline); }

// The color texture at `here.uv` or another place, tinted as the material says.
fn painted(uv: vec2f) -> vec4f {
  let size = vec2f(oxi_material.uv[0].w, oxi_material.uv[1].w);
  let color = textureSample(oxi_color_t, oxi_color_s, uv / size);
  return oxi_material.color * select(vec4f(1.0), color, oxi_textured(oxi_T_COLOR));
}

// One of the pictures of the app, which count from 0 and repeat at their edges.
fn picture(number: u32, uv: vec2f) -> vec4f {
  return textureSample(oxi_pictures, oxi_surface_s, uv, number);
}

// The direction to the main light, and its color.
fn sun_direction() -> vec3f { return oxi_frame.key_direction.xyz; }
fn sun_color() -> vec3f { return oxi_frame.key_color.rgb; }

// How much of the main light is not hidden from this pixel, from 0 to 1.
fn sun_open() -> f32 {
  if (oxi_frame.shadow.x < 0.5 || oxi_outline) { return 1.0; }
  let near = oxi_frame.style.w * smoothstep(0.0, 0.25, 1.0 - oxi_in.body.x) * oxi_material.uv_motion.w;
  return oxi_key_open(oxi_in.world, oxi_normal, false, oxi_Skip(near, oxi_in.body.x - oxi_in.body.y));
}

// The light from all around that reaches a surface with this normal.
fn sky(normal: vec3f) -> vec3f { return mix(oxi_frame.ground.rgb, oxi_frame.sky.rgb, 0.5 + 0.5 * normal.y); }

// Everything below is not for apps.
@group(1) @binding(10) var oxi_pictures: texture_2d_array<f32>;
@group(1) @binding(21) var<uniform> oxi_settings: array<vec4f, OXI_COUNT>; // time, see-through, -, -, then those of the app
var<private> oxi_in: oxi_VertexOut;
var<private> oxi_front: bool;
var<private> oxi_outline: bool;
var<private> oxi_normal: vec3f;

fn oxi_bent(v: oxi_Vertex) -> oxi_Vertex {
  oxi_read();
  var out = v;
  let animated = oxi_painted_at(v.uv);
  out.position = bend(Point(v.position, oxi_unpack_normal(v.normal), animated, v.uv.zw));
  return out;
}

// Texture coordinates as `Here.uv` has them, before packing.
fn oxi_painted_at(uv: vec4f) -> vec2f {
  return oxi_at(oxi_animate(uv), oxi_T_COLOR) * vec2f(oxi_material.uv[0].w, oxi_material.uv[1].w);
}

fn oxi_keeps(in: oxi_VertexOut) -> bool { return keep(Spot(in.world, oxi_painted_at(in.uv), in.uv.zw)); }

fn oxi_alpha(in: oxi_VertexOut) -> f32 {
  if (!oxi_textured(oxi_T_COLOR)) { return oxi_material.color.a; }
  return textureSample(oxi_color_t, oxi_color_s, oxi_at(oxi_animate(in.uv), oxi_T_COLOR)).a * oxi_material.color.a;
}

// Solid parts have a cutoff of 0.
@fragment fn cutout(in: oxi_VertexOut) {
  oxi_read();
  let alpha = oxi_alpha(in);
  let keeps = oxi_keeps(in);
  if (alpha < oxi_material.surface.z || !keeps) { discard; }
}

@fragment fn cutout_core(in: oxi_VertexOut) {
  oxi_read();
  let alpha = oxi_alpha(in);
  let covered = oxi_coverage(alpha, fwidth(alpha));
  let keeps = oxi_keeps(in);
  if ((oxi_material.surface.z > 0.0 && covered < 1.0) || !keeps) { discard; }
}

fn oxi_color(in: oxi_VertexOut, front: bool, outline: bool) -> vec4f {
  oxi_read();
  oxi_in = in;
  oxi_front = front;
  oxi_outline = outline;
  let side = select(-1.0, 1.0, front || outline || !oxi_has(oxi_DOUBLE_SIDED));
  oxi_normal = oxi_direction_of(in.normal) * side;
  let to_eye = normalize(oxi_frame.eye.xyz - in.world * oxi_frame.eye.w);
  let pixel = in.clip.xy - oxi_frame.origin.xy + oxi_frame.origin.zw;
  // Everything that needs neighboring pixels comes before the first branch.
  let alpha = oxi_alpha(in);
  let covered = oxi_coverage(alpha, fwidth(alpha));
  let keeps = oxi_keeps(in);
  let color = paint(Here(oxi_painted_at(in.uv), in.uv.zw, in.world, oxi_normal, to_eye, pixel, front, outline));
  if (!keeps) { discard; }
  var opacity = 1.0;
  if (CUTOUT) {
    opacity = covered;
    if (covered < 0.02 || (PART == 1u && covered < 1.0) || (PART == 2u && covered >= 1.0)) { discard; }
  } else if (oxi_has(oxi_BLEND) || oxi_settings[0].y > 0.5) {
    opacity = saturate(color.a);
  }
  return oxi_layer(color.rgb, opacity);
}

@fragment fn surface_fragment(in: oxi_VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4f {
  return oxi_color(in, front, false);
}

@fragment fn outline_fragment(in: oxi_VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4f {
  return oxi_color(in, front, true);
}
