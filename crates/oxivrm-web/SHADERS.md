# Your own shaders

You can replace how a material of an avatar looks, completely. You write a function that returns the color of a pixel.
oxivrm does the rest as usual: the avatar moves, casts shadows, has outlines and smooth edges, and hides what is behind it.

```js
const glow = await viewer.createShader(`
  fn paint(here: Here) -> vec4f {
    let wave = 0.5 + 0.5 * sin(here.place.y * 40.0 - time() * settings.speed);
    return usual() + vec4f(settings.tint * wave, 0.0);
  }`,
  { settings: { tint: "#3060ff", speed: 4 } },
);
avatar.setShader(glow, "Hair"); // the name of a material, or its place in avatar.materialNames, or nothing for all
glow.set({ speed: 8 });         // at any time, and at once
avatar.setShader(null, "Hair"); // as before
```

The code is WGSL, the language of WebGPU. The same code also works in browsers that only have WebGL 2, and for avatars in
a three.js scene, where the viewer is `avatars.viewer`. [examples/shaders.html](examples/shaders.html) shows four looks
with a button for each.

## The functions that you write

| Function | What it does |
| --- | --- |
| `fn paint(here: Here) -> vec4f` | Returns the color, in linear light, and the opacity. Without it, the material looks as usual. |
| `fn keep(spot: Spot) -> bool` | Says whether to draw a pixel at all. Its shadow goes with it, so do not use the camera here. |
| `fn bend(point: Point) -> vec3f` | Returns where a vertex goes, in the world. Set `reach` to the most that it moves, in meters. |

All are optional, and you can add functions and constants of your own. The opacity only counts for materials that are
transparent in the file, or for all with `seeThrough: true`.

`paint` also colors the outlines of toon materials. `if (here.outline) { ... }` tells them apart.

## What they can use

| In `here` | |
| --- | --- |
| `uv`, `second_uv` | where in the textures |
| `place` | where in the world, in meters |
| `normal` | the direction away from the surface, without the normal map |
| `to_eye` | the direction to the camera |
| `pixel` | where in the picture, from its top left corner |
| `front`, `outline` | whether it is the front of a triangle, and whether it is an outline |

`spot` has `place`, `uv` and `second_uv`, and `point` has these and `normal`.

| Function | |
| --- | --- |
| `usual()` | what the material looks like without your shader, with all light and shadow. Only in `paint`. |
| `painted(uv)` | its color texture, with the color of the material |
| `picture(number, uv)` | one of the `pictures` that you gave to `createShader`. They repeat at their edges. |
| `sun_direction()`, `sun_color()` | the main light |
| `sun_open()` | how much of it arrives here, from 0 in the shadow to 1. Only in `paint`. |
| `sky(normal)` | the light from all around |
| `time()` | seconds. It goes on with the pictures, and `shader.time` reads or sets it. |
| `settings.name` | your settings: `f32`, `vec2f`, `vec3f` or `vec4f`, by how many numbers you gave |

A toon look of your own needs only a few of them:

```wgsl
fn paint(here: Here) -> vec4f {
  let color = painted(here.uv).rgb;
  let lit = step(0.2, dot(here.normal, sun_direction())) * sun_open();
  return vec4f(color * (sky(here.normal) + sun_color() * lit), 1.0);
}
```

## Good to know

- `createShader` fails with the code "bad-shader" if there are mistakes. The message has the line in your code.
- WGSL allows `usual`, `painted` and `picture` only outside of an `if` that depends on the pixel. Call them first, and use
  what they return where you need it.
- The names in these tables and all that begin with `oxi_` are taken, and so are `CUTOUT`, `PART` and `NECK`.
- The first picture with a new shader has to compile it. `await viewer.prepareShader(glow, avatar, "Hair")` before
  `setShader` does that in the background.
- Avatars that have the same shader share its settings. For other values, make another one.
- `bend` and `keep` cost a little more, because shadows then cannot be kept from one picture to the next.
- `setMaterial` still changes what `usual()` and `painted` return.
- After the browser took the graphics card away, shaders come back by themselves, with their settings.
- In Rust the feature `shaders` of oxivrm-wgpu adds the same, with `Renderer::shader` and `Avatar::set_shader`.
