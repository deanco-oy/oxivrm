// Uses every part of dist/ from a page in a real Chrome: rooms and things to hold, layered
// animations, recording, feet and hands, clicks, lip sync, light, first person, and what happens when
// the graphics card is reset. `node tests/parts.mjs [--pictures folder] [--webgl]`. Needs a build with
// every feature. With --webgl, there is no graphics card for WebGPU. CHROME is the path of the browser.
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";
import { chromium } from "playwright-core";

const here = dirname(fileURLToPath(import.meta.url));
const at = process.argv.indexOf("--pictures");
const pictures = at < 0 ? undefined : process.argv[at + 1];
if (pictures) mkdirSync(pictures, { recursive: true });
const webgl = process.argv.includes("--webgl");

/** A .glb file with boxes: a name, the middle and the size of each. The last one goes up and down. */
function boxes(parts, lamp) {
  const corners = [];
  for (const axis of [0, 1, 2]) {
    for (const side of [-0.5, 0.5]) {
      for (const [u, v] of [[-1, -1], [1, -1], [1, 1], [-1, -1], [1, 1], [-1, 1]]) {
        const corner = [0, 0, 0];
        corner[axis] = side;
        corner[(axis + 1) % 3] = (side < 0 ? v : u) / 2;
        corner[(axis + 2) % 3] = (side < 0 ? u : v) / 2;
        corners.push(corner);
      }
    }
  }
  const last = parts.at(-1)[1];
  const up = [last[0], last[1] + 0.5, last[2]];
  const numbers = new Float32Array([...corners.flat(), 0, 1, 2, ...last, ...up, ...last]);
  const nodes = parts.map(([name, translation, scale]) => ({ name, translation, scale, mesh: 0 }));
  const json = {
    asset: { version: "2.0" },
    scene: 0,
    scenes: [{ nodes: [...nodes.keys(), ...(lamp ? [nodes.length] : [])] }],
    nodes: [...nodes, ...(lamp ? [{ translation: lamp, extensions: { KHR_lights_punctual: { light: 0 } } }] : [])],
    extensionsUsed: ["KHR_lights_punctual"],
    extensions: { KHR_lights_punctual: { lights: [{ type: "point", color: [1, 0.2, 0.1], intensity: 5 }] } },
    meshes: [{ primitives: [{ attributes: { POSITION: 0 }, material: 0 }] }],
    materials: [{ pbrMetallicRoughness: { baseColorFactor: [0.6, 0.6, 0.6, 1], metallicFactor: 0 } }],
    buffers: [{ byteLength: numbers.byteLength }],
    bufferViews: [{ buffer: 0, byteLength: 432 }, { buffer: 0, byteOffset: 432, byteLength: 48 }],
    accessors: [
      { bufferView: 0, componentType: 5126, count: 36, type: "VEC3", min: [-0.5, -0.5, -0.5], max: [0.5, 0.5, 0.5] },
      { bufferView: 1, componentType: 5126, count: 3, type: "SCALAR", min: [0], max: [2] },
      { bufferView: 1, byteOffset: 12, componentType: 5126, count: 3, type: "VEC3" },
    ],
    animations: [{
      name: "lift",
      samplers: [{ input: 1, output: 2 }],
      channels: [{ sampler: 0, target: { node: nodes.length - 1, path: "translation" } }],
    }],
  };
  const text = Buffer.from(JSON.stringify(json));
  const padded = Buffer.concat([text, Buffer.alloc((4 - (text.length % 4)) % 4, " ")]);
  const data = Buffer.from(numbers.buffer);
  const word = (...values) => Buffer.from(new Uint32Array(values).buffer);
  const all = [word(padded.length, 0x4e4f534a), padded, word(data.length, 0x004e4942), data];
  return Buffer.concat([word(0x46546c67, 2, 12 + Buffer.concat(all).length), ...all]);
}

/** A voice that says five vowels between two pauses, as a .wav file: a buzz with their resonances. */
function voice() {
  const rate = 16000;
  const sound = new Array(rate / 2).fill(0);
  let phase = 0;
  for (const vowel of [[750, 1200, 2500], [290, 2250, 3000], [320, 1300, 2300], [450, 1950, 2600], [480, 850, 2500]]) {
    const resonators = vowel.map((hz) => ({ hz, last: 0, before: 0 }));
    for (let i = 0; i < rate * 0.3; i++) {
      phase += 120 / rate;
      let sample = 0;
      for (let k = 1; k < 40; k++) sample += Math.sin(2 * Math.PI * phase * k) / k;
      for (const all of resonators) {
        const r = Math.exp((-Math.PI * (50 + all.hz * 0.04)) / rate);
        const b = 2 * r * Math.cos((2 * Math.PI * all.hz) / rate);
        sample = (1 - b + r * r) * sample + b * all.last - r * r * all.before;
        [all.before, all.last] = [all.last, sample];
      }
      const time = i / rate / 0.3;
      sound.push(sample * 0.05 * Math.min(1, time * 10, (1 - time) * 10));
    }
  }
  sound.push(...new Array(rate / 2).fill(0));
  const wav = Buffer.alloc(44 + sound.length * 2);
  wav.write("RIFF    WAVEfmt ");
  wav.writeUInt32LE(36 + sound.length * 2, 4);
  [16, 0x10001, rate, rate * 2, 0x100002].forEach((word, i) => wav.writeUInt32LE(word, 16 + i * 4));
  wav.write("data", 36);
  wav.writeUInt32LE(sound.length * 2, 40);
  sound.forEach((sample, i) => wav.writeInt16LE(Math.round(Math.max(-1, Math.min(1, sample)) * 32767), 44 + i * 2));
  return wav;
}

