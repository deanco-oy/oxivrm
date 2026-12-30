# Avatars in a three.js scene

`oxivrm/three` puts avatars into a scene of [three.js], next to everything else in it. It is an optional part of
[oxivrm for web pages](README.md): pages that don't import it download nothing for it, and need no three.js.
It is not an official three.js project.

```js
import * as THREE from "three";
import { createAvatars } from "oxivrm/three";            // or dist/three.js
import { loadMotion } from "oxivrm";

const renderer = new THREE.WebGLRenderer({ antialias: true });   // or a WebGPURenderer
const file = fetch("avatar.vrm");                          // arrives while the graphics card starts
const avatars = await createAvatars(renderer, { quality: "medium" });
scene.add(avatars);

const avatar = await avatars.load(file, { touch: true }); // or an address, File, Blob or ArrayBuffer
avatar.scene.position.set(1, 0, 0);                       // a THREE.Group: move, turn and scale it
avatar.setAlive(true);
avatar.play(await loadMotion("dance.vrma"));              // everything in the readme of oxivrm works

renderer.setAnimationLoop(() => {
  timer.update();                                         // a THREE.Timer
  avatars.update(timer.getDelta(), camera);               // right before render
  renderer.render(scene, camera);
});

raycaster.setFromCamera(pointer, camera);
avatars.pick(raycaster)?.bone;                            // "head"

avatar.boneObject("leftHand").add(mug);                   // your own objects in a hand or on a head

avatars.receiveShadow = true;                             // objects with castShadow shade the avatars

avatars.remove(avatar);
avatars.dispose();                                        // all of them; the renderer goes on
```

Without a tool that finds packages, the page needs an [import map] with `three`, and with `three/webgpu` and `three/tsl`
for a `WebGPURenderer`.

## How it works

oxivrm draws with the graphics connection of three.js: with the WebGPU device of a `WebGPURenderer`, or in the WebGL 2
context of a `WebGLRenderer`. Its picture and its depth are textures on the same graphics card, and three.js reads them
there. **No picture goes through the page**, and only the part of the picture that the avatars cover is drawn at all. A rectangle in the
scene shows that part, pixel by pixel at the depth of the avatars. So things in front hide them, they hide things behind
them, and glass, fog, tone mapping and effects after the scene treat them like other objects.

A page downloads only what its renderer needs: 660 KB with a `WebGPURenderer`, and 1.2 MB with a `WebGLRenderer` or
where there is no WebGPU. If yours only has a `WebGLRenderer`, import `oxivrm/webgl/three` instead: then the files for
WebGPU, and `three/webgpu`, don't end up on your server either.

