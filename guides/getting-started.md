# A first avatar on a web page

This guide starts with an empty folder and ends with an avatar that looks at the visitor, smiles, dances and talks. You
need to know a little JavaScript, and nothing about 3D.

For apps in Rust, start with the [main readme] instead.

## 1. What you need

- **An avatar**: a `.vrm` file, of VRM 1.0 or 0.x. You can make one with an avatar editor, or take one of the [samples of
  the format]. Avatars have a license of their own, so look at it before you publish a page with one.
- **oxivrm for the web**: `npm install oxivrm`. If npm does not have it yet, [build it] and use the folder `dist`: in the
  code below, write `./dist/index.js` in place of `oxivrm`.
- **A web server**, also on your own computer, because browsers do not let pages from the disk load modules. With a
  bundler, you have one. Without, `npx serve` or `python3 -m http.server` will do.

## 2. The page

The avatar is drawn into a canvas, as large as the page shows it:

```html
<!doctype html>
<meta charset="utf-8">
<style>
  html, body { height: 100%; margin: 0; }
  canvas { display: block; width: 100%; height: 100%; }
</style>
<canvas></canvas>
<script type="module" src="main.js"></script>
```

## 3. Show the avatar

This is `main.js`:

```js
import { createViewer } from "oxivrm";

const canvas = document.querySelector("canvas");
const viewer = await createViewer(canvas);
viewer.setLighting("studio");                  // or day, sunset, night, candle, neon
viewer.setBackground("#565b69", "#8d92a0");    // from top to bottom. Without colors, the page shows through

const avatar = await viewer.load("avatar.vrm");

viewer.run(canvas, () => {
  const middle = avatar.height / 2;
  viewer.setCamera(0, middle, 4,  0, middle, 0);
});
```

The avatar shows sooner if the browser fetches it while the graphics card starts: write
`const file = fetch("avatar.vrm")` before `createViewer`, and then `await viewer.load(file)`.

`run` draws the canvas again and again, and calls your function before each picture. `setCamera` takes two points: where
the camera is, and what it looks at.

Points are in meters. +Y is up, and the avatar stands at 0, 0, 0 and faces +Z, toward the camera. That is the same for
all avatars, also for those of VRM 0.x.

You should now see the avatar with its arms stretched out. This is the T-pose, in which every avatar starts.

## 4. Bring it to life

Add this after `load`:

```js
avatar.setAlive(true);                         // breathing, blinking and small glances
avatar.setExpression("happy", 0.6, 0.5);       // to 60%, within half a second
```

Every avatar can have `happy`, `angry`, `sad`, `relaxed`, `surprised` and `neutral`, and many have more.
`avatar.expressions` lists them all. `releaseExpression("happy", 0.5)` gives the face back to animations.

To make it look at something, tell it where that is. In the function of `run`:

```js
avatar.lookAt(0, middle, 4);                   // into the camera
```

The eyes go first, and the head follows. `avatar.lookFreely()` ends it.

## 5. Animations

Animations for avatars come as `.vrma` files. FBX, BVH, glTF and VMD files work too.

```js
import { createViewer, loadMotion } from "oxivrm";

const idle = await loadMotion("idle.vrma");
const wave = await loadMotion("wave.vrma");

avatar.play(idle);                             // again and again
avatar.play(wave, { layer: 1, repeat: "once", parts: ["rightArm"] }); // on top, with one arm only
```

An animation moves over softly from what the avatar did before. One on a higher layer goes on top of those below.

Without a file, pose the bones yourself:

```js
const down = (70 * Math.PI) / 180 / 2;         // half of the angle, as quaternions want it
avatar.setBone("leftUpperArm", 0, 0, -Math.sin(down), Math.cos(down));
avatar.setBone("rightUpperArm", 0, 0, Math.sin(down), Math.cos(down));
```

The names are those of VRM 1.0, and the rotations start from the T-pose. They mean the same for every avatar. `Motion`
makes whole animations this way, as in [this example](../crates/oxivrm-web/examples/animation.html).

## 6. Let it talk

```js
import { createViewer, loadSpeech } from "oxivrm";

const player = new Audio("hello.mp3");
const speech = await loadSpeech("hello.mp3");
button.onclick = () => player.play();          // browsers only play sound after a click

viewer.run(canvas, () => {
  if (!player.paused) avatar.speakAlong(speech, player.currentTime);
  // and the camera, as before
});
```

For a voice that comes in live, such as a microphone or a call, there is `avatar.listen(audioNode)`. Both work on the
visitor's computer, and send nothing anywhere.

## 7. When something goes wrong

What fails to load throws an error with a `code`:

```js
try {
  await viewer.load(file);
} catch (error) {
  if (error.code === "not-found") show("There is no such file.");
  else if (error.code === "bad-file") show("This is not an avatar that can be read.");
  else throw error;
}
```

`createViewer` fails with `no-gpu` if the browser has neither WebGPU nor WebGL 2.

Some usual problems:

| What you see | Why |
| --- | --- |
| Nothing at all | The canvas has no size. Give it one with CSS. |
| `not-found`, but the file is there | Its server does not let other sites load it. Put the file on your own, or allow it with CORS. |
| The avatar stretches its arms out | It has no animation yet: `play` one, or use `setBone`. |
| Errors about `wasm` | The bundler did not take along `oxivrm_core_bg.wasm`, or the page's policy lacks `'wasm-unsafe-eval'`. |

## 8. Tidy up

JavaScript does not free the memory of the graphics card in time, so do it yourself:

```js
viewer.remove(avatar);                         // stops showing it
avatar.free();                                 // and frees its memory
viewer.free();                                 // when the canvas leaves the page: everything
```

## Go on

- [The examples](../crates/oxivrm-web/examples): complete pages to copy from.
- [Everything it can do on the web](../crates/oxivrm-web/README.md): rooms and things to hold, clicks on the avatar,
  recording, light of your own, first person.
- [Moving here](from-three-vrm.md), if a page of yours shows avatars already.

[main readme]: ../README.md
[build it]: ../crates/oxivrm-web/README.md#build-it
[samples of the format]: https://github.com/vrm-c/vrm-specification/tree/master/samples