const samples = join(here, "../../../avatars");
const served = {
  "/": ["text/html", '<!doctype html><canvas id="canvas" width="360" height="480" style="width:360px;height:480px">'],
  "/room.glb": ["model/gltf-binary", boxes([["floor", [0, -0.05, 0], [6, 0.1, 6]], ["table", [0.8, 0.35, 0], [0.5, 0.7, 0.5]], ["lid", [-0.8, 0.5, 0], [0.4, 0.1, 0.4]]], [0, 1.5, 1])],
  "/stick.glb": ["model/gltf-binary", boxes([["stick", [0, 0.1, 0], [0.03, 0.5, 0.03]]])],
  "/speech.wav": ["audio/wav", voice()],
  "/avatar.vrm": ["model/gltf-binary", readFileSync(join(samples, "sample-a.vrm"))],
  "/dance.vrma": ["model/gltf-binary", readFileSync(join(samples, "sample.vrma"))],
};
// Another site, which sends the avatar compressed. Its headers are mostly hidden from the page.
const packed = gzipSync(served["/avatar.vrm"][1]);
const elsewhere = createServer((_, response) => {
  const headers = { "access-control-allow-origin": "*", "content-encoding": "gzip" };
  response.writeHead(200, { ...headers, "content-length": packed.length }).end(packed);
});
await new Promise((resolve) => elsewhere.listen(0, resolve));
const { port } = elsewhere.address();
const kinds = { js: "text/javascript", wasm: "application/wasm" };

const args = ["--enable-unsafe-webgpu", "--use-webgpu-adapter=swiftshader", "--enable-features=Vulkan"];
args.push("--use-angle=swiftshader", "--use-vulkan=swiftshader", "--autoplay-policy=no-user-gesture-required");
// The page itself comes from this test and not from the network, so the browser would ask first.
args.push("--disable-features=LocalNetworkAccessChecks");
const browser = await chromium.launch({ executablePath: process.env.CHROME ?? "/usr/bin/google-chrome", args });
const page = await browser.newPage();
if (webgl) await page.addInitScript({ path: join(here, "slow-programs.js") });
const problems = [];
/** What the browser may say without anything being wrong. */
let harmless = /GPU stall due to ReadPixels/;
page.on("console", (m) => ["error", "warning"].includes(m.type()) && !harmless.test(m.text()) && problems.push(m.text()));
page.on("pageerror", (e) => problems.push(e.message));
await page.route("**", (route) => {
  const { pathname, port: asked } = new URL(route.request().url());
  if (asked === `${port}`) return route.continue();
  if (served[pathname]) return route.fulfill({ contentType: served[pathname][0], body: served[pathname][1] });
  if (!pathname.startsWith("/dist/")) return route.fulfill({ status: 404 });
  route.fulfill({ contentType: kinds[pathname.split(".").pop()], body: readFileSync(join(here, "..", pathname)) });
});
await page.goto("http://localhost/");
await page.evaluate(async (webgl) => {
  window.webgl = webgl;
  const { requestDevice } = GPUAdapter.prototype;
  GPUAdapter.prototype.requestDevice = async function (...args) {
    return (window.device = await requestDevice.apply(this, args));
  };
  if (webgl) GPU.prototype.requestAdapter = async () => null;
  /** Takes the graphics card away, as browsers do. */
  window.reset = () => {
    if (!webgl) return device.destroy();
    const context = canvas.getContext("webgl2").getExtension("WEBGL_lose_context");
    context.loseContext();
    setTimeout(() => context.restoreContext(), 200);
  };
  window.oxivrm = await import("/dist/index.js");
  window.canvas = document.getElementById("canvas");
  window.viewer = await oxivrm.createViewer(canvas);
  viewer.setBackground("#8d92a0");
  viewer.setCamera(0, 0.9, 4, 0, 0.8, 0);
  /** Moves on without a picture to look at, so it can be tiny, which is faster. */
  window.run = (frames) => {
    [canvas.width, canvas.height] = [18, 24];
    for (let i = 0; i < frames; i++) viewer.frame(1 / 60);
    [canvas.width, canvas.height] = [360, 480];
  };
  /** The canvas can only be read right after it was drawn. */
  window.look = (name) => {
    viewer.frame(1 / 60);
    const small = new OffscreenCanvas(90, 120).getContext("2d", { willReadFrequently: true });
    small.drawImage(canvas, 0, 0, 90, 120);
    if (name) (window.pictures ??= {})[name] = canvas.toDataURL("image/png");
    return small.getImageData(0, 0, 90, 120).data;
  };
  /** How many of the 10,800 points of two pictures differ. */
  window.changes = (a, b) => {
    let count = 0;
    for (let i = 0; i < a.length; i += 4) {
      count += Math.max(...[0, 1, 2].map((c) => Math.abs(a[i + c] - b[i + c]))) > 12;
    }
    return count;
  };
}, webgl);

let failed = 0;
/** `inPage` returns what to compare with `expected`, or what `check` looks at. */
async function test(name, inPage, check, argument) {
  let found;
  try {
    found = await page.evaluate(inPage, argument);
    check(found);
    assert.deepEqual(problems, []);
    console.log(`ok     ${name}: ${JSON.stringify(found)}`);
  } catch (error) {
    failed++;
    console.log(`FAILED ${name}: ${error.message.split("\n").slice(0, 4).join(" ")} ${JSON.stringify(found) ?? ""}`);
  }
  problems.length = 0;
}

await test(
  "an avatar loads, says how far it is, and can be clicked",
  async () => {
    const shares = [];
    window.empty = look();
    window.avatar = await viewer.load("/avatar.vrm", { touch: true, progress: (share) => shares.push(share) });
    const picked = viewer.pick(avatar, 180, 240);
    return {
      changed: changes(empty, look("avatar")),
      last: shares.at(-1),
      bone: picked.bone,
      sizes: [picked.position.length, picked.normal.length],
      far: Math.round(picked.distance),
      beside: viewer.pick(avatar, 5, 5) === undefined,
    };
  },
  (found) => {
    assert.ok(found.changed > 500);
    assert.deepEqual([found.last, found.sizes, found.far, found.beside], [1, [3, 3], 4, true]);
    assert.match(found.bone, /hips|spine|chest|Leg|Hand|Arm/i);
  },
);

