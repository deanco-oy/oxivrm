// Uses dist/three.js in real scenes of three.js in Chrome, with WebGLRenderer, with WebGPURenderer, and
// with WebGPURenderer where there is no WebGPU. `node tests/three.mjs [--pictures folder] [webgl webgpu fallback]`.
// "only" is WebGLRenderer again, with the part of dist/ for pages that never want WebGPU.
// THREE is the folder of another version of three.js.
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const here = dirname(fileURLToPath(import.meta.url));
const at = process.argv.indexOf("--pictures");
const pictures = at < 0 ? undefined : process.argv[at + 1];
if (pictures) mkdirSync(pictures, { recursive: true });
const all = ["webgl", "webgpu", "fallback", "only"];
const asked = all.filter((kind) => process.argv.includes(kind));

const samples = join(here, "../../../avatars");
const imports = { three: "/three/three.module.js", "three/webgpu": "/three/three.webgpu.js", "three/tsl": "/three/three.tsl.js" };
const page = `<!doctype html><link rel="icon" href="data:,"><script type="importmap">${JSON.stringify({ imports })}</script>`;
const folders = { dist: join(here, "../dist"), three: join(process.env.THREE ?? join(here, "../node_modules/three"), "build"), avatars: samples };
const kinds = { js: "text/javascript", wasm: "application/wasm" };

const args = ["--enable-unsafe-webgpu", "--use-webgpu-adapter=swiftshader", "--enable-features=Vulkan"];
args.push("--use-angle=swiftshader", "--use-vulkan=swiftshader");
const browser = await chromium.launch({ executablePath: process.env.CHROME ?? "/usr/bin/google-chrome", args });

/** What every test of a page can use. */
async function prepare([kind, folder]) {
  window.calls = {};
  const { prototype } = WebGL2RenderingContext;
  for (const [name, { value }] of Object.entries(Object.getOwnPropertyDescriptors(prototype))) {
    if (typeof value !== "function" || name === "constructor") continue;
    prototype[name] = function (...all) {
      calls[name] = (calls[name] ?? 0) + 1;
      return value.apply(this, all);
    };
  }
  const T = await import(kind === "webgl" ? "three" : "three/webgpu");
  const { createAvatars } = await import(`${folder}/three.js`);
  const [W, H] = [320, 240];
  const settings = { antialias: true };
  const renderer = kind === "webgl" ? new T.WebGLRenderer(settings) : new T.WebGPURenderer({ ...settings, forceWebGL: kind === "fallback" });
  renderer.setSize(W, H);
  renderer.shadowMap.enabled = true;
  document.body.append(renderer.domElement);
  const scene = new T.Scene();
  scene.background = new T.Color("#7788aa");
  const camera = new T.PerspectiveCamera(30, W / H, 0.1, 50);
  camera.position.set(0, 1, 5);
  camera.lookAt(0, 0.8, 0);
  const sun = new T.DirectionalLight("#fff", 2.5);
  sun.position.set(2, 3, 2);
  sun.castShadow = true;
  Object.assign(sun.shadow.camera, { left: -2, right: 2, top: 2, bottom: -2 });
  const sky = new T.HemisphereLight("#fff", "#ccc", 1);
  const box = (size, at, color) => {
    const mesh = new T.Mesh(new T.BoxGeometry(...size), new T.MeshStandardMaterial({ color }));
    mesh.position.set(...at);
    mesh.receiveShadow = true;
    scene.add(mesh);
    return mesh;
  };
  const floor = box([6, 0.1, 6], [0, -0.05, 0], "#886644");
  scene.add(sun, sky);
  if (renderer.init) await renderer.init();
  renderer.render(scene, camera);
  const avatars = await createAvatars(renderer, { quality: "medium" });
  scene.add(avatars);
  const small = new OffscreenCanvas(W, H).getContext("2d", { willReadFrequently: true });
  const look = (name, seconds = 0) => {
    avatars.update(seconds, camera);
    renderer.render(scene, camera);
    small.drawImage(renderer.domElement, 0, 0, W, H);
    if (name) (window.pictures ??= {})[name] = renderer.domElement.toDataURL("image/png");
    return small.getImageData(0, 0, W, H).data;
  };
  /** How many points of two pictures differ. */
  const changes = (a, b) => {
    let count = 0;
    for (let i = 0; i < a.length; i += 4) count += Math.max(...[0, 1, 2].map((c) => Math.abs(a[i + c] - b[i + c]))) > 12;
    return count;
  };
  /** The color where a point of the world is in a picture. */
  const colorAt = (picture, ...point) => {
    const { x, y } = new T.Vector3(...point).project(camera);
    const i = (Math.floor((0.5 - y / 2) * H) * W + Math.floor((x / 2 + 0.5) * W)) * 4;
    return [...picture.slice(i, i + 3)];
  };
  /** The columns and rows where two pictures differ first and last. */
  const bounds = (a, b) => {
    const found = [W, H, 0, 0];
    for (let i = 0; i < a.length; i += 4) {
      if (Math.max(...[0, 1, 2].map((c) => Math.abs(a[i + c] - b[i + c]))) <= 12) continue;
      const [x, y] = [(i / 4) % W, Math.floor(i / 4 / W)];
      [found[0], found[1], found[2], found[3]] = [Math.min(found[0], x), Math.min(found[1], y), Math.max(found[2], x), Math.max(found[3], y)];
    }
    return found;
  };
  /** Lets programs be linked only when a picture needs them, on every computer. What it returns ends that. */
  const linkAtOnce = () => {
    const gl = renderer.getContext?.() ?? renderer.backend.gl;
    gl.getExtension = (name) => (name === "KHR_parallel_shader_compile" ? null : prototype.getExtension.call(gl, name));
    return () => delete gl.getExtension;
  };
  Object.assign(window, { T, W, H, kind, folder, small, renderer, linkAtOnce, scene, camera, sun, sky, box, floor, avatars, look, changes, colorAt, bounds });
}

