# oxivrm for web pages

Shows VRM avatars in a canvas, with [oxivrm] and [oxivrm-wgpu] compiled to
WebAssembly. Everything happens in the browser: files that people open are not uploaded.

oxivrm is an independent project. It is not official, and not connected to the VRM Consortium.

New to this? The [beginner guide] goes step by step, and the [examples] are complete pages. After building, open them
through a web server in this folder, such as `npx serve`, at `/examples/`. For pages that show avatars in
another way today, there is a [guide for moving].

```sh
npm install oxivrm
```

Pages without npm use the folder `dist` of that package, or [build it](#build-it) themselves.

An avatar on a page needs a single line of code, `import "oxivrm/element"`, or without a bundler:

```html
<script type="module" src="dist/element.js"></script>
<vrm-avatar src="avatar.vrm" frame="portrait" orbit></vrm-avatar>
```

For everything else there is a viewer:

```js
import { createViewer, loadMotion } from "oxivrm";

const file = fetch("avatar.vrm");                          // arrives while the graphics card starts
const viewer = await createViewer(canvas, { quality: "medium" });
const avatar = await viewer.load(file);                    // or an address, File, Blob or ArrayBuffer
avatar.setAlive(true);                                     // breathing, blinking, small glances
avatar.setExpression("happy", 0.7, 0.3);                   // to 0.7, over 0.3 seconds
avatar.play(await loadMotion("dance.vrma"));               // also FBX, BVH, glTF and VMD
viewer.setLighting("sunset", 1);
viewer.setBackground("#5a4b89", "#f99c61");                // without colors, the page shows through

viewer.setCamera(0, 1, 4, 0, 1, 0);                        // from where, to where
const stop = viewer.run(canvas, (seconds) => {             // draws every animation frame
  avatar.lookAt(0, 1, 4);
});

stop();
viewer.remove(avatar);
avatar.free();                                             // JavaScript does not do this by itself in time
viewer.free();                                             // when the canvas leaves the page
```

Two more files are only downloaded by pages that import them. `oxivrm/camera` aims at an avatar of any size, and lets
people turn and zoom:

```js
import { frameAvatar, orbit } from "oxivrm/camera";

frameAvatar(viewer, avatar, "portrait");                   // or "full"
const view = orbit(viewer);                                // the mouse and fingers
view.frame(avatar, "full");
avatar.lookAt(...view.eye);
```

`oxivrm/element` is the element from above. Its attributes `src`, `motion`, `frame`, `orbit`, `lighting`, `background` and
`alive` can change at any time. It draws only while it can be seen, sends the events `load`, `progress` and `error`, and has
`viewer` and `avatar` for all the rest.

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
avatar.getExpression("blink");                             // 0 to 1, whatever moves it; shownExpression after other faces
avatar.lookToward(30, -10);                                // or by angles: to its left, and up
viewer.run(canvas, beforeFrame, () => {                    // your own movement on top of the animations
  const [x, y, z, w] = avatar.boneRotation("head");
  avatar.adjustBone("head", ...nod(x, y, z, w));           // for this frame only
});

const [, y, , w] = avatar.worldRotation("head");           // where the face points in the last picture

avatar.bonePosition("leftHand");                           // in the world; nodePosition, nodeRotation and nodeParents for every part
avatar.nodeRestRotation("leftHand");                       // in the T-pose of the file. Avatars load with hanging arms instead
const places = avatar.readBones();                         // all avatar.bones at once, seven numbers each
avatar.readBones(places);                                  // again, without making anything new

avatar.setSwing({ stiffness: 0.5, gravity: 0.2 }, "ribbon_L"); // a name from avatar.swingingBones, and all below it
const { strand } = avatar.nearestStrand(x, y, z);          // then holdStrand every time the mouse moves, and dropStrand
avatar.holdStrand(strand, x, y, z);
avatar.nearestStrand(x, y, z, "head");                     // only hair; setSwing takes a VRM bone or the number of a strand too
avatar.setObstacles([{ point: [0, 0.5, 0], normal: [0, 1, 0] }]); // hair and clothes rest on a bed; also balls and capsules
avatar.setSwingMotion({ travel: 0.25 });                   // hair stays calm while place moves the avatar
avatar.settleSwing();                                      // and hangs still at once, after a move that nobody saw

walk.bones;                                                // what it moves, by VRM names; also walk.expressions
const onTheSpot = walk.inPlace();                          // for a walk that would leave; inPlace(true) keeps the sway
const middle = walk.cut(1.5, 4);                           // only these seconds
avatar.seek(voice.currentTime, 1);                         // with setSpeed(0, 1), your page owns the time of a layer
viewer.animate(0);                                         // the new pose for boneRotation, without a picture yet

walk.extras = { steps: [0.2, 0.7] };                       // your notes, saved in the file by toVrma
avatar.extras;                                             // and those in the file of an avatar
if (avatar.events.some(({ kind }) => kind === "ended")) next();

avatar.setMaterial({ color: "#ffc0d0", rimPower: 3 }, "Hair"); // from avatar.materialNames, or its place there
avatar.setShader(await viewer.createShader(code), "Hair"); // a shader of your own, see SHADERS.md
avatar.turnNode("tail", x, y, z, w);                       // parts that are no VRM bones
avatar.poseNodes(numbers);                                 // or the whole skeleton, if your page animates it

viewer.setStyle({ bodyShadow: true, film: 1 });            // or headShadows: false, for faces without shadows of hair
await viewer.load(file, { neckShadow: 0 });                // no shadow of its head on this avatar's neck, 0.5 is half
viewer.setStyle({ from: "web" });                          // the look of the usual web libraries, with their light values
viewer.setStyle({ webMixing: true });                      // see-through blush and lashes are exactly as strong as there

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
graphics connection of the other library, so no picture has to be copied. [THREE.md](THREE.md) has a ready adapter, also for
VR headsets, and says how to connect others.

### With bundlers, frameworks and other sites

Nothing has to be set up. The library finds its own files with `new URL(..., import.meta.url)`, which bundlers copy.
This was tried with Vite 8, webpack 5 and Next.js 16, and all of them pack the part for WebGL 2 too, which only browsers
without WebGPU download.

- **Frameworks that prepare pages on a server:** importing the files there does no harm, but `createViewer` needs a
  browser. In React, call it in an effect, and give everything back when the component goes:

  ```jsx
  function Avatar({ src }) {
    const canvas = useRef(null);
    useEffect(() => {
      let gone = false;
      const starting = createViewer(canvas.current);
      starting
        .then(async (viewer) => {
          if (gone) return;
          frameAvatar(viewer, await viewer.load(src));
          viewer.run(canvas.current);
        })
        .catch((error) => gone || console.error(error));
      return () => {
        gone = true;
        starting.then((viewer) => viewer.free(), () => {});
      };
    }, [src]);
    return <canvas ref={canvas} style={{ width: 300, height: 400 }} />;
  }
  ```

- **Without a bundler:** put the folder `dist` on your server and import `./dist/index.js`. It also works from another
  site, if that one allows it with the header `access-control-allow-origin`, as sites for sharing packages do.
- **Pages with a content security policy** need `script-src 'wasm-unsafe-eval'`, and `worker-src blob:` if the files
  come from another site.
- **If a bundler moves the files somewhere else**, say where they are:
  `createViewer(canvas, { wasm, worker, convert, lipsync, unity, unpack: { images, meshes }, webgl: { wasm, worker } })`.
  `convert`, `lipsync` and `unity` are for `oxivrm_convert_bg.wasm`, `oxivrm_lipsync_bg.wasm` and `oxivrm_unity_bg.wasm`,
  which only pages fetch that use other animations than VRMA, lip sync, or Unity packages. `unpack` is for `unpack_images_bg.wasm` and `unpack_meshes_bg.wasm`, which
  pages fetch only for packed avatars.

### Only WebGL

A page that draws with WebGL anyway, such as one whose 3D library uses it, can import `oxivrm/webgl`,
`oxivrm/webgl/three`, `oxivrm/webgl/camera` and `oxivrm/webgl/element` in place of those without `webgl`. They have
the same functions, except `setLayers`, and never look for WebGPU, so bundlers leave its part out of what you put on
your server: 5.1 MB instead of 7.0 MB in a test with Vite. Visitors download the same as before. Without a bundler,
the folder `dist/webgl` is all you need. Use one or the other in a page, not both.

## Build it

You need [Rust](https://rustup.rs) and [Node.js](https://nodejs.org).

```sh
git clone https://github.com/deanco-oy/oxivrm
cd oxivrm/crates/oxivrm-web
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.131           # the version of wasm-bindgen in Cargo.lock
npm install
npm run build                                              # writes dist/ and prints the sizes
npm pack                                                   # or this, which also makes a package for other projects
```

The tests need the sample avatars, which `scripts/fetch-avatars.sh` downloads:

```sh
npm test                                                   # opens the sample avatars in Chrome and tries all parts, twice
# In other browsers, with their WebDriver. WebKit needs --webgl.
DRIVER=geckodriver BROWSER=firefox xvfb-run node tests/parts.mjs
DRIVER=WebKitWebDriver BROWSER=MiniBrowser xvfb-run node tests/parts.mjs --webgl
```

`dist/demo.html` is a viewer in a single file. Open it with a double click and drop an avatar on it.

The download is 570 KB with Brotli, or 1.1 MB in browsers without WebGPU, which get the folder `webgl` instead. A page
that needs less can leave parts out: `node build.mjs --features=limbs,props` builds only the ones it names, and
`--features=` none, which makes 430 KB. The parts for `convert`, `lipsync` and `unity` are files of their own, which
browsers load only when a page needs them: with the first animation that is not VRMA, with the first `listen`,
`loadSpeech` or `prepareSpeech`, and with the first Unity package.

`node build.mjs --compact` makes the files about a tenth smaller. It needs `rustup component add rust-src` and settings
of the Rust compiler that may still change, and the console then no longer says what went wrong if oxivrm has a bug.

| Feature | Adds | Size |
| --- | --- | --- |
| `astc` | compressed textures on phones and tablets, which take a quarter of the memory there | 3 KB |
| `convert` | FBX, BVH, glTF and VMD animations, besides VRMA | 170 KB, only when needed |
| `lipsync` | mouth shapes from sound: `listen` and `loadSpeech` | 45 KB, only when needed |
| `unity` | avatars in `.unitypackage` files: `viewer.load` opens them, and `convertUnity` gives the VRM file | 190 KB, only when needed |
| `props` | rooms, furniture and things to hold or wear | 31 KB |
| `limbs` | planted feet, reaching hands, and the breathing in `setAlive`, which only blinks without it | 15 KB |
| `touch` | `pick`, which finds what is under the mouse | 10 KB |
| `record` | making, recording and saving animations | 8 KB |
| `lines` | `showPhysics`, which draws how hair and clothes swing | 5 KB |
| `materials` | `setMaterial`, for colors, outlines and more | 1 KB |
| `nodes` | `poseNodes` and `turnNode`, for a skeleton that the page moves, `nodePosition`, `nodeRotation` and the same at rest | 1 KB |
| `swing` | settings for hair and clothes, `setObstacles`, `holdStrand` and `push` | 2 KB |
| `shaders` | `createShader` and `setShader`, for [shaders of your own](SHADERS.md) | 20 KB |
| `share` | `frameApart`, and the adapter in [THREE.md](THREE.md), which only pages that import it load | 3 KB |
| `unpack` | avatars packed with Draco, meshopt or KTX2. Pages fetch what unpacks them, 140 KB for meshes and 87 KB for images, only when they load such a file | 1 KB |
| `webgl` | the folder `webgl`, for browsers without WebGPU | nothing for the others |
| `layers` | `setLayers`, for your own drawing in the same picture | 1 KB |

The page that takes dropped files is only in `demo/`, and is not part of the library.

`dist/THIRD-PARTY-NOTICES.md` has the licenses of everything in the build. Publish it together with the other files. The
build stops if a library has a license that is not known to fit.

## Good to know

- It draws with WebGPU. Browsers without it, or where it does not start, get another file, which draws with WebGL 2.
  The others never download it. Browsers that have WebGPU but no graphics card for it begin with the usual file and stop
  that download, because waiting for their answer would delay everyone else. `viewer.graphics` tells which one it is. If a
  browser can do neither, `createViewer` fails, so show a message.
- With WebGL 2 the picture is nearly the same. Cut-out parts of props have harder edges, and avatars far from the others
  miss the shadows of furniture. `setLayers` fails, and web workers prepare the images, so avatars appear later. The
  browser compiles the shaders while an avatar loads, if it has `KHR_parallel_shader_compile`. Still, the page pauses
  for a moment when the first avatar appears, 0.17 seconds in a test on a first visit. In a test at high quality, Edge
  held on to about 270 MB more of shared graphics memory than with WebGPU, but no more at medium.
  `createViewer(canvas, { graphics: "webgl" })` shows how a page looks there.
- **Tested** in Chrome and Edge on Windows 11 with one graphics card, an NVIDIA GeForce RTX 2080, and last in Edge, just
  before 0.2.0 came out. That time also with shaders of its own, packed avatars, FBX animations, lip sync, and three.js
  with room light and shadows. On this card, WebGL 2 was tried by asking for it and by leaving WebGPU out. Without a
  graphics card, on Linux: in Chrome 159 and Firefox 162 with WebGPU and WebGL 2, and in WebKitGTK 2.52 with WebGL 2, as
  it has no WebGPU. That one shares its engine with Safari, but it is not Safari.
- **If the face of an avatar has blotches**, its images may be KTX2 files of low quality. The packer decides that: UASTC
  keeps more than ETC1S, in larger files.
- **Tried for a few minutes** on one iPhone, in Safari 27 and in the web view of an app, with WebGPU and an avatar of 11
  MB: no errors, and 53 to 60 pictures a second at low and medium quality, after a slower start of 29 to 50 in the first
  seconds.
- **Not tested:** on iPhones, WebGL 2, the adapter for three.js, large avatars, battery use, and coming back to a page
  after a longer time in the background. Nothing on macOS, Android phones and tablets, and with AMD, Intel and all other
  graphics cards.
- It needs at least Chrome or Edge 94, Firefox 105 or Safari 16.4, also on iOS: older ones lack the fast calculations in
  WebAssembly (SIMD) or `OffscreenCanvas`. According to their makers, these draw with WebGPU: Chrome and Edge 113 on
  Windows and macOS, Chrome 121 on most phones with Android 12, Safari 26, and Firefox 141 on Windows and 147 on macOS.
  All others get WebGL 2.
- **On phones**, use `quality: "low"`. The canvas gets at most 2 pixels in the width of a CSS pixel, or what you set as
  `maxPixelRatio`. iPhones close pages that use much memory, without an error, so prefer avatars with images of 2048
  pixels or less.
- Serve the files with gzip or Brotli. The core shrinks to a third.
- The browser reads the images and the graphics card compresses them. On phones, web workers do it, so that the page
  keeps moving. Pages that forbid workers still load avatars, but stutter meanwhile on phones. The policy of a page
  has to allow `'wasm-unsafe-eval'`.
- Compressing on the graphics card shows a large avatar one to two seconds sooner. In a test with one of 52 MB, Edge then
  held on to about 30 MB more of graphics memory at medium quality, and 14 MB at high. If that memory matters more to
  you, use `createViewer(canvas, { images: "workers" })`.
- Errors have a `code` that a page can react to: `no-gpu`, `not-found`, `bad-file`, `out-of-memory` and `gpu-lost`.
- `viewer.free()` gives the memory of the graphics card back within a moment. Call it when the canvas leaves the page. With
  WebGL 2 the canvas gets empty and is drawn for 24 more frames, because browsers let go of the memory only then. If it
  has left the page already, an empty canvas of one pixel is on the page for that time. In a test in Edge, about 15 to
  40 MB stayed.
- With WebGPU, Edge on Windows kept about 0.7 MB of graphics memory for each avatar that was loaded, also after `free()`, in
  a test with 60 loads. The browser seems to keep it for images. A page that changes avatars hundreds of times can reload
  now and then, which should give it back, but that was not measured.
- Browsers take the graphics card away at times, such as when its driver is updated or a phone runs out of memory. The
  viewer then loads all files again by itself, and avatars go on where they were. On computers, that also happens once
  while the page is in a background tab. On phones and tablets it waits until people see the page again, because these
  take the graphics card away to save memory. So keep files reachable at their addresses, or give their content to
  `load`, which remembers it. A viewer that is not drawn comes back too, after those that are, so a hidden avatar is
  ready when you show it. `viewer.on("lost", ...)`, `"restored"` and `"gaveUp"` tell the page. In a test with Firefox
  162 on Linux, the browser itself then stopped showing the page's pictures even after a reload, also with a page that
  does not use this library.

## License

Like all of oxivrm: [Apache 2.0](https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-APACHE) or [MIT](https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-MIT), at your option. `dist/THIRD-PARTY-NOTICES.md` lists the licenses of everything that
is built in: publish it with your page. Avatars have licenses of their own.

[oxivrm]: https://github.com/deanco-oy/oxivrm/blob/main/README.md
[oxivrm-wgpu]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-wgpu/README.md
[beginner guide]: https://github.com/deanco-oy/oxivrm/blob/main/guides/getting-started.md
[examples]: https://github.com/deanco-oy/oxivrm/tree/main/crates/oxivrm-web/examples
[guide for moving]: https://github.com/deanco-oy/oxivrm/blob/main/guides/from-three-vrm.md