| From the scene | |
| --- | --- |
| Camera | perspective or orthographic, also with `setViewOffset` or another lens shift, logarithmic and reversed depth |
| `DirectionalLight` | the brightest is the main light. Avatars shade themselves, and the scene if its `castShadow` is on. Objects shade avatars after `avatars.receiveShadow = true` |
| `AmbientLight`, `HemisphereLight` | yes, as if a hemisphere light always came from straight above |
| `PointLight`, `SpotLight`, further directional lights | the four that are strongest at the avatars, without shadows in the scene |
| Fog | yes |
| `scene.environment` | yes, with its intensity and rotation: reflections and light on parts without MToon. Cel-shaded parts only get light from it where the scene has no other, see [Limits](#limits) |
| `RectAreaLight`, `LightProbe` | no |

Avatars look like with other viewers for three.js: without a rim light, film colors or shadows of hair on the face.
`avatars.viewer.setStyle` changes that. `avatars.viewer.createShader` makes [shaders of your own](SHADERS.md) for them.

## VR

Avatars also show in headsets, through the WebXR of three.js. The loop above stays as it is:

```js
import { VRButton } from "three/addons/webxr/VRButton.js";

renderer.xr.enabled = true;
document.body.append(VRButton.createButton(renderer));    // asks for the headset
avatar.lookAt(...camera.getWorldPosition(eyes));          // in the loop: into the eyes of the person
```

In a headset, `update` draws the avatars once for each eye, in the size that the headset asks for. Animations, hair and
shadows are only worked out once, but colors and depth take graphics memory for both eyes. To move the person through the
scene, put the camera and the controllers into a group and move that.
[examples/vr.html](examples/vr.html) is a complete page with walking and patting.

- The page needs `https://`, or `http://localhost`. The browser of a headset only opens the first.
- With a `WebGPURenderer`, set the animation loop before the session starts. Browsers rarely offer WebGPU in headsets
  yet. With `forceWebGL: true`, it draws there as a `WebGLRenderer` does. Its option `multiview` doesn't work with
  avatars: `update` then throws an error in a headset.
- Set `camera.near` to 0.05 or so, or avatars are cut open when people come close.
- On a headset without a computer, begin with `{ quality: "low" }`, and with `renderer.xr.setFramebufferScaleFactor(0.8)`
  if it is too slow.
- Tested with simulated headsets, for both renderers, with WebGPU and without: each eye gets the same picture as a
  camera at its place. **Not tried in a real one yet**, so there are no numbers for its speed.

## Limits

- Objects of three.js cast shadows on avatars only in the main light, and only after `avatars.receiveShadow = true`. Without it, nothing is made or drawn for them. With it, three.js draws the objects
  around the avatars once more per picture, into a map of 1024 x 1024 pixels that takes 5 MB. In a small scene on a
  desktop PC with a `WebGLRenderer`, that took about 0.2 ms more of the page's time per picture, and no measurable time of the graphics card.
  It grows with the number of objects. Things in a hand are there one picture later.
- These shadows turn an avatar's own shade colors on, so they are faint where those are close to the lit ones, as in
  three.js itself. `avatars.viewer.setStyle({ bodyShadow: true })` makes them clearer.
- An environment map reaches the avatars a few pictures after the scene, because three.js draws it once into a small
  panorama that the page then reads. That can hold the page up for a moment, about 0.2 seconds on a slow computer
  without a graphics card. A map that changes all the time is read once per second. Its intensity and a turn around the
  vertical axis cost nothing. `avatars.receiveEnvironment = false` leaves it out, for example to use
  `avatars.viewer.setReflections` instead.
- Other viewers for three.js don't light cel-shaded parts with environment maps, and neither does oxivrm in a scene with
  other lights. `avatars.environmentOnToon = true` or `false` decides it yourself.
- Shadows need medium or high quality. They are drawn anew once an avatar has moved by a pixel or two, not in every
  picture. With `avatars.receiveShadow` or props, they are.
- With `setStyle({ webMixing: true })`, avatars take half as much memory for their colors as long as nothing brighter
  than white is needed. That holds for a `WebGLRenderer` that draws straight to the screen, with `NoToneMapping` or
  `ACESFilmicToneMapping`. `avatars.clamped` tells whether it is so. If your page has an `EffectComposer` with
  `HalfFloatType`, which is its default, set `avatars.clamps = false` right after `createAvatars`. Otherwise the first
  picture finds out, and the next one takes longer.
- `avatars.update` takes one camera. Draw with a second one after another `update(0, other)`. The eyes in a headset are
  the exception, see [VR](#vr).
- `update` draws in the size of the current render target, or of the canvas without one. Set the target first if it has
  another size.
- Avatars turn only around their vertical axis, and scale evenly.
- Avatars that overlap other see-through things are sorted as one thing, by the middle of all avatars.
- Things that avatars hold with `cup.hold` are drawn, but have no depth of their own and cast no shadows in the scene, and
  oxivrm then draws the whole picture. Add an object of three.js to `avatar.boneObject("rightHand")` instead.
- A page uses either WebGPU or WebGL for all of oxivrm. The first call decides, so call `createAvatars` before `loadMotion`.
- When the browser takes the graphics card away, avatars come back together with a `WebGLRenderer`, also those that you
  don't call `update` for. `avatars.viewer.on("restored", ...)` tells when they are ready. A `WebGPURenderer` does not
  recover by itself. Make a new one, and new avatars for it.
- Freeing everything in the first milliseconds after `load` began can rarely leave the WebGL error INVALID_VALUE, probably
  because a program was still compiling. The picture stays right.

## Versions of three.js

| | Tested with | Fails with |
| --- | --- | --- |
| `WebGLRenderer` | 0.180, 0.183, 0.187, 0.188 | |
| `WebGPURenderer` | 0.187, 0.188 | 0.186 and older |

Most of it uses what the documentation of three.js describes: `ExternalTexture`, `resetState`, `initTexture`, node
materials and `customDepthMaterial`. These parts are not documented, and may change in any version:

- `renderer.backend.device` and `renderer.backend.gl`, the graphics connection of a `WebGPURenderer`
- `renderer.backend.state.currentDrawbuffers`, kept over `resetState` where there is no WebGPU
- `renderer.state.buffers.depth`, to switch a reversed depth buffer on again after `resetState`
- `isDepthTexture` on an `ExternalTexture`
- for VR: `renderer.xr.updateCamera` before `render`, the `viewport` of the cameras in `renderer.xr.getCamera()`, and
  `isXRRenderTarget`
- `renderer.getRenderTarget()` within `onBeforeRender`, to see whether the picture can show more than usual colors
- for `avatars.receiveShadow`: `renderer.shadowMap.render` within `Scene.onAfterRender`, `isPointLightShadow` against the
  blur of a `VSMShadowMap`, `Camera._reversedDepth`, and the WebGL texture in `renderer.properties`. With a
  `WebGPURenderer`, `ShadowNode.updateShadow` and the texture in `renderer.backend`
- for VR with a `WebGPURenderer`: layers 1 and 2 as those of the eyes, and `renderer.xr.useMultiview`

`node tests/three.mjs` tries everything above with the installed version, and `THREE=folder` with another one.

## Other libraries

`createViewer(undefined, { share: { device } })`, or `{ share: { context, restore } }` with WebGL, gives a viewer without a
canvas. Its `frameApart` returns the textures. `js/three.js` shows how to use them, and `dist/index.d.ts` describes them.

[import map]: https://developer.mozilla.org/docs/Web/HTML/Reference/Elements/script/type/importmap
[three.js]: https://threejs.org