const near = (one, other, by) => assert.ok(one.every((value, i) => Math.abs(value - other[i]) <= by), `${one} is not ${other}`);

const tests = [
  ["shows an avatar with a shadow", async () => {
    window.empty = look();
    window.avatar = await avatars.load(fetch("/avatars/sample-a.vrm"), { touch: true });
    for (let i = 0; i < 3; i++) look(undefined, 1 / 60);
    const lit = look("avatar");
    sun.castShadow = false;
    const plain = look();
    sun.castShadow = true;
    window.usual = look();
    return { avatar: changes(empty, plain), shadow: changes(lit, plain), same: changes(lit, usual), graphics: avatars.viewer.graphics };
  }, ({ avatar, shadow, same, graphics }, kind) => {
    assert.ok(avatar > 3000 && shadow > 200 && same < 20);
    assert.equal(graphics, kind === "webgpu" ? "webgpu" : "webgl");
  }],
  // Each costs time in the page and in the browser. There were 1986 before `withoutRepeats` in index.js.
  ["asks WebGL for little per frame", () => {
    look(undefined, 1 / 60);
    calls = {};
    avatars.update(1 / 60, camera);
    const most = Object.entries(calls).sort((a, b) => b[1] - a[1]);
    return { calls: most.reduce((sum, [, count]) => sum + count, 0), most: most.slice(0, 5).map((one) => one.join(" ")) };
  }, ({ calls }, kind) => assert.ok(kind === "webgpu" ? calls === 0 : calls > 100 && calls < 900)],
  // One of the colors and one of the depth. Otherwise the core draws the avatars once more for the depth.
  ["copies the depth of the picture", () => {
    calls = {};
    avatars.update(0, camera);
    return { copies: calls.blitFramebuffer ?? 0 };
  }, ({ copies }, kind) => assert.equal(copies, kind === "webgpu" ? 0 : 2)],
  ["mixes see-through parts as three.js does, if asked", () => {
    const before = look();
    avatars.viewer.setStyle({ webMixing: true });
    const mixed = look("webMixing");
    avatars.viewer.setStyle({ webMixing: false });
    const again = look();
    // The chest is not see-through.
    const chest = (picture) => colorAt(picture, 0, 1.1, 0.1);
    return { mixed: chest(mixed), usual: chest(before), changed: changes(mixed, before), same: changes(again, before) };
  }, ({ mixed, usual, changed, same }) => {
    near(mixed, usual, 2);
    assert.ok(changed < 2000 && same < 20, `${changed} points changed, then ${same}`);
  }],
  ["draws materials with shaders of the page, whose shadows follow", async () => {
    const before = look();
    const code = `
      fn keep(spot: Spot) -> bool { return spot.place.y > settings.above; }
      fn paint(here: Here) -> vec4f { return vec4f(settings.tint, 1.0); }`;
    const shader = await avatars.viewer.createShader(code, { settings: { tint: "#20c040", above: -1 } });
    await avatars.viewer.prepareShader(shader, avatar);
    avatar.setShader(shader);
    const all = look("shader");
    // Nothing of it is left but its shadow, if that does not follow. A WebGPURenderer draws shadow maps once per frame
    // of the page.
    shader.set({ above: 9 });
    await new Promise(requestAnimationFrame);
    const none = look();
    avatar.setShader();
    await new Promise(requestAnimationFrame);
    shader.free();
    const again = look();
    return { chest: colorAt(all, 0, 1.1, 0.1), changed: changes(all, before), left: changes(none, empty), same: changes(again, before) };
  }, ({ chest, changed, left, same }) => {
    near(chest, [32, 192, 64], 3);
    assert.ok(changed > 2000 && left < 20 && same < 20);
  }],
  ["has smaller colors with webMixing until a picture needs more", () => {
    avatars.viewer.setStyle({ webMixing: true });
    const bytes = () => avatars.viewer.gpuBytes;
    const [small, less] = [look("small"), bytes()];
    // The same curve is in the core, so it stays small. Mixed after the curve, edges look a little different.
    renderer.toneMapping = T.ACESFilmicToneMapping;
    renderer.toneMappingExposure = 1.05;
    const [film, filmBytes] = [look("film"), bytes()];
    const wasClamped = avatars.clamped;
    const target = new T.WebGLRenderTarget(W, H, { type: T.HalfFloatType });
    const { clamped } = avatars;
    renderer.setRenderTarget(target);
    renderer.render(scene, camera);
    renderer.setRenderTarget(null);
    target.dispose();
    const largeFilm = look("largeFilm");
    renderer.toneMapping = T.NoToneMapping;
    renderer.toneMappingExposure = 1;
    const [large, more] = [look("large"), bytes()];
    avatars.viewer.setStyle({ webMixing: false });
    look();
    return { clamped, after: avatars.clamped, share: less / more, changed: changes(small, large),
      film: { clamped: wasClamped, same: filmBytes === less, changed: changes(film, largeFilm), curve: changes(film, small) } };
  }, ({ clamped, after, share, changed, film }, kind) => {
    const isSmall = kind === "webgl" || kind === "only";
    assert.equal(clamped, isSmall);
    assert.ok(film.clamped === isSmall && film.same && film.changed < 800 && film.curve > 3000, JSON.stringify(film));
    assert.ok(!after && (isSmall ? share < 0.9 : share === 1));
    // Only edges of what is brighter than white.
    assert.ok(changed < 100, `${changed} points changed`);
  }],
  ["hides behind things and hides them", () => {
    const front = box([0.6, 0.1, 0.1], [0, 1, 0.5], "#ff0000");
    const back = box([3, 0.1, 0.1], [0, 1.1, -0.5], "#0000ff");
    const seen = look("depth");
    const colors = { front: colorAt(seen, 0, 1, 0.55), body: colorAt(seen, 0, 1.1, -0.45), back: colorAt(seen, 1.2, 1.1, -0.45) };
    scene.remove(front, back);
    return colors;
  }, ({ front, body, back }) => {
    assert.ok(front[0] > 150 && front[1] < 60 && front[2] < 60);
    assert.ok(back[2] > 100 && back[0] < 60);
    assert.ok(Math.min(...body) > 60);
  }],
  ["follows its place, turned, larger and inside of something else", () => {
    const { scene: place } = avatar;
    const parent = new T.Group();
    avatars.add(parent);
    sun.castShadow = false;
    const none = (avatars.visible = false, look());
    avatars.visible = true;
    const before = bounds(look(), none);
    parent.position.x = -0.6;
    parent.add(place);
    place.position.set(0, 0, -1);
    place.rotation.y = Math.PI / 2;
    place.scale.setScalar(1.2);
    const after = bounds(look("moved"), none);
    const [, y, , w] = avatar.worldRotation("hips");
    const foot = new T.Vector3(-0.6, 0, -1).project(camera);
    avatars.add(place);
    place.position.set(0, 0, 0);
    place.rotation.y = 0;
    place.scale.setScalar(1);
    const again = bounds(look(), none);
    sun.castShadow = true;
    return { before, after, again, turned: 2 * Math.atan2(y, w), foot: [(foot.x / 2 + 0.5) * W, (0.5 - foot.y / 2) * H] };
  }, ({ before, after, again, turned, foot }) => {
    near(before, again, 2);
    near([turned], [Math.PI / 2], 0.2);
    // It stands sideways, so nothing but its feet has to be exactly there.
    assert.ok(after[0] < foot[0] && after[2] > foot[0]);
    assert.ok(Math.abs(after[3] - foot[1]) < 9, `${after[3]} is not ${foot[1]}`);
  }],
  ["puts things into a hand", () => {
    const { scene } = avatar;
    const mug = new T.Mesh(new T.BoxGeometry(0.1, 0.1, 0.1), new T.MeshBasicMaterial({ color: "#00ff00" }));
    mug.position.set(0.1, 0, 0);
    scene.position.set(0.3, 0.1, 0);
    scene.rotation.y = 0.6;
    scene.scale.setScalar(1.2);
    const before = look();
    const hand = avatar.boneObject("leftHand");
    hand.add(mug);
    const seen = changes(before, look("mug"));
    const far = [];
    for (const angle of [0.2, -0.6]) {
      avatar.setBone("leftUpperArm", 0, 0, Math.sin(angle), Math.cos(angle));
      scene.position.x += 0.2;
      look(undefined, 1 / 60);
      // The mug is where the picture has the hand, and not one behind.
      const turned = new T.Quaternion(...avatar.worldRotation("leftHand"));
      const wanted = new T.Vector3(0.12, 0, 0).applyQuaternion(turned).add(new T.Vector3(...avatar.bonePosition("leftHand")));
      far.push(mug.getWorldPosition(new T.Vector3()).distanceTo(wanted));
    }
    let message;
    try {
      avatar.boneObject("mug");
    } catch (error) {
      ({ message } = error);
    }
    const found = { seen, far, same: avatar.boneObject("leftHand") === hand, message };
    hand.remove(mug);
    avatar.setBone("leftUpperArm", 0, 0, -0.585, 0.811);
    scene.position.set(0, 0, 0);
    scene.rotation.y = 0;
    scene.scale.setScalar(1);
    look();
    return found;
  }, ({ seen, far, same, message }) => {
    assert.ok(seen > 30 && far.every((meters) => meters < 1e-4) && same);
    assert.match(message, /mug is not a VRM bone/);
  }],
  ["is shaded by things in the scene", () => {
    // Between the light and the chest, and out of the picture, so that only shadows can change anything.
    const [chest, light] = [new T.Vector3(...avatar.bonePosition("chest")), sun.position.clone().normalize()];
    const board = box([0.5, 0.5, 0.5], chest.clone().addScaledVector(light, 1.6).toArray(), "#ffffff");
    board.castShadow = floor.castShadow = true;
    const kept = [renderer.autoClear, renderer.shadowMap?.autoUpdate, renderer.info.autoReset];
    const types = kind === "webgl" ? [T.BasicShadowMap, T.VSMShadowMap, T.PCFShadowMap] : [renderer.shadowMap.type];
    const found = types.map((type) => {
      renderer.shadowMap.type = type;
      // The picture after a change of the type has none yet.
      const pictures = [false, true, false].map((receives) => {
        avatars.receiveShadow = receives;
        return [look(), look(), look(receives ? "shaded" : undefined)][2];
      });
      const front = chest.clone().setZ(chest.z + 0.12).toArray();
      const [without, shaded, again] = pictures;
      const [, , , low] = bounds(without, shaded);
      const { y } = new T.Vector3(...avatar.bonePosition("leftFoot")).project(camera);
      return { bright: colorAt(without, ...front)[1], dark: colorAt(shaded, ...front)[1], changed: changes(without, shaded),
        onlyAbove: low < (0.5 - y / 2) * H, same: changes(without, again) };
    });
    scene.remove(board);
    floor.castShadow = false;
    look();
    return { found, kept: String(kept) === String([renderer.autoClear, renderer.shadowMap?.autoUpdate, renderer.info.autoReset]) };
  }, ({ found, kept }) => {
    assert.ok(kept);
    for (const { bright, dark, changed, onlyAbove, same } of found) {
      assert.ok(same < 30);
      assert.ok(dark < bright - 25 && changed > 100 && changed < 6000 && onlyAbove, JSON.stringify({ bright, dark, changed, onlyAbove }));
    }
  }],
  ["fits every camera", () => {
    const found = {};
    const cube = new T.Mesh(new T.BoxGeometry(0.3, 0.3, 0.3), new T.MeshBasicMaterial({ color: "#ff00ff" }));
    // Between the feet and in front, so it covers them only if both are drawn alike.
    cube.position.set(0, 0.1, 0.3);
    scene.add(cube);
    const usualCamera = camera;
    const flat = new T.OrthographicCamera(-1.6, 1.6, 1.2, -1.2, 0.1, 50);
    flat.position.set(1, 1.5, 4);
    flat.lookAt(0, 0.8, 0);
    const shifted = camera.clone();
    shifted.setViewOffset(W, H, 40, 30, W, H);
    for (const [name, other] of [["flat", flat], ["shifted", shifted]]) {
      window.camera = other;
      avatars.update(0, other);
      renderer.render(scene, other);
      const canvas = new OffscreenCanvas(W, H).getContext("2d", { willReadFrequently: true });
      canvas.drawImage(renderer.domElement, 0, 0, W, H);
      const head = new T.Vector3(...avatar.bonePosition("head")).add(new T.Vector3(0, 0.08, 0)).project(other);
      found[name] = [...canvas.getImageData((head.x / 2 + 0.5) * W, (0.5 - head.y / 2) * H, 1, 1).data.slice(0, 3)];
      const middle = cube.position.clone().project(other);
      found[`${name} cube`] = [...canvas.getImageData((middle.x / 2 + 0.5) * W, (0.5 - middle.y / 2) * H, 1, 1).data.slice(0, 3)];
    }
    window.camera = usualCamera;
    scene.remove(cube);
    found.background = colorAt(empty, 0, 2.2, 0);
    return found;
  }, ({ background, ...found }) => {
    for (const name of ["flat", "shifted"]) {
      assert.ok(Math.max(...found[name].map((value, i) => Math.abs(value - background[i]))) > 25, `no head in ${name}`);
      near(found[`${name} cube`], [255, 0, 255], 8);
    }
  }],
  ["takes lamps", () => {
    const [bright, dim] = [sun.intensity, sky.intensity];
    [sun.intensity, sky.intensity] = [0, 0];
    const dark = colorAt(look(), 0, 1.1, 0.1);
    const lamp = new T.PointLight("#ff0000", 12);
    lamp.position.set(0, 1.4, 2);
    const spot = new T.SpotLight("#0000ff", 40, 0, 0.5);
    spot.position.set(0, 1.2, 3);
    spot.target.position.set(0, 1.2, 0);
    scene.add(lamp);
    // It looks for new lights twice a second.
    const red = colorAt((look(undefined, 0.6), look("lamp")), 0, 1.1, 0.1);
    scene.remove(lamp);
    scene.add(spot, spot.target);
    const blue = colorAt((look(undefined, 0.6), look()), 0, 1.1, 0.1);
    scene.remove(spot, spot.target);
    [sun.intensity, sky.intensity] = [bright, dim];
    look(undefined, 0.6);
    return { dark, red, blue };
  }, ({ dark, red, blue }) => {
    assert.ok(Math.max(...dark) < 20);
    assert.ok(red[0] > 80 && red[2] < 30 && blue[2] > 80 && blue[0] < 30);
  }],
  ["is lit by the environment map of the scene", async () => {
    // The map also lights the floor.
    floor.visible = false;
    const before = look();
    const nobody = (avatar.scene.visible = avatars.visible = false, look());
    avatar.scene.visible = avatars.visible = true;
    // Gray, and red on the side of +X.
    const data = new Float32Array(64 * 32 * 4).map((_, i) => (i % 4 === 0 && Math.abs(((i / 4) % 64) - 31.5) < 16 ? 1.2 : 0.3));
    const map = new T.DataTexture(data, 64, 32, T.RGBAFormat, T.FloatType);
    map.mapping = T.EquirectangularReflectionMapping;
    map.needsUpdate = true;
    scene.environment = map;
    const state = () => String([renderer.getRenderTarget(), renderer.autoClear, renderer.info.autoReset]);
    const known = state();
    look();
    for (let i = 0; i < 100 && !avatars.room.isThere; i++) {
      await new Promise((resolve) => setTimeout(resolve, 50));
      look();
    }
    // Cel-shaded parts keep the look of other viewers as long as there is another light. The robot arm has none.
    const beside = changes(look(), before);
    const lights = [sun.intensity, sky.intensity];
    [sun.intensity, sky.intensity] = [0, 0];
    // Cel-shaded parts even out where light comes from, so one without any.
    const file = await (await fetch("/avatars/sample-b.vrm")).arrayBuffer();
    const length = new DataView(file).getUint32(12, true);
    const json = JSON.parse(new TextDecoder().decode(new Uint8Array(file, 20, length)));
    for (const material of json.materials) delete material.extensions;
    const text = new TextEncoder().encode(JSON.stringify(json).padEnd(length, " "));
    new Uint8Array(file).set(text, 20);
    const plain = await avatars.load(file);
    avatar.scene.position.x = 100;
    // How much more red than green there is on each side.
    const redness = (picture) => {
      const sides = [0, 0];
      for (let i = 0; i < picture.length; i += 4) {
        const isAvatar = Math.max(...[0, 1, 2].map((c) => Math.abs(picture[i + c] - nobody[i + c]))) > 12;
        if (isAvatar) sides[Number((i / 4) % W >= W / 2)] += picture[i] - picture[i + 1];
      }
      return sides;
    };
    const right = redness(look("environment"));
    scene.environmentRotation.y = Math.PI;
    const left = redness(look());
    scene.environmentRotation.y = 0;
    scene.environmentIntensity = 0;
    const dark = look();
    scene.environmentIntensity = 1;
    avatars.receiveEnvironment = false;
    const off = changes(look(), dark);
    avatars.receiveEnvironment = true;
    const kept = known === state();
    avatars.remove(plain);
    avatar.scene.position.x = 0;
    scene.environment = null;
    [sun.intensity, sky.intensity] = lights;
    const same = changes(look(), before);
    map.dispose();
    floor.visible = true;
    return { beside, right, left, off, kept, same };
  }, ({ beside, right, left, off, kept, same }) => {
    assert.ok(right[1] > right[0] * 1.3 && left[0] > left[1] * 1.3, `${right} ${left}`);
    assert.ok(kept && beside < 400 && off < 30 && same < 30);
  }],
  ["shows two avatars, and finds the one that a ray hits", async () => {
    const other = await avatars.load("/avatars/sample-0x.vrm", { touch: true });
    other.scene.position.set(0.9, 0, 0.5);
    look();
    const two = look("two");
    const ray = new T.Raycaster();
    const hits = [[0, 1.1, 0], [0.9, 0.9, 0.5], [-1, 1, 0]].map((point) => {
      const { x, y } = new T.Vector3(...point).project(camera);
      ray.setFromCamera(new T.Vector2(x, y), camera);
      const hit = avatars.pick(ray);
      return hit && [hit.avatar === other ? "other" : "first", hit.bone, hit.distance > 3 && hit.distance < 6];
    });
    avatars.remove(other);
    // That freed it already.
    other.free();
    // A WebGPURenderer draws shadows once per animation frame.
    await new Promise(requestAnimationFrame);
    window.usual = look();
    return { added: changes(two, usual), hits };
  }, ({ added, hits }) => {
    assert.ok(added > 1000);
    assert.deepEqual(hits.map((hit) => hit?.[0]), ["first", "other", undefined]);
    assert.ok(hits[0][1] && hits[0][2] && hits[1][2]);
  }],
  ["puts shadows where the light leaves them", async () => {
    const other = await avatars.load("/avatars/sample-0x.vrm");
    avatar.scene.position.set(-0.2, 0, 0.6);
    other.scene.position.set(1.3, 0, -0.4);
    await new Promise(requestAnimationFrame);
    look();
    camera.position.set(0, 5, 3);
    camera.lookAt(0, 0, -0.3);
    camera.updateMatrixWorld();
    const seen = look("shadows");
    /** The brightness of the floor where the shadow of a bone has to be, and without one. */
    const dark = [avatar, other].map((one) => ["head", "chest", "leftLowerLeg"].map((bone) => {
      const [x, y, z] = one.bonePosition(bone);
      return colorAt(seen, x - (y * 2) / 3, 0, z - (y * 2) / 3)[0];
    }));
    const lit = colorAt(seen, 0.4, 0, 1)[0];
    avatars.remove(other);
    avatar.scene.position.set(0, 0, 0);
    camera.position.set(0, 1, 5);
    camera.lookAt(0, 0.8, 0);
    await new Promise(requestAnimationFrame);
    look();
    return { dark, lit };
  }, ({ dark, lit }) => assert.ok(dark.flat().every((value) => value < lit * 0.75))],
  ["draws only the used part of the shadow, and misses nothing", async () => {
    const { viewer } = avatars;
    const { frameApart } = viewer;
    let part;
    const pictures = [];
    for (const all of [false, true]) {
      viewer.frameApart = function (...settings) {
        const seen = frameApart.apply(this, settings);
        part = seen.shadow.part;
        return all ? { ...seen, shadow: { ...seen.shadow, part: [0, 0, 1, 1] } } : seen;
      };
      await new Promise(requestAnimationFrame);
      pictures.push(look());
    }
    delete viewer.frameApart;
    return { other: changes(...pictures), area: (part[2] - part[0]) * (part[3] - part[1]) };
  }, ({ other, area }) => assert.ok(other < 10 && area > 0.02 && area < 0.7)],
  ["draws into a render target and into another size", async () => {
    const target = new T.WebGLRenderTarget ? new T.WebGLRenderTarget(160, 120, { samples: 4 }) : new T.RenderTarget(160, 120, { samples: 4 });
    renderer.setRenderTarget(target);
    avatars.update(0, camera);
    const kept = renderer.getRenderTarget() === target;
    renderer.render(scene, camera);
    renderer.setRenderTarget(null);
    const screen = new T.Mesh(new T.PlaneGeometry(1.2, 0.9), new T.MeshBasicMaterial({ map: target.texture }));
    screen.position.set(-1, 1.3, 0.5);
    scene.add(screen);
    const { x, y } = new T.Vector3(...avatar.bonePosition("head")).project(camera);
    // A WebGPURenderer has the first row of its targets at the top.
    const up = kind === "webgl" ? 1 : -1;
    const head = colorAt(look("target"), -1 + x * 0.6, 1.3 + (y + 0.05) * 0.45 * up, 0.5);
    scene.remove(screen);
    renderer.setSize(500, 200);
    camera.aspect = 2.5;
    camera.updateProjectionMatrix();
    look("wide");
    renderer.setSize(W, H);
    camera.aspect = W / H;
    camera.updateProjectionMatrix();
    return { kept, head, same: changes(look(), usual) };
  }, ({ kept, head, same }) => assert.ok(kept && head[0] > 180 && same < 30)],
  ["disappears in fog", () => {
    const usualBackground = scene.background;
    scene.background = new T.Color("#ffffff");
    scene.fog = new T.Fog("#ffffff", 1, 3);
    const seen = colorAt(look("fog"), 0, 1.1, 0.1);
    scene.fog = null;
    scene.background = usualBackground;
    return { seen, same: changes(look(), usual) };
  }, ({ seen, same }) => assert.ok(Math.min(...seen) > 250 && same < 30)],
  ["gives each eye in a headset its own picture", async () => {
    const { headset, headsetGPU } = await import("/headset.js");
    const found = [];
    // What stands close to the eyes tells them apart, and hides a part of the avatar.
    const post = box([0.05, 0.6, 0.05], [0.1, 1, 1], "#22aa44");
    // The page moves people through the scene with it.
    const rig = new T.Group();
    rig.position.set(0.3, 0, 0.5);
    rig.rotation.y = 0.2;
    scene.add(rig);
    rig.add(camera);
    const before = { position: camera.position.clone(), rotation: camera.quaternion.clone(), projection: camera.projectionMatrix.clone(), fov: camera.fov };
    const save = (name, pixels) => {
      const canvas = new OffscreenCanvas(W, H);
      const image = new ImageData(W, H);
      for (let y = 0; y < H; y++) image.data.set(pixels.subarray((H - 1 - y) * W * 4, (H - y) * W * 4), y * W * 4);
      canvas.getContext("2d").putImageData(image, 0, 0);
      const shown = document.createElement("canvas");
      Object.assign(shown, { width: W, height: H }).getContext("2d").drawImage(canvas, 0, 0);
      (window.pictures ??= {})[name] = shown.toDataURL("image/png");
      return image.data;
    };
    for (const [name, layers, toneMapping, objects] of [
      ["computer", false, T.NoToneMapping, false], ["headset", true, T.ACESFilmicToneMapping, false], ["objects", true, T.NoToneMapping, true],
    ]) {
      renderer.toneMapping = toneMapping;
      post.castShadow = avatars.receiveShadow = objects;
      const shape = { width: W, height: H, layers };
      const session = kind === "webgpu" ? headsetGPU(renderer.backend.device, shape) : headset(renderer.getContext(), shape);
      // It looks for them when it is made, before there was a headset.
      if (kind !== "webgl") Object.assign(renderer.xr, { _supportsGlBinding: true, _supportsLayers: layers, _supportsWebGPUBinding: true });
      renderer.xr.enabled = true;
      let moved = 0;
      // A WebGPURenderer needs it before the session, as pages have it.
      renderer.setAnimationLoop(() => {
        avatars.update(1 / 60, camera, () => moved++);
        renderer.render(scene, camera);
      });
      await renderer.xr.setSession(session);
      moved = 0;
      // Nobody knows where the headset is, and then it moves.
      session.step(0);
      for (const x of [-0.2, 0]) {
        session.head = new T.Matrix4().makeRotationY(x).setPosition(x, 1.1, 1.6).toArray();
        for (let i = 0; i < 2; i++) session.step(1);
      }
      calls = {};
      session.step(2);
      const count = Object.values(calls).reduce((sum, one) => sum + one, 0);
      const seen = [];
      for (const eye of session.eyes) seen.push(save(`${name}-${eye.eye}`, await session.read(eye)));
      const wasMoved = moved;
      const matrices = session.eyes.map((eye) => new T.Matrix4().fromArray(session.eyeMatrix(eye)));
      await session.end();
      renderer.setAnimationLoop(null);
      renderer.xr.enabled = false;
      renderer.setSize(W, H);
      // The same without a headset, one eye after the other.
      const alone = session.eyes.map((eye, i) => {
        const single = new T.PerspectiveCamera();
        single.matrixAutoUpdate = false;
        single.matrix.copy(matrices[i]);
        single.near = 0.1;
        // Otherwise a WebGPURenderer works out another projection.
        if (kind !== "webgl") single.coordinateSystem = renderer.coordinateSystem;
        single.projectionMatrix.fromArray(eye.projection);
        single.projectionMatrixInverse.copy(single.projectionMatrix).invert();
        rig.add(single);
        rig.updateMatrixWorld();
        avatars.update(0, single);
        renderer.render(scene, single);
        small.drawImage(renderer.domElement, 0, 0, W, H);
        rig.remove(single);
        return small.getImageData(0, 0, W, H).data;
      });
      found.push({ name, left: changes(seen[0], alone[0]), right: changes(seen[1], alone[1]), apart: changes(...seen), moved: wasMoved, count, textures: avatars.textures.size });
      camera.position.copy(before.position);
      camera.quaternion.copy(before.rotation);
      camera.projectionMatrix.copy(before.projection);
      camera.projectionMatrixInverse.copy(before.projection).invert();
      camera.fov = before.fov;
    }
    avatars.receiveShadow = false;
    renderer.toneMapping = T.NoToneMapping;
    scene.remove(post, rig);
    rig.remove(camera);
    camera.updateMatrixWorld();
    look(undefined, 0);
    window.usual = look();
    return { found };
  }, ({ found }) => {
    for (const { left, right, apart, moved, count, textures } of found) {
      assert.ok(left < 60 && right < 60, `${left} ${right}`);
      assert.ok(apart > 2000 && moved === 6 && count < 2200 && textures === 3);
    }
  }],
  ["comes back when the graphics card was taken away", async () => {
    const events = [];
    for (const event of ["lost", "restored"]) avatars.viewer.on(event, () => events.push(event));
    if (kind === "webgpu") return { events, skipped: "three.js cannot go on with a new device" };
    const lose = renderer.getContext?.().getExtension("WEBGL_lose_context") ?? renderer.backend.gl.getExtension("WEBGL_lose_context");
    if (kind === "fallback") return { events, skipped: "three.js does not go on without WebGPU either" };
    lose.loseContext();
    await new Promise((resolve) => setTimeout(resolve, 100));
    look();
    lose.restoreContext();
    for (let i = 0; i < 200 && events.length < 2; i++) {
      await new Promise((resolve) => setTimeout(resolve, 50));
      look();
    }
    look();
    return { events, same: changes(look("back"), usual) };
  }, ({ events, same, skipped }) => skipped || (assert.deepEqual(events, ["lost", "restored"]), assert.ok(same < 30))],
  // A context knows that it is lost before its canvas tells, and then no program can be made.
  ["brings hidden avatars back before they are drawn, and says nothing wrong", async () => {
    if (kind !== "webgl") return { skipped: "three.js does not go on without its graphics card" };
    const { createAvatars } = await import(`${folder}/three.js`);
    const hidden = await createAvatars(renderer, { quality: "medium" });
    await hidden.load("/avatars/sample-a.vrm");
    /** The hidden avatars, shown instead of the others for a moment. */
    const show = () => {
      avatars.visible = false;
      scene.add(hidden);
      hidden.update(0, camera);
      renderer.render(scene, camera);
      small.drawImage(renderer.domElement, 0, 0, W, H);
      scene.remove(hidden);
      avatars.visible = true;
      return small.getImageData(0, 0, W, H).data;
    };
    const before = show();
    const shown = changes(before, empty);
    const events = [];
    for (const event of ["lost", "restored"]) {
      hidden.viewer.on(event, () => events.push(`${event} hidden`));
      avatars.viewer.on(event, () => events.push(event));
    }
    const lose = renderer.getContext().getExtension("WEBGL_lose_context");
    // As in three.js.
    const style = { from: "plain", shadows: true, headShadows: false };
    avatars.viewer.setStyle({ bodyShadow: false });
    calls = {};
    lose.loseContext();
    avatars.update(0, camera);
    const programs = calls.linkProgram ?? 0;
    await new Promise((resolve) => setTimeout(resolve, 100));
    lose.restoreContext();
    for (let i = 0; i < 400 && events.length < 4; i++) {
      await new Promise((resolve) => setTimeout(resolve, 50));
      avatars.update(0, camera);
    }
    avatars.viewer.setStyle(style);
    const same = changes(look(), usual);
    const first = changes(show(), before);
    hidden.dispose();
    return { events, same, shown, first, programs };
  }, ({ events, same, shown, first, programs, skipped }) => {
    if (skipped) return;
    assert.deepEqual(events.slice(2), ["restored", "restored hidden"]);
    assert.deepEqual(events.slice(0, 2).sort(), ["lost", "lost hidden"]);
    assert.ok(same < 30 && shown > 3000 && first < 30 && programs === 0);
  }],
  ["says nothing wrong when the graphics card goes in the middle of a picture", async () => {
    if (kind !== "webgl") return { skipped: "three.js does not go on without its graphics card" };
    const { createAvatars } = await import(`${folder}/three.js`);
    const inBackground = linkAtOnce();
    const others = await createAvatars(renderer);
    await others.load("/avatars/sample-0x.vrm");
    let waiting = 2;
    for (const { viewer } of [avatars, others]) viewer.on("restored", () => waiting--);
    const gl = renderer.getContext();
    const lose = gl.getExtension("WEBGL_lose_context");
    others.viewer.setStyle({ bodyShadow: false });
    const { linkProgram } = gl;
    gl.linkProgram = (program) => (lose.loseContext(), linkProgram.call(gl, program));
    others.update(0, camera);
    delete gl.linkProgram;
    inBackground();
    const isLost = gl.isContextLost();
    await new Promise((resolve) => setTimeout(resolve, 100));
    lose.restoreContext();
    for (let i = 0; i < 400 && waiting; i++) await new Promise((resolve) => setTimeout(resolve, 50));
    others.dispose();
    return { isLost, waiting, same: changes(look(), usual) };
  }, ({ isLost, waiting, same, skipped }) => assert.ok(skipped || (isLost && waiting === 0 && same < 30))],
  ["still tells what really goes wrong", async () => {
    if (kind === "webgpu") return { skipped: "the browser tells it" };
    const { createAvatars } = await import(`${folder}/three.js`);
    const inBackground = linkAtOnce();
    const broken = await createAvatars(renderer);
    const gl = renderer.getContext?.() ?? renderer.backend.gl;
    const told = [];
    const { error } = console;
    console.error = (text) => told.push(text);
    await broken.load("/avatars/sample-0x.vrm");
    const { getProgramParameter } = gl;
    gl.getProgramParameter = (program, name) => name !== gl.LINK_STATUS && getProgramParameter.call(gl, program, name);
    broken.viewer.setStyle({ bodyShadow: false });
    broken.update(0, camera);
    delete gl.getProgramParameter;
    inBackground();
    console.error = error;
    broken.dispose();
    return { told: told.filter((text) => text.startsWith("oxivrm: Validation Error")).length };
  }, ({ told, skipped }) => assert.ok(skipped || told > 0)],
  ["leaves three.js as it was, also while something loads", async () => {
    const loads = [0, 30, 60].map(async (ms) => {
      await new Promise((resolve) => setTimeout(resolve, ms));
      return avatars.load("/avatars/sample-0x.vrm");
    });
    const ends = Promise.allSettled(loads);
    await new Promise((resolve) => setTimeout(resolve, 90));
    avatars.dispose();
    const reasons = (await ends).map(({ reason }) => reason?.name);
    await new Promise((resolve) => setTimeout(resolve, 300));
    renderer.render(scene, camera);
    const canvas = new OffscreenCanvas(W, H).getContext("2d", { willReadFrequently: true });
    canvas.drawImage(renderer.domElement, 0, 0, W, H);
    return { same: changes(canvas.getImageData(0, 0, W, H).data, empty), reasons };
  }, ({ same, reasons }) => {
    assert.ok(same < 20);
    assert.deepEqual(reasons, ["AbortError", "AbortError", "AbortError"]);
  }],
];