await test(
  "the browser reads JPEG and WebP images, also transparent ones",
  async () => {
    const { prepare } = await import(webgl ? "/dist/webgl/image.js" : "/dist/image.js");
    const found = {};
    for (const [type, alpha, turned] of [["jpeg", 1], ["jpeg", 1, "turned"], ["webp", 1], ["webp", 0.5]]) {
      const drawn = new OffscreenCanvas(64, 32);
      const context = drawn.getContext("2d");
      context.fillStyle = `rgb(200 100 50 / ${alpha})`;
      context.fillRect(0, 0, 64, 32);
      context.fillStyle = "#0000ff";
      context.fillRect(0, 0, 32, 32);
      let file = new Uint8Array(await (await drawn.convertToBlob({ type: `image/${type}`, quality: 1 })).arrayBuffer());
      if (turned) {
        // What cameras write when they are held upright. It is for photos and not for textures.
        const note = [255, 225, 0, 34, 69, 120, 105, 102, 0, 0, 77, 77, 0, 42, 0, 0, 0, 8, 0, 1, 1, 18, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0];
        file = new Uint8Array([...file.subarray(0, 2), ...note, ...file.subarray(2)]);
      }
      const [width, height, levels, , pixels] = await prepare(file, [1, 0, 4096, 0]);
      const at = (x) => [...pixels.subarray((16 * 64 + x) * 4, (16 * 64 + x + 1) * 4)];
      found[`${turned ?? ""} ${type} ${alpha}`] = [width, height, levels, at(8), at(56)];
    }
    found.damaged = await prepare(new Uint8Array([0xff, 0xd8, 1, 2]), [1, 0, 4096, 0]).catch(() => "refused");
    return found;
  },
  ({ damaged, ...found }) => {
    assert.equal(damaged, "refused");
    for (const [name, [width, height, levels, left, right]] of Object.entries(found)) {
      assert.deepEqual([width, height, levels], [64, 32, 1]);
      const wanted = [0, 0, 255, 255, 200, 100, 50, name.endsWith("0.5") ? 128 : 255];
      assert.ok([...left, ...right].every((value, i) => Math.abs(value - wanted[i]) <= 4), name);
    }
  },
);

await test(
  "loading can be stopped",
  async () => {
    const stop = new AbortController();
    const loading = viewer.load("/avatar.vrm", { signal: stop.signal });
    setTimeout(() => stop.abort(), 30);
    return loading.then(() => "loaded", (error) => error.name);
  },
  (found) => assert.equal(found, "AbortError"),
);

await test(
  "animations are made, saved, read again and layered",
  async () => {
    const half = Math.SQRT1_2;
    const wave = oxivrm.Motion.empty();
    wave.setBone("rightUpperArm", [0, 1], [0, 0, 0, 1, 0, 0, -half, half], "smooth");
    wave.setExpression("happy", [0, 1], [0, 1]);
    wave.setHips([0], [0, 1, 0]);
    wave.setGaze([0], [10, 0]);
    const saved = wave.toVrma();
    const again = await oxivrm.loadMotion(saved);
    const before = avatar.bonePosition("rightHand");
    avatar.play(await oxivrm.loadMotion("/dance.vrma"));
    avatar.play(again, { layer: 1, fade: 0, repeat: "hold", parts: ["rightArm"] });
    run(90);
    const after = avatar.bonePosition("rightHand");
    const time = avatar.playTime(0);
    const found = { duration: again.duration, raised: after[1] - before[1], time, upper: avatar.playTime(1) };
    look("layers");
    avatar.stop(0, 1);
    avatar.stop(0);
    run(2);
    found.stopped = avatar.playTime(1) === undefined;
    let message;
    try { wave.setBone("rightHand", [0], [1]); } catch (error) { message = error.message; }
    return { ...found, message };
  },
  (found) => {
    assert.equal(found.duration, 1);
    assert.ok(Math.abs(found.time - 1.5) < 0.05 && found.upper === 1 && found.stopped);
    assert.ok(found.raised > 0.3);
    assert.equal(found.message, "1 times need 4 values");
  },
);

await test(
  "eyes and head turn by angles",
  () => {
    /** Where the eyes are: they are in front of the neck, so they move when the head turns. */
    const turn = () => {
      const [left, up] = avatar.bonePosition("leftEye");
      return { left, down: -up };
    };
    const settle = () => (run(150), turn());
    /** How far something is turned to the left, in degrees. */
    const degrees = ([, y, , w]) => (2 * Math.atan2(y, w) * 180) / Math.PI;
    const start = settle();
    avatar.lookToward(40, 0);
    const left = settle().left - start.left;
    look("look-left");
    const head = degrees(avatar.worldRotation("head"));
    const shares = ["neck", "head"].map((bone) => degrees(avatar.shownRotation(bone)));
    const pose = degrees(avatar.boneRotation("head"));
    avatar.place(0, 0, 0, Math.PI / 2);
    look();
    const placed = [avatar.worldRotation("head"), avatar.shownRotation("head"), avatar.shownRotation("hips")].map(degrees);
    avatar.place(0, 0, 0);
    // Where nothing comes on top, both say the same.
    const before = avatar.boneRotation("leftUpperArm");
    avatar.setBone("leftUpperArm", 0.1, 0.2, 0.3, 0.927);
    look();
    const [set, shown] = [avatar.boneRotation("leftUpperArm"), avatar.shownRotation("leftUpperArm")];
    const apart = Math.max(...set.map((value, i) => Math.abs(value - shown[i])));
    avatar.setBone("leftUpperArm", ...before);
    avatar.lookToward(-40, 0);
    const right = settle().left - start.left;
    avatar.lookToward(0, 30);
    const down = settle().down - start.down;
    avatar.lookToward(40, 0);
    avatar.setFollow({ headTurn: 10 });
    const little = settle().left - start.left;
    avatar.setFollow(false);
    const still = settle().left - start.left;
    avatar.setFollow({});
    avatar.lookFreely();
    settle();
    return { left, right, down, little, still, head, shares, pose, placed, apart };
  },
  ({ left, right, down, little, still, head, shares, pose, placed, apart }) => {
    const near = (a, b) => assert.ok(Math.abs(a - b) < 1, `${a} is not ${b}`);
    // Of 40 degrees, the eyes do 12.
    near(head, 28);
    shares.forEach((share) => near(share, 14));
    near(pose, 0);
    placed.forEach((angle, i) => near(angle, [118, 14, 0][i]));
    assert.ok(apart < 1e-4);
    assert.ok(left > 0.001 && right < -0.001 && down > 0.001 && little < left / 2 && Math.abs(still) < 0.001);
  },
);

