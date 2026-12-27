# oxivrm for web pages

Shows VRM avatars in a canvas, with [oxivrm] and [oxivrm-wgpu] compiled to
WebAssembly. Everything happens in the browser: files that people open are not uploaded.

New to this? The [beginner guide] goes step by step, and the [examples] are complete pages. After building, open them
through a web server in this folder, such as `python3 -m http.server`, at `/examples/`. For pages that show avatars in
another way today, there is a [guide for moving].

```js
import { createViewer, loadMotion } from "./dist/index.js";

const file = fetch("avatar.vrm");                          // arrives while the graphics card starts
const viewer = await createViewer(canvas, { quality: "medium" });
const avatar = await viewer.load(file);                    // or an address, File, Blob or ArrayBuffer
avatar.setAlive(true);                                     // breathing, blinking, small glances
avatar.setExpression("happy", 0.7, 0.3);                   // to 0.7, over 0.3 seconds
avatar.play(await loadMotion("dance.vrma"));               // also FBX, BVH, glTF and VMD
viewer.setLighting("sunset", 1);
viewer.setBackground("#5a4b89", "#f99c61");                // without colors, the page shows through

const middle = avatar.height / 2;
const stop = viewer.run(canvas, (seconds) => {             // draws every animation frame
  viewer.setCamera(0, middle, 4, 0, middle, 0);
  avatar.lookAt(0, middle, 4);
});

stop();
viewer.remove(avatar);
avatar.free();                                             // JavaScript does not do this by itself in time
```

More of what it can do:

```js
const avatar = await viewer.load(file, { touch: true, progress: (share) => (bar.value = share) });
const room = await viewer.loadProp("room.glb");            // any glTF binary without an avatar
viewer.useLampsOf(room);                                   // the lamps in its file
room.play("door", 1, "hold");                              // its own animations
const cup = await viewer.loadProp("cup.glb");
cup.hold(avatar, "rightHand");                             // or cup.wear(avatar), cup.fixTo(avatar, "chest")

avatar.play(walk);                                         // layers: walk, and wave with one arm
avatar.play(wave, { layer: 1, repeat: "once", parts: ["rightArm"] });
avatar.plantFeet(true);                                    // no sliding
avatar.reach("leftHand", 0.3, 1, 0.4);
avatar.setMorph("smile_left", 0.4);                        // any shape of the face, for face tracking

const stop = avatar.listen(audioNode);                     // the mouth follows a voice or a microphone
avatar.speakAlong(await loadSpeech("hello.mp3"), player.currentTime); // every frame; more exact

avatar.setOverride("angry", "blink", 0.3);                // this face takes away only 30% of a blink
avatar.lookToward(30, -10);                                // or by angles: to its left, and up
viewer.run(canvas, beforeFrame, () => {                    // your own movement on top of the animations
  const [x, y, z, w] = avatar.boneRotation("head");
  avatar.adjustBone("head", ...nod(x, y, z, w));           // for this frame only
});

const [, y, , w] = avatar.worldRotation("head");           // where the face points in the last picture

avatar.setSwing({ stiffness: 0.5, gravity: 0.2 }, "ribbon_L"); // a name from avatar.swingingBones, and all below it
const { strand } = avatar.nearestStrand(x, y, z);          // then holdStrand every time the mouse moves, and dropStrand
avatar.holdStrand(strand, x, y, z);

walk.extras = { steps: [0.2, 0.7] };                       // your notes, saved in the file by toVrma
if (avatar.events.some(({ kind }) => kind === "ended")) next();

viewer.setStyle({ bodyShadow: true, film: 1 });            // or headShadows: false, for faces without shadows of hair
viewer.setStyle({ from: "web" });                          // the look of the usual web libraries, with their light values

canvas.onclick = ({ offsetX, offsetY }) => viewer.pick(avatar, offsetX, offsetY)?.bone; // "head"

avatar.startRecording();
const vrma = avatar.stopRecording().toVrma();              // or make a movement: Motion.empty().setBone(...)

viewer.setLighting({ from: "night", color: "#ffd0a0", lamps: [{ position: [1, 2, 1], color: "#ff4000" }] });
viewer.setReflections("studio");                           // for metal and leather
viewer.setFirstPerson(avatar);                             // what the avatar sees
```

`dist/index.d.ts` and `dist/oxivrm_core.d.ts` list everything, with types. To drive the loop yourself, call
`viewer.frame(seconds)` instead of `viewer.run`. Positions are in meters, with +Y up, and avatars face +Z.

### Your own drawing around the avatars

Without colors for `setBackground`, the canvas is see-through. So flat things need nothing from this library: put another
canvas, a video or any element under or over it, with WebGL or whatever you like.

What has to share depth, glow or film colors with the avatars is drawn into the same picture, with WebGPU:

```js
viewer.setLayers({
  behind(layer) { /* before the avatars */ },
  front({ device, queue, color, depth, samples, viewProjection }) {  // after the avatars, before glow and film colors
    const encoder = device.createCommandEncoder();
    const pass = encoder.beginRenderPass({
      colorAttachments: [{ view: color, loadOp: "load", storeOp: "store" }],
      depthStencilAttachment: { view: depth, depthLoadOp: "load", depthStoreOp: "store" },
    });
    // The pipeline needs layer.colorFormat, layer.depthFormat and layer.samples.
    pass.end();
    queue.submit([encoder.finish()]);
  },
});
```