let failed = 0;
await Promise.all((asked.length ? asked : all).map(async (kind) => {
  const tab = await browser.newPage();
  const problems = [];
  // Also from three.js itself, and when a card is taken away.
  const harmless = /GPU stall due to ReadPixels|context lost|CONTEXT_LOST|Context Restored|delete\w*: object does not belong to this context/i;
  tab.on("console", (m) => ["error", "warning"].includes(m.type()) && !harmless.test(m.text()) && problems.push(m.text().slice(0, 600)));
  tab.on("pageerror", (e) => problems.push(e.message));
  await tab.route("**", (route) => {
    const [, folder, ...rest] = new URL(route.request().url()).pathname.split("/");
    if (!folder) return route.fulfill({ contentType: "text/html", body: page });
    if (folder === "headset.js") return route.fulfill({ contentType: "text/javascript", body: readFileSync(join(here, "headset.js")) });
    const file = rest.join("/");
    if (!folders[folder]) return route.fulfill({ status: 404 });
    route.fulfill({ contentType: kinds[file.split(".").pop()] ?? "model/gltf-binary", body: readFileSync(join(folders[folder], file)) });
  });
  const loaded = [];
  tab.on("request", (request) => loaded.push(new URL(request.url()).pathname));
  await tab.goto("http://localhost/");
  await tab.evaluate(prepare, kind === "only" ? ["webgl", "/dist/webgl"] : [kind, "/dist"]);
  for (const [name, inPage, check] of tests) {
    let found;
    try {
      found = await tab.evaluate(inPage);
      check(found, kind);
      assert.deepEqual(problems, []);
      console.log(`ok     ${kind}: ${name}: ${JSON.stringify(found)}`);
    } catch (error) {
      failed++;
      console.log(`FAILED ${kind}: ${name}: ${JSON.stringify(found)}\n${error.message}\n${problems.join("\n")}`);
    }
    problems.length = 0;
  }
  const others = loaded.filter((path) => path.startsWith("/dist/") && !path.startsWith("/dist/webgl/"));
  if (kind === "only" && (others.length || loaded.some((path) => path.includes("webgpu")))) {
    failed++;
    console.log(`FAILED only: it loads ${others}`);
  }
  if (pictures) {
    for (const [name, data] of Object.entries(await tab.evaluate(() => window.pictures))) {
      writeFileSync(join(pictures, `${kind}-${name}.png`), Buffer.from(data.split(",")[1], "base64"));
    }
  }
}));
await browser.close();
process.exit(failed ? 1 : 0);