await test(
  "a page changes bones on top of an animation",
  async () => {
    const close = (a, b) => Math.max(...a.map((value, i) => Math.abs(value - b[i]))) < 1e-5;
    const pause = await oxivrm.loadMotion("/dance.vrma");
    avatar.play(pause, { fade: 0, speed: 0, from: 1 });
    run(2);
    const played = [...avatar.boneRotation("rightUpperArm")];
    const hips = [...avatar.hipsPosition];
    const hand = avatar.bonePosition("rightHand");
    const seen = [];
    const change = () => {
      seen.push(close(avatar.boneRotation("rightUpperArm"), played) && close(avatar.hipsPosition, hips));
      avatar.adjustBone("rightUpperArm", 0, 0, 0, 1);
      avatar.adjustBone("rightUpperArm", 0, 0, Math.SQRT1_2, Math.SQRT1_2);
      avatar.adjustHips(hips[0], hips[1] - 0.1, hips[2]);
    };
    for (let i = 0; i < 3; i++) viewer.frame(1 / 60, change);
    const moved = avatar.bonePosition("rightHand");
    viewer.frame(1 / 60);
    const found = { seen, raised: moved[1] - hand[1], back: close(avatar.boneRotation("rightUpperArm"), played) };
    found.hips = close(avatar.hipsPosition, hips);
    avatar.stop(0, 0);
    // The same for a bone that no animation moves.
    run(2);
    const rest = [...avatar.boneRotation("neck")];
    viewer.frame(1 / 60, () => avatar.adjustBone("neck", 0, 1, 0, 0));
    run(1);
    found.rest = close(avatar.boneRotation("neck"), rest);
    try { avatar.adjustBone("tail", 0, 0, 0, 1); } catch (error) { found.message = error.message; }
    return found;
  },
  (found) => {
    assert.deepEqual(found.seen, [true, true, true]);
    assert.ok(Math.abs(found.raised) > 0.1 && found.back && found.hips && found.rest && found.message);
  },
);

await test(
  "notes in animations, and when they start over or end",
  async () => {
    const motion = oxivrm.Motion.empty();
    motion.setBone("head", [0, 0.5], [0, 0, 0, 1, 0, 0, 0, 1]);
    const none = motion.extras;
    motion.extras = { steps: [0.1, 0.4], tag: "wälk" };
    const again = await oxivrm.loadMotion(motion.toVrma());
    const events = [];
    const count = (frames) => {
      for (let i = 0; i < frames; i++) {
        run(1);
        events.push(...avatar.events.map(({ layer, kind }) => `${layer} ${kind}`));
      }
    };
    avatar.play(again, { fade: 0 });
    count(70);
    avatar.play(again, { fade: 0, repeat: "hold", layer: 1 });
    avatar.stop(0, 0);
    count(40);
    avatar.stop(1, 0);
    run(1);
    motion.extras = undefined;
    return { none, extras: again.extras, events, cleared: motion.extras };
  },
  (found) => {
    assert.deepEqual(found.extras, { steps: [0.1, 0.4], tag: "wälk" });
    assert.deepEqual([found.none, found.cleared], [undefined, undefined]);
    assert.deepEqual(found.events, ["0 looped", "0 looped", "1 ended"]);
  },
);

await test(
  "hair and clothes swing as the page wants, and can be held",
  () => {
    const names = avatar.swingingBones;
    const swing = avatar.getSwing(names[0]);
    const before = look();
    const found = { names: names.length, keys: Object.keys(swing).length, none: avatar.getSwing("nothing") };
    // Everything floats up.
    avatar.setSwing({ gravity: 3, gravityDirection: [0, 1, 0], stiffness: 0 });
    run(90);
    found.floating = changes(before, look("floating"));
    found.all = names.every((name) => avatar.getSwing(name).gravity === 3);
    avatar.setSwing({ gravity: 0.5 }, names[0]);
    found.some = names.filter((name) => avatar.getSwing(name).gravity === 0.5).length;
    found.wrong = avatar.setSwing({ gravity: 1 }, "nothing");
    avatar.setSwing(swing);
    run(120);

    const at = avatar.bonePosition("head");
    const near = avatar.nearestStrand(at[0], at[1], at[2] - 0.2);
    found.near = typeof near.strand === "number" && names.includes(near.bone) && near.distance < 1;
    const calm = look();
    avatar.holdStrand(near.strand, at[0] + 0.5, at[1] + 0.2, at[2]);
    run(60);
    found.held = changes(calm, look("held"));
    avatar.dropStrand(near.strand);
    avatar.dropStrand(99999);
    avatar.holdStrand(99999, 0, 0, 0);
    run(180);
    const after = look();
    found.dropped = changes(calm, after);
    avatar.push(at[0], at[1], at[2], 1, 6, 0, 0);
    run(4);
    found.pushed = changes(after, look("pushed"));
    run(180);
    return found;
  },
  (found) => {
    assert.ok(found.names > 5 && found.keys === 6 && found.none === undefined && found.wrong === false);
    assert.ok(found.all && found.some >= 1 && found.some < found.names && found.near);
    assert.ok(found.floating > 30 && found.held > 5 && found.dropped < found.held && found.pushed > 5);
  },
);