Colors are linear and multiplied by their opacity, and depth is 1 near the camera and 0 far away, so pipelines compare
with `"greater-equal"`. Make pipelines and buffers again when `device` is another one than before, because the browser can
take the graphics card away.

### Avatars in the scene of another 3D library

If a page already has a 3D scene, avatars can stand in it, with its camera, light, depth and shadows. They are drawn with the
graphics connection of the other library, so no picture has to be copied. [THREE.md](THREE.md) has a ready adapter, and says how
to connect others.

## Build it

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.131           # the version of wasm-bindgen in Cargo.lock
npm install
npm run build                                              # writes dist/ and prints the sizes
npm test                                                   # opens the sample avatars in Chrome and tries all parts, twice
```

`dist/demo.html` is a viewer in a single file. Open it with a double click and drop an avatar on it.

The download is 556 KB with Brotli, or 1.1 MB in browsers without WebGPU, which get the folder `webgl` instead. A page
that needs less can leave parts out: `node build.mjs --features=limbs,props` builds only the ones it names, and
`--features=` none, which makes 360 KB.

| Feature | Adds | Size |
| --- | --- | --- |
| `astc` | compressed textures on phones and tablets, which take a quarter of the memory there | 3 KB |
| `convert` | FBX, BVH, glTF and VMD animations, besides VRMA | 72 KB |
| `lipsync` | mouth shapes from sound: `listen` and `loadSpeech` | 33 KB |
| `props` | rooms, furniture and things to hold or wear | 31 KB |
| `limbs` | planted feet, reaching hands, and the breathing in `setAlive`, which only blinks without it | 15 KB |
| `touch` | `pick`, which finds what is under the mouse | 10 KB |
| `record` | making, recording and saving animations | 8 KB |
| `lines` | `showPhysics`, which draws how hair and clothes swing | 5 KB |
| `swing` | settings for hair and clothes, `holdStrand` and `push` | 2 KB |
| `share` | `frameApart`, and the adapter in [THREE.md](THREE.md), which only pages that import it load | 3 KB |
| `webgl` | the folder `webgl`, for browsers without WebGPU | nothing for the others |
| `layers` | `setLayers`, for your own drawing in the same picture | 1 KB |

The page that takes dropped files is only in `demo/`, and is not part of the library.

`dist/THIRD-PARTY-NOTICES.md` has the licenses of everything in the build. Publish it together with the other files. The
build stops if a library has a license that is not known to fit.

## Good to know

- It draws with WebGPU. Browsers without it get another file, which draws with WebGL 2. The other browsers never
  download it. `viewer.graphics` tells which one it is. If a browser has neither, `createViewer` fails, so show a
  message.
- With WebGL 2 the picture is nearly the same. Cut-out parts of props have harder edges, and avatars far from the others
  miss the shadows of furniture. `setLayers` fails, and web workers prepare the images, so avatars appear later. The
  browser compiles the shaders while an avatar loads, if it has `KHR_parallel_shader_compile`. Still, the page pauses
  for a moment when the first avatar appears, 0.17 seconds in a test on a first visit. In a test at high quality, Edge
  held on to about 270 MB more of shared graphics memory than with WebGPU, but no more at medium.
  `createViewer(canvas, { graphics: "webgl" })` shows how a page looks there.
- **Tested** in Chrome and Edge on Windows 11 with one graphics card, an NVIDIA GeForce RTX 2080, and in Chrome on Linux
  with a software renderer. On the graphics card, WebGL 2 was tried by asking for it and by leaving WebGPU out.
  **Not tested:** AMD, Intel and all other graphics cards, Firefox, Safari, macOS, phones and tablets.
- Serve the files with gzip or Brotli. The core shrinks to a third.
- The browser reads the images and the graphics card compresses them. On phones, web workers do it, so that the page
  keeps moving. Pages that forbid workers still load avatars, but stutter meanwhile on phones. The policy of a page
  has to allow `'wasm-unsafe-eval'`.
- Compressing on the graphics card shows a large avatar one to two seconds sooner. In a test with one of 52 MB, Edge then
  held on to about 30 MB more of graphics memory at medium quality, and 14 MB at high. If that memory matters more to
  you, use `createViewer(canvas, { images: "workers" })`.
- Errors have a `code` that a page can react to: `no-gpu`, `not-found`, `bad-file`, `out-of-memory` and `gpu-lost`.
- `viewer.free()` gives all memory of the graphics card back at once. Call it when the canvas leaves the page.
- Browsers take the graphics card away at times, such as when its driver is updated or a phone runs out of memory.
  The viewer then loads all files again by itself, and avatars go on where they were. So keep files reachable at
  their addresses, or give their content to `load`, which remembers it. `viewer.on("lost", ...)`, `"restored"` and
  `"gaveUp"` tell the page.

[oxivrm]: https://github.com/deanco-oy/oxivrm/blob/main/README.md
[oxivrm-wgpu]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-wgpu/README.md
[beginner guide]: https://github.com/deanco-oy/oxivrm/blob/main/guides/getting-started.md
[examples]: https://github.com/deanco-oy/oxivrm/tree/main/crates/oxivrm-web/examples
[guide for moving]: https://github.com/deanco-oy/oxivrm/blob/main/guides/from-three-vrm.md
