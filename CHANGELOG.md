# Changelog

All crates and the web package have the same version number. Until 1.0, a new second number (0.1 to 0.2) can rename or
remove things, and a new third number (0.1.0 to 0.1.1) does not.

## 0.3.0, 1 January 2027

Nothing has to change when you update, unless you serve copies of single files from `dist`: see below.

New:

- **oxivrm-convert**: turns avatars in Unity packages (`.unitypackage`) into VRM, without Unity: bones, looks, face shapes,
  gestures and swinging hair. `UnityPackage` does it in an app. It is behind the feature `avatars`, which is on by
  default. Only convert avatars whose terms allow it. Tried with three real avatars. The most common toon shader and the
  older of the two scripts for swinging hair were not among them, so those may look or move differently.
- **oxivrm-web**: `viewer.load` opens Unity packages too, and `convertUnity` gives the VRM file. What reads them is a file
  of its own, 190 KB, which pages load only for the first package. The switch is `unity`. If you serve copies of single
  files from `dist`, add `oxivrm_unity.js` and `oxivrm_unity_bg.wasm`.

## 0.2.0, 31 December 2026

**To change in web pages when you update:**

- `new Speech(...)` needs `await prepareSpeech()` before the first one. `loadSpeech` and `avatar.listen` work as before.
- `new Motion(bytes)` reads only VRMA. For FBX, BVH, glTF and VMD use `loadMotion`, which works as before.
- If you serve copies of single files from `dist`, add `oxivrm_convert` and `oxivrm_lipsync` (`.js` and `_bg.wasm`). If
  you tell `createViewer` where `wasm` and `worker` are, say it for `convert` and `lipsync` too, if you use them.
- Scenes of three.js with a `scene.environment` now light their avatars with it, so these can look different.
  `avatars.receiveEnvironment = false` keeps the look of before.

New:

- **oxivrm-web**: shaders of your own for the materials of avatars, with `viewer.createShader` and `avatar.setShader`.
  You write a function in WGSL that returns the color, and maybe others that leave out pixels or move the surface.
  Poses, shadows and outlines go on as usual. It works with WebGPU and WebGL 2, and in three.js scenes. See
  [SHADERS.md](crates/oxivrm-web/SHADERS.md) and `examples/shaders.html`. The switch is `shaders`.
- **oxivrm-wgpu**: the same with `Renderer::shader` and `Avatar::set_shader`, behind the feature `shaders`, which is off
  by default.
- **oxivrm-web**: avatars in VR. With `oxivrm/three`, they show in headsets through the WebXR of three.js, with a picture
  for each eye. Tried only with simulated headsets. `examples/vr.html` is a complete page. For other
  libraries, `frameApart` takes several cameras that see the same moment.
- **oxivrm-web**: in three.js scenes, `scene.environment` lights the avatars. `avatars.receiveEnvironment = false` keeps
  it as it was, and `avatars.environmentOnToon` decides about cel-shaded parts. With a `WebGPURenderer`,
  `avatars.receiveShadow` now works.
- **oxivrm-web**: `setReflections` also takes linear colors, as of HDR pictures, and lets the panorama light parts that
  don't shine, with `diffuse` and `toon`. The same is in **oxivrm-wgpu** as `Surroundings::diffuse` and `toon`.
- **oxivrm-web**: avatars and rooms packed with Draco, meshopt or KTX2 load like others. What unpacks them is in files
  of its own, which pages fetch only for such an avatar. The option `unpack` says where they are.
- **oxivrm**: the features `draco` and `meshopt` read meshes packed that way, and `oxivrm::unpack` makes a plain file
  of a packed one. **oxivrm-wgpu**: the feature `ktx2` reads KTX2 images. All three are off by default, and
  **oxivrm-bevy** has them too.
- **oxivrm-web**: a smaller download. What reads FBX, BVH, glTF and VMD animations, and what finds mouth shapes in sound,
  are files of their own now, which pages load only when they use them. `prepareSpeech` loads lip sync in advance, and
  `node build.mjs --compact` builds even smaller files.
- **oxivrm-web**: fixed: `load` could fail with "the graphics card does not answer" if the browser took the graphics card
  away and gave it back while an avatar loaded. Now it begins again.
- **oxivrm-wgpu**: `Renderer::choose_apart_view` keeps the textures of `render_apart` apart for several views.

## 0.1.1, 29 December 2026

The first version on crates.io and npm.

- **oxivrm-web**: viewers that are not drawn come back by themselves after the browser took the graphics card away, so
  a hidden avatar is ready when a page shows it. Before, that began only with its next picture. On computers, pages in
  background tabs no longer wait until people see them.
- **oxivrm-web**: with WebGL 2, no more "Validation Error" lines in the console when the graphics card goes away.
- The readme shows what oxivrm does with pictures and clips. Its longer how-to parts moved to the
  [Rust guide](guides/rust.md), and how to run the tests to [CONTRIBUTING.md](CONTRIBUTING.md).

## 0.1.0, 29 December 2026

The first version.

- **oxivrm**: loads VRM 0.x and 1.0 avatars and `.vrma` animations. Pose, expressions, gaze, constraints, and hair and
  clothes that swing the same at every frame rate and size. Blends, records and saves animations, plants feet, reaches
  with hands, and lets avatars breathe, blink and look around. Things to hold, rooms, and clicks on the body.
- **oxivrm-wgpu**: draws them with wgpu 31. Toon and physically based shading, outlines, shadows, rim light, glow,
  lamps, reflections, rooms, crowds, see-through windows, first person, and an app's own drawing in the same picture.
  Compressed textures for desktops (BC7) and phones (ASTC). WebGL 2 with the feature `webgl`.
- **oxivrm-bevy**, with **oxivrm-wgpu30**: avatars in Bevy 0.20.
- **oxivrm-web**, as the package `oxivrm`: a JavaScript interface for pages, with types. It draws with WebGPU, or with
  WebGL 2 in browsers without it. Optional helpers aim and turn the camera, and an element `<vrm-avatar>` needs no code.
  Avatars can stand in the scene of another 3D library, which shares its graphics connection. With
  `avatars.receiveShadow`, objects of that scene shade them, and the style `webMixing` mixes see-through parts as such
  libraries do. There, `avatars.clamps` allows smaller colors with `webMixing`, which take less memory, and `avatars.clamped`
  tells whether they are in use. Errors have codes. Pages that only want WebGL import `oxivrm/webgl`.
  With a beginner guide, live examples, and a guide for moving an existing page.
- **oxivrm-convert**: turns FBX, BVH, glTF and VMD animations into `.vrma`.
- **oxivrm-lipsync**: mouth shapes from speech, live or recorded.
- **oxivrm-doctor**: checks, repairs and losslessly shrinks avatar files.

It was tested on a single graphics card so far. The readme lists [where it was tried].

[where it was tried]: https://github.com/deanco-oy/oxivrm/blob/main/README.md#where-it-was-tried