await test(
  "the style changes in parts",
  () => {
    const before = look();
    const found = {};
    const styles = {
      body: { bodyShadow: { color: [0.1, 0.1, 0.4], softness: 0.03 } },
      film: { film: 1.2 },
      hard: { shadows: false, extras: false },
      outline: { outlinePixels: [4, 8] },
      glow: { glow: 1, glowThreshold: 0.3 },
      plain: { from: "plain" },
    };
    for (const [name, style] of Object.entries(styles)) {
      viewer.setStyle(style);
      found[name] = changes(before, look(`style-${name}`));
      viewer.setStyle({ from: "default" });
    }
    viewer.setStyle({ bodyShadow: true, film: true });
    look();
    viewer.setStyle({ bodyShadow: false, film: false });
    found.back = changes(before, look());
    const messages = [{ from: "mine" }, { outlinePixels: [1] }].map((style) => {
      try { viewer.setStyle(style); } catch (error) { return error.message; }
    });
    return { ...found, messages };
  },
  ({ back, messages, ...found }) => {
    assert.ok(back < 5 && Object.values(found).every((count) => count > 20));
    assert.deepEqual(messages, ["mine is not a style", "outlinePixels needs the thinnest and the thickest"]);
  },
);

await test(
  "a page draws behind and in front of the avatar",
  () => {
    if (webgl) {
      viewer.setLayers();
      try { viewer.setLayers({}); } catch (error) { return { refused: error.message, graphics: viewer.graphics }; }
    }
    const before = look();
    let made;
    /** Fills a part of the picture, at a distance where the avatar is or in front of it. */
    const fill = ({ device, queue, color, depth, samples, colorFormat, depthFormat, viewProjection }, z, paint) => {
      if (made?.device !== device) {
        const module = device.createShaderModule({ code: `
          struct Settings { view: mat4x4f, color: vec4f, z: vec4f }
          @group(0) @binding(0) var<uniform> settings: Settings;
          @vertex fn corner(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
            let at = vec2f(f32(i % 2u), f32(i / 2u)) * 1.2 - vec2f(1.2, 0.0);
            return settings.view * vec4f(at, settings.z.x, 1.0);
          }
          @fragment fn paint() -> @location(0) vec4f { return settings.color; }` });
        const pipeline = device.createRenderPipeline({
          layout: "auto",
          vertex: { module },
          fragment: { module, targets: [{ format: colorFormat }] },
          primitive: { topology: "triangle-strip" },
          depthStencil: { format: depthFormat, depthWriteEnabled: true, depthCompare: "greater-equal" },
          multisample: { count: samples },
        });
        made = { device, pipeline };
      }
      const buffer = device.createBuffer({ size: 96, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
      queue.writeBuffer(buffer, 0, new Float32Array([...viewProjection, ...paint, z, 0, 0, 0]));
      const entries = [{ binding: 0, resource: { buffer } }];
      const encoder = device.createCommandEncoder();
      const pass = encoder.beginRenderPass({
        colorAttachments: [{ view: color, loadOp: "load", storeOp: "store" }],
        depthStencilAttachment: { view: depth, depthLoadOp: "load", depthStoreOp: "store" },
      });
      pass.setPipeline(made.pipeline);
      pass.setBindGroup(0, device.createBindGroup({ layout: made.pipeline.getBindGroupLayout(0), entries }));
      pass.draw(4);
      pass.end();
      queue.submit([encoder.finish()]);
    };
    const [green, red] = [[0, 0.5, 0, 1], [0.5, 0, 0, 1]];
    /** How many points are green and red. The avatar covers some of what is behind it. */
    const count = (name) => {
      const found = [0, 0];
      const points = look(name);
      for (let i = 0; i < points.length; i += 4) {
        const [r, g, b] = points.slice(i, i + 3);
        if (g > 100 && r < 40 && b < 40) found[0]++;
        if (r > 100 && g < 40 && b < 40) found[1]++;
      }
      return found;
    };
    const found = {};
    viewer.setLayers({ behind: (layer) => fill(layer, -1, green) });
    found.behind = count("layer-behind");
    viewer.setLayers({ front: (layer) => fill(layer, -1, green) });
    found.frontButFar = count("layer-front-far");
    viewer.setLayers({ front: (layer) => fill(layer, 1, red), behind: (layer) => fill(layer, -1, green) });
    found.both = count("layer-both");
    let asked;
    viewer.setLayers({ front: () => { asked = avatar.bonePosition("head").length; throw new Error("mine"); } });
    try { look(); } catch (error) { found.message = error.message; }
    viewer.setLayers();
    return { ...found, asked, off: changes(before, look()) };
  },
  ({ behind, frontButFar, both, message, asked, off, refused, graphics }) => {
    if (webgl) return assert.ok(graphics === "webgl" && refused.includes("need WebGPU"));
    assert.ok(behind[0] > 500 && behind[1] === 0 && Math.abs(behind[0] - frontButFar[0]) < 100);
    assert.ok(both[1] > behind[0] && both[0] < behind[0]);
    assert.deepEqual([message, asked, off], ["mine", 3, 0]);
  },
);

await test(
  "movement is recorded",
  () => {
    avatar.startRecording();
    avatar.setExpression("happy", 1, 0);
    run(61);
    avatar.setExpression("happy", 0, 0);
    const motion = avatar.stopRecording();
    return { seconds: motion.duration, bytes: motion.toVrma().length, twice: avatar.stopRecording() };
  },
  (found) => assert.ok(Math.abs(found.seconds - 1) < 0.01 && found.bytes > 1000 && found.twice === undefined),
);

await test(
  "shapes of the face move on their own and as new expressions",
  () => {
    viewer.setCamera(0, avatar.height * 0.85, 0.9, 0, avatar.height * 0.85, 0);
    const before = look();
    const name = avatar.morphs.find((morph) => {
      avatar.setMorph(morph, 1);
      const moved = changes(before, look()) > 20;
      avatar.setMorph(morph);
      return moved;
    });
    avatar.addExpression("mine", { [name]: 1 });
    avatar.setExpression("mine", 1, 0);
    const mine = changes(before, look("face"));
    avatar.setExpression("mine", 0, 0);
    viewer.setCamera(0, 0.9, 4, 0, 0.8, 0);
    return { name, mine, known: avatar.expressions.includes("mine"), wrong: avatar.setMorph("nothing", 1) };
  },
  (found) => assert.ok(found.name && found.mine > 20 && found.known && !found.wrong),
);

await test(
  "a face can take away all or a part of a blink",
  () => {
    viewer.setCamera(0, avatar.height * 0.85, 0.9, 0, avatar.height * 0.85, 0);
    const open = look();
    avatar.addExpression("calm", {});
    avatar.setExpression("calm", 1, 0);
    avatar.setExpression("blink", 1, 0);
    const closed = changes(open, look());
    avatar.setOverride("calm", "blink", 0.5);
    const part = changes(open, look());
    avatar.setOverride("calm", "blink", 1);
    const none = changes(open, look());
    avatar.releaseExpression("blink", 0);
    avatar.releaseExpression("calm", 0);
    viewer.setCamera(0, 0.9, 4, 0, 0.8, 0);
    return { closed, part, none, known: avatar.setOverride("nothing", "blink", 1) };
  },
  (found) => assert.ok(found.closed > found.part && found.part > 0 && found.none === 0 && !found.known),
);

await test(
  "a hand reaches a point and lets go",
  () => {
    avatar.plantFeet(true);
    const [x, y, z] = avatar.bonePosition("leftUpperArm");
    avatar.reach("leftHand", x, y, z + avatar.height * 0.2, 0.3);
    run(120);
    const near = avatar.reachDistance("leftHand");
    look("reach");
    avatar.reachSurface("leftHand", x, y - 0.1, z + avatar.height * 0.2, 0, 1, 0, 0, 0, 1);
    avatar.keepReaching("leftHand", x, y - 0.1, z + avatar.height * 0.2);
    run(60);
    avatar.stopReaching("leftHand", 0.1);
    run(60);
    avatar.plantFeet(false);
    return { near, after: avatar.reachDistance("leftHand") };
  },
  (found) => assert.ok(found.near < 0.03 && found.after === undefined),
);

await test(
  "a room and a thing to hold",
  async () => {
    const before = look();
    window.room = await viewer.loadProp("/room.glb");
    window.stick = await viewer.loadProp("/stick.glb");
    const shown = look("room");
    const found = { parts: room.parts, animations: room.animations, room: changes(before, shown) };
    stick.hold(avatar, "rightHand");
    const held = look("stick");
    found.held = changes(shown, held);
    room.showPart("table", false);
    found.hidden = changes(held, look());
    room.play("lift", 1, "hold");
    run(60);
    found.lifted = changes(held, look("lift")) - found.hidden;
    room.stop("lift");
    const placed = look();
    room.place(0, 0, -1, 0.5);
    found.placed = changes(placed, look());
    room.place(0, 0, 0);
    stick.fixTo(avatar, "head");
    stick.wear(avatar);
    found.worn = changes(placed, look("hat"));
    stick.letGo();
    stick.hold(avatar, "rightHand");
    try { room.showPart("roof", true); } catch (error) { found.message = error.message; }
    return found;
  },
  (found) => {
    assert.deepEqual(found.parts, ["floor", "table", "lid"]);
    assert.deepEqual(found.animations, ["lift"]);
    assert.ok(found.room > 1000 && found.held > 5 && found.hidden > 100 && found.placed > 200 && found.worn > 5);
    assert.ok(found.lifted > 20);
    assert.equal(found.message, "there is no part roof");
  },
);

await test(
  "light of its own, lamps of a room, and swinging hair as lines",
  () => {
    const before = look();
    viewer.setLighting({ from: "night", color: "#ff0000", lamps: [{ position: [1, 1, 1], color: [0, 2, 0] }] });
    const own = changes(before, look("light"));
    viewer.setLighting("studio");
    const same = changes(before, look());
    viewer.useLampsOf(room, 2);
    const lamps = changes(before, look("lamps"));
    viewer.useLampsOf();
    const spot = { position: [2, 2.5, 2], toward: [0, 1, 0], angle: 30, color: [2, 2, 2] };
    viewer.setLighting({ from: "night", lamps: [spot] });
    const bright = look("spot");
    viewer.setLampShadows(true);
    const shadows = changes(bright, look("lamp-shadows"));
    viewer.setLampShadows(false);
    viewer.setLighting("studio");
    avatar.showPhysics(true);
    const lines = changes(before, look("lines"));
    avatar.showPhysics(false);
    let message;
    try { viewer.setLighting({ lamps: [{}] }); } catch (error) { message = error.message; }
    return { own, same, lamps, shadows, lines, off: changes(before, look()), message };
  },
  (found) => {
    assert.ok(found.own > 1000 && found.lamps > 1000 && found.lines > 20 && found.shadows > 50);
    assert.ok(found.same < 20 && found.off < 20);
    assert.equal(found.message, "a lamp needs a position or a direction");
  },
);

await test(
  "reflections, and a camera without perspective",
  async () => {
    const before = look();
    await viewer.setReflections("studio");
    const studio = changes(before, look("studio"));
    const red = new OffscreenCanvas(64, 32);
    const context = red.getContext("2d");
    context.fillStyle = "#ff0000";
    context.fillRect(0, 0, 64, 32);
    await viewer.setReflections(await red.convertToBlob(), { brightness: 2 });
    const panorama = changes(before, look("panorama"));
    await viewer.setReflections();
    const off = changes(before, look());
    viewer.setFlatCamera(2, 2, 4, 0, 0.8, 0, 2.5);
    const flat = changes(before, look("flat"));
    viewer.setCamera(0, 0.9, 4, 0, 0.8, 0);
    return { studio, panorama, off, flat, back: changes(before, look()) };
  },
  (found) => assert.ok(found.studio > 20 && found.panorama > 200 && !found.off && found.flat > 1000 && !found.back),
);

await test(
  "the picture from the eyes of an avatar",
  () => {
    const before = look();
    viewer.setFirstPerson(avatar, 80);
    const inside = changes(before, look("eyes"));
    viewer.setFirstPerson();
    return { inside, back: changes(before, look()) };
  },
  (found) => assert.ok(found.inside > 1000 && found.back < 20),
);

await test(
  "lip sync with a recording and with what is playing",
  async () => {
    const speech = await oxivrm.loadSpeech("/speech.wav");
    const most = Math.max(...speech.shapeAt(0.65));

    viewer.setCamera(0, avatar.height * 0.85, 0.9, 0, avatar.height * 0.85, 0);
    const before = look();
    for (let i = 0; i < 30; i++) {
      avatar.speakAlong(speech, 0.6);
      run(1);
    }
    const along = changes(before, look("speech"));
    run(60);
    const closed = changes(before, look());

    const live = new AudioContext();
    const sound = await live.decodeAudioData(await (await fetch("/speech.wav")).arrayBuffer());
    const player = new AudioBufferSourceNode(live, { buffer: sound, loop: true });
    const stop = avatar.listen(player);
    player.connect(live.destination);
    player.start();
    let playing = 0;
    for (let i = 0; i < 60; i++) {
      await new Promise((resolve) => setTimeout(resolve, 25));
      playing = Math.max(playing, changes(before, look()));
    }
    stop();
    stop();
    run(60);
    const after = changes(before, look());
    await live.close();
    viewer.setCamera(0, 0.9, 4, 0, 0.8, 0);
    return { most, along, closed, playing, after };
  },
  (found) => assert.ok(found.most > 0.2 && found.along > 5 && found.closed < 5 && found.playing > 5 && found.after < 5),
);

await test(
  "a compressed avatar from another site loads",
  async (port) => {
    const shares = [];
    const progress = (share) => shares.push(share);
    const other = await viewer.load(`http://localhost:${port}/`, { progress });
    viewer.remove(other);
    other.free();
    return { last: shares.at(-1), rises: shares.every((share, i) => i === 0 || share >= shares[i - 1]) };
  },
  (found) => assert.deepEqual(found, { last: 1, rises: true }),
  port,
);

// With WebGL, what was on the graphics card before a reset is still freed and filled for a moment.
if (webgl) harmless = /object does not belong to this context|no texture bound to target|GPU stall due to ReadPixels/;
await test(
  "everything comes back after the graphics card was reset",
  async () => {
    const recovered = async (test) => {
      const start = performance.now();
      while (!test() && performance.now() - start < 20000) {
        await new Promise((resolve) => setTimeout(resolve, 30));
        run(1);
      }
      return test();
    };
    const visible = () => avatar.gpuBytes > 0 && room.gpuBytes > 0 && stick.gpuBytes > 0;
    avatar.setExpression("happy", 1, 0);
    run(30);
    const before = look();
    const devices = new Set();
    if (!webgl) viewer.setLayers({ front: (layer) => devices.add(layer.device) });
    look();
    reset();
    await recovered(() => !visible());
    const back = await recovered(visible);
    const same = changes(before, look("reset"));
    viewer.setLayers();
    const events = [];
    for (const event of ["lost", "restored", "gaveUp"]) viewer.on(event, () => events.push(event));
    const stopped = [];
    viewer.on("lost", () => stopped.push("lost"))();
    // Also in the middle of loading.
    const loading = viewer.load("/avatar.vrm");
    await new Promise((resolve) => setTimeout(resolve, 60));
    reset();
    let other;
    loading.then((loaded) => (other = loaded));
    const loaded = (await recovered(() => other && visible())) !== false;
    other.place(0.8, 0, 0);
    const two = changes(before, look("reset-two"));
    viewer.remove(other);
    other.free();
    await recovered(() => events.length > 1);
    return { back, events, stopped: stopped.length, devices: devices.size, same, loaded, two, removed: changes(before, look()) };
  },
  (found) => {
    assert.deepEqual([found.events, found.stopped], [["lost", "restored"], 0]);
    assert.ok(found.back && found.devices === (webgl ? 0 : 2) && found.same < 30 && found.loaded && found.two > 200 && found.removed < 30);
  },
);

// Last, because it makes viewers of its own, with other devices than the tests above use.
await test(
  "the graphics card or web workers prepare images",
  async () => {
    const { copyExternalImageToTexture } = GPUQueue.prototype;
    let sent = 0;
    GPUQueue.prototype.copyExternalImageToTexture = function (...settings) {
      sent++;
      return copyExternalImageToTexture.apply(this, settings);
    };
    // The software renderer claims to be a graphics card meanwhile.
    const info = GPUAdapterInfo.prototype;
    const honest = Object.getOwnPropertyDescriptor(info, "isFallbackAdapter");
    Object.defineProperty(info, "isFallbackAdapter", { get: () => false, configurable: true });
    const found = {};
    for (const images of ["gpu", "workers", "mine"]) {
      sent = 0;
      try {
        const other = await oxivrm.createViewer(document.createElement("canvas"), { images });
        const avatar = await other.load("/avatar.vrm");
        found[images] = [sent > 0, avatar.warnings.length];
        other.free();
      } catch (error) {
        found[images] = error.message;
      }
    }
    GPUQueue.prototype.copyExternalImageToTexture = copyExternalImageToTexture;
    Object.defineProperty(info, "isFallbackAdapter", honest);
    return found;
  },
  (found) => {
    // With WebGL the graphics card cannot do that.
    assert.equal(found.gpu[0], !webgl);
    assert.deepEqual(found.workers, [false, found.gpu[1]]);
    assert.equal(found.mine, "mine cannot prepare images");
  },
);

await test(
  "errors have codes",
  async () => {
    const code = async (work) => {
      try {
        await work();
      } catch (error) {
        return [error.code, error instanceof Error, error.message.length > 10];
      }
    };
    const { getContext } = HTMLCanvasElement.prototype;
    HTMLCanvasElement.prototype.getContext = () => null;
    const noGpu = await code(() => oxivrm.createViewer(document.createElement("canvas")));
    HTMLCanvasElement.prototype.getContext = getContext;
    return {
      noGpu,
      missing: await code(() => viewer.load("/nothing.vrm")),
      unreachable: await code(() => viewer.load("http://localhost:9/a.vrm")),
      missingEarly: await code(() => viewer.load(fetch("/nothing.vrm"))),
      unreachableEarly: await code(() => viewer.load(fetch("http://localhost:9/a.vrm"))),
      avatar: await code(() => viewer.load(new Blob(["Hello"]))),
      prop: await code(() => viewer.loadProp(new Blob(["Hello"]))),
      motion: await code(() => oxivrm.loadMotion("/speech.wav")),
      speech: await code(() => oxivrm.loadSpeech("/room.glb")),
      picture: await code(() => viewer.setReflections("/room.glb")),
      call: await code(() => viewer.setLighting("purple")),
    };
  },
  ({ call, noGpu, missing, unreachable, missingEarly, unreachableEarly, ...files }) => {
    assert.deepEqual(noGpu, ["no-gpu", true, true]);
    for (const found of [missing, unreachable, missingEarly, unreachableEarly]) assert.deepEqual(found, ["not-found", true, true]);
    for (const [name, found] of Object.entries(files)) assert.deepEqual(found, ["bad-file", true, true], name);
    assert.deepEqual(call, [undefined, true, true]);
    // The browser says so too when a file is missing.
    problems.splice(0, problems.length, ...problems.filter((text) => !/Failed to load resource/.test(text)));
  },
);

await test(
  "a freed viewer gives everything back at once",
  async () => {
    const canvas = document.createElement("canvas");
    const found = {};
    for (const round of [1, 2]) {
      // Other tests also use the newest device.
      const other = await oxivrm.createViewer(canvas);
      const gone = webgl ? undefined : window.device.lost;
      const avatar = await other.load("/avatar.vrm");
      let frames = 0;
      other.run(canvas, () => frames++);
      await new Promise((resolve) => setTimeout(resolve, 100));
      const loading = other.load(fetch("/avatar.vrm")).catch((error) => error.name);
      await new Promise((resolve) => setTimeout(resolve, round * 15));
      other.free();
      other.free();
      const before = frames;
      found[round] = [await loading, (await gone)?.reason, before > 0];
      await new Promise((resolve) => setTimeout(resolve, 100));
      found[round].push(frames - before);
      avatar.free();
    }
    return found;
  },
  (found) => {
    for (const round of [1, 2]) assert.deepEqual(found[round], ["AbortError", webgl ? undefined : "destroyed", true, 0]);
  },
);

await test(
  "what the graphics card refuses becomes an error, or is done in another way",
  async () => {
    const info = GPUAdapterInfo.prototype;
    const honest = Object.getOwnPropertyDescriptor(info, "isFallbackAdapter");
    Object.defineProperty(info, "isFallbackAdapter", { get: () => false, configurable: true });
    const { copyExternalImageToTexture } = GPUQueue.prototype;
    const { createTexture } = GPUDevice.prototype;
    const found = {};
    const other = await oxivrm.createViewer(document.createElement("canvas"));
    let copies = 0;
    GPUQueue.prototype.copyExternalImageToTexture = function (...settings) {
      if (copies++ % 3 === 0) throw new DOMException("Failed to copy content from external image", "OperationError");
      return copyExternalImageToTexture.apply(this, settings);
    };
    try {
      const avatar = await other.load("/avatar.vrm");
      found.copied = [copies > 3, avatar.warnings.length];
    } catch (error) {
      found.copied = error.message;
    }
    GPUQueue.prototype.copyExternalImageToTexture = copyExternalImageToTexture;
    let made = 0;
    // One texture of 137 GB. Something else may have it as well, so only the last avatar gets it.
    GPUDevice.prototype.createTexture = function (settings) {
      if (settings.label !== "oxivrm texture" || ++made !== 5) return createTexture.call(this, settings);
      return createTexture.call(this, { ...settings, size: [8192, 8192, 256], mipLevelCount: 1, format: "rgba16float" });
    };
    found.memory = await other.load("/avatar.vrm").then(() => "loaded", (error) => error.code);
    GPUDevice.prototype.createTexture = createTexture;
    Object.defineProperty(info, "isFallbackAdapter", honest);
    try {
      other.frame(0);
      found.again = (await other.load("/avatar.vrm")).warnings.length;
      other.frame(0);
      other.free();
      found.freed = true;
    } catch (error) {
      found.freed = error.message;
    }
    return found;
  },
  (found) => {
    // With WebGL the graphics card does not read images.
    if (!webgl) assert.deepEqual([found.copied, found.memory], [[true, 0], "out-of-memory"]);
    assert.deepEqual([found.again, found.freed], [0, true]);
    // What the browser says about the texture that is too large.
    const expected = /Allocation size too large|due to a previous error|Failed to allocate/;
    problems.splice(0, problems.length, ...problems.filter((problem) => !expected.test(problem)));
  },
);

await test(
  "a page can change avatars while it draws, and the canvas can be too large",
  async () => {
    const canvas = document.createElement("canvas");
    const other = await oxivrm.createViewer(canvas);
    const [avatar, room] = [await other.load(fetch("/avatar.vrm")), await other.loadProp("/room.glb")];
    let calls = 0;
    const behind = () => {
      calls++;
      avatar.place(0.1, 0, 0);
      avatar.setExpression("happy", 1);
      room.showPart("lid", false);
    };
    try {
      other.setLayers({ behind });
    } catch {
      // Not with WebGL.
    }
    canvas.width = 40000;
    canvas.height = 100;
    let message;
    try {
      for (const _ of [1, 2]) other.frame(0.01);
      avatar.free();
      other.free();
    } catch (error) {
      message = error.message;
    }
    return { calls, message, width: canvas.width };
  },
  (found) => {
    assert.equal(found.calls, webgl ? 0 : 2);
    assert.ok(!found.message && found.width > 100 && found.width < 40000);
  },
);

if (pictures) {
  for (const [name, url] of Object.entries(await page.evaluate(() => window.pictures ?? {}))) {
    writeFileSync(join(pictures, `${name}.png`), Buffer.from(url.split(",")[1], "base64"));
  }
}
await browser.close();
elsewhere.close();
process.exitCode = failed ? 1 : 0;
