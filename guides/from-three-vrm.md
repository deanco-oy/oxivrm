# Moving from three-vrm

For pages that show avatars with three.js and [`@pixiv/three-vrm`][three-vrm], and want to try oxivrm. The calls on the
left are those of three-vrm 3.7.0 and three-vrm-animation 3.7.0, read in their source in December 2026.

oxivrm is an independent project, not connected to three.js, three-vrm or their makers, or to the VRM Consortium.

## Should you?

three-vrm is part of a three.js scene: its avatars are ordinary objects there. oxivrm draws by itself, with WebGPU, or
with WebGL 2 where that is missing. An optional part, `oxivrm/three`, puts its avatars
[into a three.js scene](../crates/oxivrm-web/THREE.md), so the rest of your page can stay as it is.

Stay with three-vrm if you

- need WebXR, or shadows of other objects on avatars, with a `WebGPURenderer`. With a `WebGLRenderer`, avatars show in
  [headsets](../crates/oxivrm-web/THREE.md#vr), and `avatars.receiveShadow = true` switches those shadows on,
- need the smallest download: oxivrm takes 660 KB with Brotli, or 420 KB with only the basics, or
- depend on it in Safari or on phones today. oxivrm was [only tried for a few minutes on one iPhone](../README.md#where-it-was-tried)
  so far, and not on Android.

What to expect was measured in one app so far, with WebGL 2 on a desktop PC with an NVIDIA GeForce RTX 2080: with oxivrm
it used a little more than half the memory, less than half the graphics memory, and about the same processor time. The
graphics card needed about the same power while the avatar stood still, and in some runs a few watts **more** while it
talked. That is one avatar on one graphics card, so other pages and devices may differ. Measure yours.

## The same avatar in both

With three-vrm:

```js
const loader = new GLTFLoader();
loader.register((parser) => new VRMLoaderPlugin(parser));
const gltf = await loader.loadAsync("avatar.vrm");
const vrm = gltf.userData.vrm;
VRMUtils.removeUnnecessaryVertices(gltf.scene);
VRMUtils.combineSkeletons(gltf.scene);
VRMUtils.combineMorphs(vrm);
VRMUtils.rotateVRM0(vrm);
scene.add(vrm.scene);

function animate() {
  requestAnimationFrame(animate);
  timer.update();
  vrm.update(timer.getDelta());
  renderer.render(scene, camera);
}
animate();
```

With oxivrm:

```js
const viewer = await createViewer(canvas);
const avatar = await viewer.load("avatar.vrm");
viewer.setCamera(0, 1, 5, 0, 1, 0, 30);
viewer.run(canvas);
```

If your page has a loop of its own, call `viewer.frame(seconds)` in it in place of `run`.

With oxivrm in the scene you have:

```js
const avatars = await createAvatars(renderer);           // from "oxivrm/three"
scene.add(avatars);
const avatar = await avatars.load("avatar.vrm");

function animate() {
  requestAnimationFrame(animate);
  timer.update();
  avatars.update(timer.getDelta(), camera);
  renderer.render(scene, camera);
}
animate();
```

`avatar.scene` is a `THREE.Group`, which moves and turns the avatar. Camera and lights come from your scene.
The calls on avatars below are the same in both. If your page only has a `WebGLRenderer`, `oxivrm/webgl/three` leaves the
files for WebGPU out of it.

## Call by call

### Loading and drawing

| three-vrm | oxivrm |
| --- | --- |
| `GLTFLoader` with `VRMLoaderPlugin` | `viewer.load(source, { progress, signal })` |
| `gltf.userData.vrm` | what `load` returns |
| `scene.add(vrm.scene)` | done by `load` |
| `scene.remove(vrm.scene)`, `VRMUtils.deepDispose(vrm.scene)` | `viewer.remove(avatar)`, `avatar.free()` |
| `vrm.update(delta)`, `renderer.render(scene, camera)` | `viewer.run(canvas, beforeFrame)` or `viewer.frame(seconds)` |
| `VRMUtils.removeUnnecessaryVertices`, `combineSkeletons`, `combineMorphs`, `removeUnnecessaryJoints` | nothing to call |
| `VRMUtils.rotateVRM0(vrm)` | nothing to call: all avatars face +Z |
| `vrm.scene.position`, `rotation.y`, `scale` | `avatar.place(x, y, z, turn, scale)` |
| `vrm.meta.metaVersion`, `"0"` or `"1"` | `avatar.vrmVersion`, `"0.x"` or `"1.0"` |
| `vrm.meta` | `avatar.name`, `avatar.authors`, and `JSON.parse(avatar.metaJson)` as the file has it |
| `DirectionalLight`, `AmbientLight` | `viewer.setLighting(...)`: a mood, or lights of your own |
| `PerspectiveCamera` | `viewer.setCamera(x, y, z, toX, toY, toZ, fov)`, or `frameAvatar` from `oxivrm/camera` |
| `OrbitControls` | `orbit(viewer)` from `oxivrm/camera` |
| `vrm.materials`, `material.color`, `shadeColorFactor`, `outlineWidthFactor` | `avatar.setMaterial({ color, shadeColor, outlineWidth }, which)`, by a name or place in `avatar.materialNames` |
| a `ShaderMaterial` or a material of your own on an avatar | `avatar.setShader(await viewer.createShader(code), which)`, with [code in WGSL](../crates/oxivrm-web/SHADERS.md) that keeps the movement, shadows and outlines |
| `gltf.scene.userData`, from the `extras` in the file | `avatar.extras` |

### Bones

| three-vrm | oxivrm |
| --- | --- |
| `vrm.humanoid.getNormalizedBoneNode(name).quaternion.set(x, y, z, w)` | `avatar.setBone(name, x, y, z, w)` |
| the same, after `mixer.update` | `avatar.adjustBone(name, x, y, z, w)` in `afterAnimations` of `run` |
| `getNormalizedBoneNode(name).quaternion` | `avatar.boneRotation(name)` |
| `getRawBoneNode(name).getWorldPosition(...)` | `avatar.bonePosition(name)` |
| `getNormalizedBoneNode(name).getWorldQuaternion(...)` | `avatar.worldRotation(name)` |
| both for many bones, in every frame | `avatar.readBones(numbers)`, in the order of `avatar.bones` |
| `getRawBoneNode("leftHand").add(mug)` | `avatar.boneObject("leftHand").add(mug)`, with `oxivrm/three` |
| `vrm.scene.getObjectByName("tail").getWorldPosition(...)`, `.parent` | `avatar.nodePosition("tail")`, `avatar.nodeParents` |
| `vrm.scene.getObjectByName("tail").getWorldQuaternion(...)` | `avatar.nodeRotation("tail")` |
| both, read right after loading for the T-pose | `avatar.nodeRestPosition("tail")`, `avatar.nodeRestRotation("tail")` |
| `getNormalizedBoneNode("hips").position` | `avatar.adjustHips(x, y, z)`, which moves them from where they are |
| `vrm.humanoid.setNormalizedPose(pose)` | `avatar.setBone` for each bone |
| `vrm.humanoid.autoUpdateHumanBones = false`, then moving the raw bones | `avatar.poseNodes(values)` for the whole skeleton |
| `vrm.scene.getObjectByName("tail").quaternion` | `avatar.turnNode("tail", x, y, z, w)`, from how the file has it |

Things on a bone turn with the axes of the normalized bones in `boneObject`, which are the same on every avatar. A
mug that was on a raw bone has to be turned once, from the axes that the file gave the bone:

```js
const rest = new THREE.Quaternion(...avatar.nodeRestRotation("leftHand"));
mug.position.applyQuaternion(rest);
mug.quaternion.premultiply(rest);
avatar.boneObject("leftHand").add(mug);
```

Don't take `nodeRotation` right after loading for this. In three-vrm an avatar stands in its T-pose until something moves
it, but here it loads with hanging arms, so what you attach would float next to the hand.

`poseNodes` moves the hair too, and oxivrm lets it swing on top of that. If your page still computes hair and clothes
itself, turn that off with `avatar.setSwing({ weight: 0 })`, or they swing twice. It is better to leave them to oxivrm:
[what your page changes there](#hair-and-clothes) has a call here too.

Names and rotations are those of the normalized bones, so numbers can be kept. The exception are avatars of VRM 0.x: in
three-vrm they face −Z, so many pages turn the x and z of their rotations around for them. Leave that out.

### Expressions

| three-vrm | oxivrm |
| --- | --- |
| `vrm.expressionManager.setValue("happy", 0.7)` | `avatar.setExpression("happy", 0.7)`, or with seconds to get there |
| `vrm.expressionManager.getValue("happy")` | `avatar.getExpression("happy")`, which includes animations and blinking |
| `expression.outputWeight` | `avatar.shownExpression("happy")`, after other expressions took some away |
| `expression.overrideBlink`, `overrideMouth`, `overrideLookAt` | `avatar.getOverride("happy", "blink")`, `avatar.setOverride("happy", "blink", 0.3)` |
| `vrm.expressionManager.resetValues()` | `avatar.releaseExpression(name)` for each |
| `vrm.expressionManager.expressions` | `avatar.expressions`, the names |
| `new VRMExpression(name)`, `registerExpression(...)` | `avatar.addExpression(name, { smile: 1 })` |
| `mesh.morphTargetInfluences[i] = 0.4` | `avatar.setMorph("smile", 0.4)` |
| timers that blink | `avatar.setAlive(true)` |

### Gaze

| three-vrm | oxivrm |
| --- | --- |
| `vrm.lookAt.target = object` | `avatar.lookAt(x, y, z)` in every frame |
| `vrm.lookAt.yaw`, `vrm.lookAt.pitch` | `avatar.lookToward(left, down)`, in degrees too |
| `vrm.lookAt.target = null` | `avatar.lookFreely()` |

In three-vrm only the eyes move. Here the head follows them. `avatar.setFollow(false)` leaves it still.

### Animations

| three-vrm | oxivrm |
| --- | --- |
| `VRMAnimationLoaderPlugin`, `gltf.userData.vrmAnimations[0]` | `await loadMotion("dance.vrma")` |
| `createVRMAnimationClip(vrmAnimation, vrm)` | nothing: a motion fits every avatar |
| `new AnimationMixer(vrm.scene).clipAction(clip).play()` | `avatar.play(motion)` |
| `VRMLookAtQuaternionProxy` | nothing |
| `action.crossFadeTo(next, 0.4)` | `avatar.play(next, { fade: 0.4 })` |
| `action.setLoop(LoopOnce)` | `{ repeat: "once" }`, or `"hold"` for `clampWhenFinished` |
| `action.timeScale`, `action.time` | `avatar.setSpeed(speed, layer)`, `avatar.seek(seconds, layer)` |
| `mixer.addEventListener("finished", ...)` | `avatar.events` after a frame |
| `clip.tracks`, to see what it moves | `motion.bones`, `motion.expressions` |
| `AnimationUtils.subclip(...)` | `motion.cut(start, end)`, in seconds |
| code of your own that keeps a walk in place | `motion.inPlace()` |
| `mixer.setTime(seconds)`, `mixer.update(0)` | `avatar.setSpeed(0, layer)`, `avatar.seek(seconds, layer)`, and `viewer.animate(0)` to read the pose before the picture |
| code of your own that reads FBX for avatars | `loadMotion("walk.fbx")` |

### Hair and clothes

| three-vrm | oxivrm |
| --- | --- |
| `vrm.springBoneManager.joints` | `avatar.swingingBones`, the names |
| `joint.settings.stiffness`, `gravityPower`, `gravityDir`, `dragForce`, `hitRadius` | `avatar.setSwing({ stiffness, gravity, gravityDirection, drag, radius }, which)`, by name, by place in `swingingBones`, or `"head"` for all hair |
| `vrm.springBoneManager.reset()` | nothing to call after loading or `place`, or `avatar.settleSwing()` to let everything hang still at once |
| `new VRMSpringBoneCollider(...)`, added to `joint.colliderGroups` | `avatar.setObstacles([{ point, normal }])`, or balls and capsules, for all of them, in the world |
| code of your own that keeps hair calm while the avatar walks | `avatar.setSwingMotion({ travel: 0.25 })` |
| `gravityDir` changed for wind | `avatar.setWind(x, y, z)` |
| `VRMSpringBoneLoaderPlugin` with `jointHelperRoot` | `avatar.showPhysics(true)` |

### First person

| three-vrm | oxivrm |
| --- | --- |
| `vrm.firstPerson.setup()`, `camera.layers.enable(vrm.firstPerson.firstPersonOnlyLayer)`, … | `viewer.setFirstPerson(avatar)` |

## What looks different

- **Light.** oxivrm adds light and rims in the colors of the scene, soft shadows, and outlines without gaps. To start
  with the look you know, call `viewer.setStyle({ from: "web" })`: then the same light values give the same brightness.
  `{ from: "plain" }` leaves the additions out, with light values where 1 is white.
- **Hair and clothes** keep their length and swing alike at any frame rate, so they can move a little differently.
- **Avatars of VRM 0.x** show the colors of expressions as their makers saw them.

If an avatar looks wrong here and right there, please [report it], with the file if its license allows.

[three-vrm]: https://github.com/pixiv/three-vrm
[report it]: https://github.com/deanco-oy/oxivrm/issues
