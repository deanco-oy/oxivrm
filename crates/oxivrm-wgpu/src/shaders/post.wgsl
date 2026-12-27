// Glow, highlight roll-off, background and the final color encoding.

struct Params {
  glow: vec4f, // strength, threshold, protect highlights, output is an sRGB format
  top: vec4f, // rgb, alpha of the background
  bottom: vec4f,
  picture: vec4f, // share of its width and height that is shown, 1 if there is one, exposure of the film curve or 0
  part: vec4f, // from the picture to the part of it that was drawn: scale, offset
  mixing: vec4f, // whether the source has encoded colors, -, -, -
};
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var linear_s: sampler;
@group(0) @binding(2) var source: texture_2d<f32>;
@group(0) @binding(3) var glow: texture_2d<f32>;
@group(0) @binding(4) var picture: texture_2d<f32>;

struct Corner { @builtin(position) clip: vec4f, @location(0) uv: vec2f };

@vertex fn screen(@builtin(vertex_index) i: u32) -> Corner {
  let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
  return Corner(vec4f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}

// Avatars never touch the sides of the part that lie inside the picture, so around it there is nothing.
fn in_part(uv: vec2f) -> vec2f { return uv * params.part.xy + params.part.zw; }

fn brightest(c: vec3f) -> f32 { return max(c.r, max(c.g, c.b)); }

fn to_srgb(c: vec3f) -> vec3f {
  return select(1.055 * pow(max(c, vec3f(0.0)), vec3f(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3f(0.0031308));
}

fn to_linear(c: vec3f) -> vec3f {
  return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}

// Linear light, multiplied by the opacity.
fn drawn_at(uv: vec2f) -> vec4f {
  let c = textureSample(source, linear_s, in_part(uv));
  if (params.mixing.x > 0.5 && c.a > 0.0) { return vec4f(to_linear(c.rgb / c.a) * c.a, c.a); }
  return c;
}

@fragment fn bright(in: Corner) -> @location(0) vec4f {
  let c = drawn_at(in.uv).rgb;
  let kept = c * smoothstep(params.glow.y, params.glow.y + 0.5, brightest(c));
  return vec4f(min(kept, vec3f(12.0)), 0.0);
}

@fragment fn shrink(in: Corner) -> @location(0) vec4f {
  let d = 1.0 / vec2f(textureDimensions(source));
  var c = textureSample(source, linear_s, in.uv + d);
  c += textureSample(source, linear_s, in.uv - d);
  c += textureSample(source, linear_s, in.uv + d * vec2f(1.0, -1.0));
  c += textureSample(source, linear_s, in.uv + d * vec2f(-1.0, 1.0));
  return 0.25 * c;
}

// A 3x3 tent (1 2 1) of interpolated samples touches 4x4 texels. Four samples at
// the right places between the texels read exactly those, with the same weights.
@fragment fn grow(in: Corner) -> @location(0) vec4f {
  let size = vec2f(textureDimensions(source));
  let place = in.uv * size - 0.5;
  let f = fract(place);
  let corner = floor(place) + 0.5;
  let w0 = (3.0 - 2.0 * f) / 4.0;
  let w1 = (1.0 + 2.0 * f) / 4.0;
  let a = (corner - 1.0 + (2.0 - f) / (3.0 - 2.0 * f)) / size;
  let b = (corner + 1.0 + f / (1.0 + 2.0 * f)) / size;
  var c = w0.x * w0.y * textureSample(source, linear_s, a);
  c += w1.x * w0.y * textureSample(source, linear_s, vec2f(b.x, a.y));
  c += w0.x * w1.y * textureSample(source, linear_s, vec2f(a.x, b.y));
  c += w1.x * w1.y * textureSample(source, linear_s, b);
  return 0.8 * c;
}

// Colors up to 0.85 stay exactly as painted. Brighter ones roll off and keep their hue instead of clipping to white.
fn protect(c: vec3f) -> vec3f {
  let m = brightest(c);
  if (m <= 0.85) { return c; }
  let k = 0.85 + 0.15 * (1.0 - exp((0.85 - m) / 0.3));
  return mix(c * (k / m), vec3f(k), 0.35 * (1.0 - exp(-0.35 * max(m - 1.0, 0.0))));
}

// The ACES film curve as fitted by Stephen Hill, with the scale of 1 / 0.6 that is common on the web.
// It comes from other projects: keep THIRD-PARTY-NOTICES.md.
fn film(c: vec3f) -> vec3f {
  let to_film = mat3x3f(0.59719, 0.07600, 0.02840, 0.35458, 0.90834, 0.13383, 0.04823, 0.01566, 0.83777);
  let to_screen = mat3x3f(1.60475, -0.10208, -0.00327, -0.53108, 1.10813, -0.07276, -0.07367, -0.00605, 1.07602);
  let v = to_film * (c / 0.6);
  let a = v * (v + 0.0245786) - 0.000090537;
  let b = v * (0.983729 * v + 0.4329510) + 0.238081;
  return saturate(to_screen * (a / b));
}

@fragment fn finish(in: Corner) -> @location(0) vec4f {
  let drawn = drawn_at(in.uv);
  var color = vec3f(0.0);
  if (drawn.a > 0.0) {
    color = drawn.rgb / drawn.a;
    if (params.picture.w > 0.0) { color = film(color * params.picture.w); }
    else if (params.glow.z > 0.5) { color = protect(color); }
  }
  let light = textureSample(glow, linear_s, in.uv).rgb * params.glow.x;
  var back = mix(params.top, params.bottom, smoothstep(0.0, 1.0, in.uv.y));
  if (params.picture.z > 0.5) {
    back = vec4f(textureSampleLevel(picture, linear_s, (in.uv - 0.5) * params.picture.xy + 0.5, 0.0).rgb, 1.0);
  }
  let hidden = back.a * (1.0 - drawn.a);
  let alpha = drawn.a + hidden;
  // Premultiplied after encoding, which is what window systems and browsers blend.
  // Glow over a transparent background adds light without adding alpha.
  let solid = (color * drawn.a + back.rgb * hidden) / max(alpha, 1e-5);
  let shown = to_srgb(min(solid + light, vec3f(1.0))) * alpha + to_srgb(min(light, vec3f(1.0))) * (1.0 - alpha);
  return vec4f(select(shown, to_linear(shown), params.glow.w > 0.5), alpha);
}
