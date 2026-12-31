// Uses every part of dist/ from a page in a real Chrome: rooms and things to hold, layered
// animations, recording, feet and hands, clicks, lip sync, light, first person, and what happens when
// the graphics card is reset. `node tests/parts.mjs [--pictures folder] [--webgl]`. Needs a build with
// every feature. With --webgl, there is no graphics card for WebGPU. CHROME is the path of the browser.
// For other browsers see driver.mjs; one that does not know WebGPU needs --webgl.
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";
import { chromium } from "playwright-core";
import { open } from "./driver.mjs";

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

/** The small tube of tools/packed-samples, with a picture in a KTX2 file or its plain pixels. */
function tube(name, picture) {
  const file = readFileSync(join(here, "../../oxivrm/tests/packed", name));
  const length = file.readUInt32LE(12);
  const json = JSON.parse(file.subarray(20, 20 + length));
  const image = readFileSync(join(here, "../../oxivrm-wgpu/tests/packed", picture));
  const bin = Buffer.concat([file.subarray(28 + length), image, Buffer.alloc(-image.length & 3)]);
  json.bufferViews.push({ buffer: 0, byteOffset: file.length - 28 - length, byteLength: image.length });
  json.images = [{ bufferView: json.bufferViews.length - 1, mimeType: "image/ktx2" }];
  json.textures = [{ extensions: { KHR_texture_basisu: { source: 0 } } }];
  json.materials = [{ doubleSided: true, pbrMetallicRoughness: { baseColorTexture: { index: 0 }, metallicFactor: 0 } }];
  json.meshes[0].primitives[0].material = 0;
  json.buffers[0].byteLength = bin.length;
  const text = Buffer.from(JSON.stringify(json));
  const padded = Buffer.concat([text, Buffer.alloc(-text.length & 3, " ")]);
  const word = (...values) => Buffer.from(new Uint32Array(values).buffer);
  const size = 28 + padded.length + bin.length;
  return Buffer.concat([word(0x46546c67, 2, size, padded.length, 0x4e4f534a), padded, word(bin.length, 0x004e4942), bin]);
}

/** A BVH recording of one second, in which the left arm goes down. */
function capture() {
  const limb = (side, x) => `
    JOINT ${side}Shoulder { OFFSET ${x * 0.05} 0.2 0 CHANNELS 3 Zrotation Yrotation Xrotation
      JOINT ${side}Arm { OFFSET ${x * 0.12} 0 0 CHANNELS 3 Zrotation Yrotation Xrotation
        JOINT ${side}ForeArm { OFFSET ${x * 0.28} 0 0 CHANNELS 3 Zrotation Yrotation Xrotation
          JOINT ${side}Hand { OFFSET ${x * 0.25} 0 0 CHANNELS 3 Zrotation Yrotation Xrotation
            End Site { OFFSET ${x * 0.1} 0 0 } } } } }`;
  const leg = (side, x) => `
    JOINT ${side}UpLeg { OFFSET ${x * 0.1} -0.05 0 CHANNELS 3 Zrotation Yrotation Xrotation
      JOINT ${side}Leg { OFFSET 0 -0.42 0 CHANNELS 3 Zrotation Yrotation Xrotation
        JOINT ${side}Foot { OFFSET 0 -0.42 0 CHANNELS 3 Zrotation Yrotation Xrotation
          End Site { OFFSET 0 -0.05 0.12 } } } }`;
  const tree = `HIERARCHY
    ROOT Hips { OFFSET 0 0.95 0 CHANNELS 6 Xposition Yposition Zposition Zrotation Yrotation Xrotation
      JOINT Spine { OFFSET 0 0.15 0 CHANNELS 3 Zrotation Yrotation Xrotation${limb("Left", 1)}${limb("Right", -1)}
        JOINT Neck { OFFSET 0 0.3 0 CHANNELS 3 Zrotation Yrotation Xrotation
          JOINT Head { OFFSET 0 0.1 0 CHANNELS 3 Zrotation Yrotation Xrotation End Site { OFFSET 0 0.15 0 } } } }
      ${leg("Left", 1)}${leg("Right", -1)}
    }`;
  const joints = tree.match(/JOINT/g).length;
  const frame = (arm) => ["0 0.95 0 0 0 0", ...Array.from({ length: joints }, (_, i) => (i === 2 ? `${arm} 0 0` : "0 0 0"))].join(" ");
  // Braces need lines of their own.
  return `${tree.replace(/[{}]/g, "\n$&\n").replace(/(CHANNELS|JOINT|End Site)/g, "\n$1")}\nMOTION\nFrames: 2\nFrame Time: 1.0\n${frame(0)}\n${frame(-60)}\n`;
}

const samples = join(here, "../../../avatars");
const served = {
  "/": ["text/html", '<!doctype html><canvas id="canvas" width="360" height="480" style="width:360px;height:480px">'],
  "/room.glb": ["model/gltf-binary", boxes([["floor", [0, -0.05, 0], [6, 0.1, 6]], ["table", [0.8, 0.35, 0], [0.5, 0.7, 0.5]], ["lid", [-0.8, 0.5, 0], [0.4, 0.1, 0.4]]], [0, 1.5, 1])],
  "/stick.glb": ["model/gltf-binary", boxes([["stick", [0, 0.1, 0], [0.03, 0.5, 0.03]]])],
  "/speech.wav": ["audio/wav", voice()],
  ...Object.fromEntries(
    ["draco", "draco.plain", "meshopt", "meshopt.plain"].map((name) => [`/${name}.glb`, ["model/gltf-binary", tube(`${name}.glb`, "small.ktx2")]]),
  ),
  "/avatar.vrm": ["model/gltf-binary", readFileSync(join(samples, "sample-a.vrm"))],
  "/somebody.unitypackage": ["application/octet-stream", readFileSync(join(here, "somebody.unitypackage"))],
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

/** The type and the content of a file of the page. */
function answer(path) {
  if (served[path]) return served[path];
  if (path.startsWith("/dist/")) return [kinds[path.split(".").pop()], readFileSync(join(here, "..", path))];
}
const problems = [];
/** What the browser may say without anything being wrong. */
let harmless = /GPU stall due to ReadPixels/;

async function chrome() {
  const args = ["--enable-unsafe-webgpu", "--use-webgpu-adapter=swiftshader", "--enable-features=Vulkan"];
  args.push("--use-angle=swiftshader", "--use-vulkan=swiftshader", "--autoplay-policy=no-user-gesture-required");
  // The page itself comes from this test and not from the network, so the browser would ask first.
  args.push("--disable-features=LocalNetworkAccessChecks");
  const browser = await chromium.launch({ executablePath: process.env.CHROME ?? "/usr/bin/google-chrome", args });
  const page = await browser.newPage();
  if (webgl) await page.addInitScript({ path: join(here, "slow-programs.js") });
  page.on("console", (m) => ["error", "warning"].includes(m.type()) && problems.push(m.text()));
  page.on("pageerror", (e) => problems.push(e.message));
  await page.route("**", (route) => {
    const { pathname, port: asked } = new URL(route.request().url());
    if (asked === `${port}`) return route.continue();
    const [contentType, body] = answer(pathname) ?? [];
    route.fulfill(body ? { contentType, body } : { status: 404 });
  });
  return { name: "Chrome", goto: () => page.goto("http://localhost/"), evaluate: (...all) => page.evaluate(...all), close: () => browser.close() };
}
const page = await (process.env.DRIVER ? open(answer, problems) : chrome());
console.log(`in ${page.name}`);
const pictureSets = [];
/** Opens the page anew, with a viewer. */
const start = async () => {
  await page.goto();
  await page.evaluate(async (webgl) => {
    window.webgl = webgl;
    if (navigator.gpu) {
      const { requestDevice } = GPUAdapter.prototype;
      GPUAdapter.prototype.requestDevice = async function (...args) {
        return (window.device = await requestDevice.apply(this, args));
      };
      if (webgl) GPU.prototype.requestAdapter = async () => null;
    }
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
};
const keepPictures = async () => pictureSets.push(await page.evaluate(() => window.pictures ?? {}));
await start();

let failed = 0;
/** `check` looks at what `inPage` returns. The browser may only complain about what is `expected`. */
async function test(name, inPage, check, argument, expected) {
  let found;
  try {
    found = await page.evaluate(inPage, argument);
    check(found);
    assert.deepEqual(problems.filter((text) => !harmless.test(text) && !expected?.test(text)), []);
    console.log(`ok     ${name}: ${JSON.stringify(found)}`);
  } catch (error) {
    failed++;
    console.log(`FAILED ${name}: ${error.message.split("\n").slice(0, 40).join(" ")} ${JSON.stringify(found) ?? ""}`);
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

if (!webgl) {
  await test(
    "memory of the graphics card comes back when sizes change and avatars go",
    async () => {
      const kept = new Set();
      const originals = [];
      const change = (type, name, wrap) => {
        const original = type.prototype[name];
        originals.push(() => (type.prototype[name] = original));
        type.prototype[name] = wrap(original);
      };
      for (const name of ["createTexture", "createBuffer"]) {
        change(GPUDevice, name, (make) => function (...all) {
          const made = make.apply(this, all);
          kept.add(made);
          return made;
        });
      }
      for (const type of [GPUTexture, GPUBuffer]) {
        change(type, "destroy", (destroy) => function () {
          kept.delete(this);
          destroy.call(this);
        });
      }
      /** Draws, and waits until the browser has given back what is not needed any more. */
      const settled = async () => {
        viewer.frame(1 / 60);
        await device.queue.onSubmittedWorkDone();
        await new Promise((resolve) => setTimeout(resolve, 100));
        return kept.size;
      };
      const resize = async () => {
        for (let i = 0; i < 12; i++) {
          [canvas.width, canvas.height] = [60 + i, 80 + i];
          viewer.frame(1 / 60);
        }
        return settled();
      };
      const sizes = [await resize(), await resize()];
      const other = await viewer.load("/avatar.vrm");
      const two = await settled();
      viewer.remove(other);
      other.free();
      const one = await settled();
      // Again and again, on what looks like a real graphics card, which also prepares the images.
      const info = GPUAdapterInfo.prototype;
      const honest = Object.getOwnPropertyDescriptor(info, "isFallbackAdapter");
      Object.defineProperty(info, "isFallbackAdapter", { get: () => false, configurable: true });
      const real = await oxivrm.createViewer(document.createElement("canvas"));
      if (honest) Object.defineProperty(info, "isFallbackAdapter", honest);
      const after = [];
      for (let i = 0; i < 20; i++) {
        const next = await real.load("/avatar.vrm");
        real.frame(1 / 60);
        real.remove(next);
        next.free();
        await new Promise((resolve) => setTimeout(resolve, 100));
        after.push(kept.size);
      }
      real.free();
      [canvas.width, canvas.height] = [360, 480];
      originals.forEach((restore) => restore());
      return { sizes, two, one, after };
    },
    ({ sizes: [first, second], two, one, after }) => {
      assert.ok(first > 0 && second === first && two > first + 10 && one === first);
      assert.deepEqual([after.length, after.at(-1)], [20, after[0]]);
    },
  );
}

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
  "an animation is cut and stays in place, and the page moves its time",
  () => {
    const { Motion } = oxivrm;
    const walk = Motion.empty();
    const arm = (angle) => [0, 0, Math.sin(angle), Math.cos(angle)];
    walk.setBone("leftUpperArm", [0, 1, 2], [arm(0), arm(0.5), arm(0)].flat());
    walk.setHips([0, 1, 2], [0, 1, 0, 0.1, 1.1, 1, 0, 1, 2]);
    walk.setExpression("happy", [0, 1], [0, 1]);
    const [piece, still, sway] = [walk.cut(0.5, 1.5), walk.inPlace(), walk.inPlace(true)];
    const pose = (motion, time) => {
      avatar.play(motion, { fade: 0, repeat: "hold", layer: 3 });
      avatar.setSpeed(0, 3);
      avatar.seek(time, 3);
      viewer.animate(0);
      return [avatar.boneRotation("leftUpperArm")[2], ...avatar.hipsPosition];
    };
    const found = {
      bones: walk.bones,
      expressions: walk.expressions,
      durations: [walk, piece, walk.cut(1.5), still].map(({ duration }) => duration),
      whole: pose(walk, 1),
      piece: pose(piece, 0.5),
      still: pose(still, 1),
      sway: pose(sway, 1),
    };
    try {
      walk.cut(3);
    } catch (error) {
      found.message = error.message;
    }
    avatar.stop(0, 3);
    run(2);
    for (const motion of [walk, piece, still, sway]) motion.free();
    return found;
  },
  ({ bones, expressions, durations, whole, piece, still, sway, message }) => {
    assert.deepEqual([bones, expressions, durations], [["hips", "leftUpperArm"], ["happy"], [2, 1, 0.5, 2]]);
    const near = (one, other) => one.every((value, i) => Math.abs(value - other[i]) < 1e-4);
    assert.ok(Math.abs(whole[0] - Math.sin(0.5)) < 1e-4 && whole[3] > 0.5 && near(whole, piece));
    assert.ok(near(still, [whole[0], 0, whole[2], 0]) && near(sway, [whole[0], whole[1], whole[2], 0]));
    assert.match(message, /there is nothing between 3 and 2 seconds/);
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
    // By the number of a strand, and by a VRM bone.
    const last = names.length - 1;
    avatar.setSwing({ gravity: 0.25 }, last);
    const { swingingNodes, nodeNames, nodeParents } = avatar;
    const below = (top) => [...swingingNodes].map((node) => {
      while (node !== top && node >= 0) node = nodeParents[node];
      return node === top;
    });
    const fits = (gravity, wanted) => names.every((_, i) => (avatar.getSwing(i).gravity === gravity) === wanted[i]);
    found.numbers = [
      names.every((name, i) => name === nodeNames[swingingNodes[i]]),
      fits(0.25, below(swingingNodes[last])),
      avatar.setSwing({ gravity: 0.75 }, "head"),
      avatar.setSwing({}, names.length) || avatar.getSwing(-1) !== undefined,
    ];
    const hair = names.map((_, i) => avatar.getSwing(i).gravity === 0.75);
    const count = hair.filter(Boolean).length;
    found.numbers.push(count > 0 && count < names.length, avatar.colliderCount > 0);
    const place = avatar.bonePosition("hips");
    const nearest = [undefined, "head", last, "nothing"].map((within) => avatar.nearestStrand(...place, within));
    found.within = [nearest[0].distance <= nearest[1].distance, hair[nearest[1].strand], below(swingingNodes[last])[nearest[2].strand], nearest[3] === undefined];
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
    assert.deepEqual(found.numbers, [true, true, true, false, true, true]);
    assert.deepEqual(found.within, [true, true, true, true]);
    assert.ok(found.names > 5 && found.keys === 6 && found.none === undefined && found.wrong === false);
    assert.ok(found.all && found.some >= 1 && found.some < found.names && found.near);
    assert.ok(found.floating > 30 && found.held > 5 && found.dropped < found.held && found.pushed > 5);
  },
);

await test(
  "hair and clothes rest on things, follow a walk calmly, and hang still at once",
  () => {
    const found = {};
    const at = avatar.bonePosition("head");
    /** How far points that move with the avatar are from the closest strands. */
    const spots = [-0.3, 0, 0.3].flatMap((side) => [0.3, 0.6, 0.9, 1.2, 1.5].map((up) => [side, up, -0.3]));
    const measure = (x = 0) => spots.map(([side, up, front]) => avatar.nearestStrand(side + x, up, front).distance);
    const start = measure();
    const away = (x) => Math.max(...measure(x).map((distance, i) => Math.abs(distance - start[i])));
    /** How far strands trail after a second at walking speed. */
    const walk = (settings) => {
      avatar.setSwingMotion(settings);
      for (let i = 1; i <= 60; i++) {
        avatar.place(i * 0.02, 0, 0);
        run(1);
      }
      const trail = away(1.2);
      avatar.place(0, 0, 0);
      avatar.settleSwing();
      run(1);
      return trail;
    };
    [found.walk, found.calm] = [walk({ travel: 1 }), walk({ travel: 0.25 })];
    avatar.setSwingMotion({ travel: 1 });
    found.back = away();

    // Unlike a point of its own, a ball pushes the strand away.
    const center = [at[0], at[1], at[2] - 0.2];
    const radius = avatar.nearestStrand(...center).distance + 0.03;
    avatar.setObstacles([{ center, radius }, { point: [0, -1, 0], normal: [0, 1, 0] }]);
    run(60);
    found.pushed = avatar.nearestStrand(...center).distance > radius - 0.005;
    avatar.setObstacles([]);
    avatar.settleSwing();
    run(1);
    found.free = away();
    const still = look();
    run(60);
    found.still = changes(still, look());
    found.messages = [{ radius: 1 }, { point: [0, 0, 0], normal: [0, 0, 0] }, { center: [0, NaN, 0], radius: 1 }].map((wrong) => {
      try { avatar.setObstacles([wrong]); } catch (error) { return error.message; }
    });
    return found;
  },
  (found) => {
    assert.ok(found.walk > 0.002 && found.calm < found.walk / 2, "walking");
    assert.ok(found.back < 0.002 && found.pushed && found.free < 0.002 && found.still < 10);
    assert.deepEqual(found.messages.map((text) => /needs center|no direction|not finite/.test(text)), [true, true, true]);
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
  "the neck of an avatar can do without the shadows of its head",
  async () => {
    const pictures = [];
    avatar.place(9, 0, 0); // out of the picture
    viewer.setStyle({ bodyShadow: { color: [0, 0, 0] } });
    for (const options of [{}, { neckShadow: 1 }, { neckShadow: 0 }]) {
      const other = await viewer.load("/avatar.vrm", options);
      pictures.push(look(`neck-${options.neckShadow}`));
      viewer.remove(other);
      other.free();
    }
    viewer.setStyle({ bodyShadow: false });
    avatar.place(0, 0, 0);
    return [changes(pictures[0], pictures[1]), changes(pictures[0], pictures[2])];
  },
  ([same, bright]) => assert.ok(same === 0 && bright > 3 && bright < 400),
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
  "two avatars have different faces at once",
  async () => {
    const other = await viewer.load("/avatar.vrm");
    const height = avatar.height * 0.85;
    avatar.place(-0.25, 0, 0);
    other.place(0.25, 0, 0);
    viewer.setCamera(0, height, 1.3, 0, height, 0);
    run(60);
    /** The picture without what is on the other side, or near the middle, where hair may be. */
    const side = (picture, isLeft) => picture.map((value, i) => {
      const x = (i >> 2) % 90;
      return (isLeft ? x < 41 : x > 48) ? value : 0;
    });
    const calm = look();
    const faces = avatar.morphs.filter((morph) => {
      avatar.setMorph(morph, 1);
      const moved = changes(side(calm, true), side(look(), true)) > 10;
      avatar.setMorph(morph);
      return moved;
    });
    const [one, two] = [faces[0], faces.at(-1)];
    /** One picture with these faces, which are calm again afterwards. */
    const show = (left, right, name) => {
      if (left) avatar.setMorph(left, 1);
      if (right) other.setMorph(right, 1);
      const picture = look(name);
      if (left) avatar.setMorph(left);
      if (right) other.setMorph(right);
      return picture;
    };
    const [first, second] = [show(one), show(undefined, two)];
    const both = show(one, two, "faces");
    const swapped = show(two, one);
    const after = look();
    const found = {
      faces: [one, two],
      moved: [changes(side(calm, true), side(both, true)), changes(side(calm, false), side(both, false))],
      wrong: [
        changes(side(first, true), side(both, true)), changes(side(second, false), side(both, false)),
        changes(side(first, false), side(calm, false)), changes(side(second, true), side(calm, true)),
        changes(after, calm),
      ],
      swapped: [changes(side(swapped, true), side(both, true)), changes(side(swapped, false), side(both, false))],
    };
    viewer.remove(other);
    other.free();
    avatar.place(0, 0, 0);
    avatar.settleSwing();
    viewer.setCamera(0, 0.9, 4, 0, 0.8, 0);
    return found;
  },
  ({ faces, moved, wrong, swapped }) => {
    assert.ok(faces[0] !== faces[1] && [...moved, ...swapped].every((count) => count > 5));
    assert.ok(wrong.every((count) => count < 3));
  },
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
    const read = ["mouth", "blink"].map((what) => avatar.getOverride("calm", what));
    const shown = [avatar.getExpression("blink"), avatar.shownExpression("blink")];
    avatar.setExpression("calm", 0.1, 0);
    look();
    shown.push(avatar.shownExpression("blink"));
    avatar.setOverride("calm", "blink", "block");
    look();
    shown.push(avatar.shownExpression("blink"));
    read.push(avatar.getOverride("calm", "blink"), avatar.getOverride("nothing", "blink"), avatar.getExpression("nothing"));
    let message;
    try {
      avatar.setOverride("calm", "blink", "all");
    } catch (error) {
      ({ message } = error);
    }
    avatar.releaseExpression("blink", 0);
    avatar.releaseExpression("calm", 0);
    viewer.setCamera(0, 0.9, 4, 0, 0.8, 0);
    return { closed, part, none, known: avatar.setOverride("nothing", "blink", 1), read, shown, message };
  },
  (found) => {
    assert.ok(found.closed > found.part && found.part > 0 && found.none === 0 && !found.known);
    // undefined becomes null or undefined on the way out of a browser.
    assert.deepEqual(found.read.map((value) => value ?? "none"), [0, 1, "block", "none", "none"]);
    assert.deepEqual(found.shown.map((value) => Math.round(value * 100)), [100, 0, 90, 0]);
    assert.match(found.message, /a number from 0 to 1, or "block"/);
  },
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
  "avatars in Unity packages open",
  async () => {
    const asked = () => performance.getEntriesByType("resource").filter(({ name }) => /oxivrm_unity/.test(name)).length;
    const before = asked();
    const { vrm, name, avatars, notes } = await oxivrm.convertUnity("/somebody.unitypackage", { authors: ["Me"] });
    const found = { before, name, avatars, notes, start: String.fromCharCode(...vrm.subarray(0, 4)) };
    found.author = new TextDecoder().decode(vrm).includes('"authors":["Me"]');
    const direct = await viewer.load("/somebody.unitypackage");
    found.faces = direct.expressions.filter((face) => ["aa", "blink", "happy"].includes(face)).length;
    viewer.remove(direct);
    direct.free();
    const broken = new Uint8Array(await (await fetch("/somebody.unitypackage")).arrayBuffer()).subarray(0, 900);
    found.code = await viewer.load(broken).then(() => "none", ({ code }) => code);
    found.other = await oxivrm.convertUnity("/dance.vrma").then(() => "none", ({ code }) => code);
    return found;
  },
  (found) => {
    assert.deepEqual([found.before, found.name, found.avatars, found.start], [0, "Somebody", ["Somebody"], "glTF"]);
    assert.ok(found.author && found.notes.some((note) => note.includes("License.txt")));
    assert.deepEqual([found.faces, found.code, found.other], [3, "bad-file", "bad-file"]);
  },
);

await test(
  "what reads other animations comes only when it is needed",
  async (bvh) => {
    const loaded = () => performance.getEntriesByType("resource").filter(({ name }) => /oxivrm_(convert|lipsync)/.test(name)).length;
    (await oxivrm.loadMotion("/dance.vrma")).free();
    const before = loaded();
    let refused;
    try {
      new oxivrm.Motion(new TextEncoder().encode(bvh));
    } catch ({ message }) {
      refused = message;
    }
    const [walk, again] = await Promise.all([oxivrm.loadMotion(new Blob([bvh])), oxivrm.loadMotion(new Blob([bvh]))]);
    const found = { refused, before, after: loaded(), duration: walk.duration, bones: walk.bones.length };
    found.same = `${walk.toVrma()}` === `${again.toVrma()}`;
    avatar.play(walk, { fade: 0 });
    run(30);
    found.turned = Math.abs(avatar.boneRotation("leftUpperArm")[2]);
    avatar.stop(0);
    run(1);
    for (const motion of [walk, again]) motion.free();
    return found;
  },
  ({ refused, before, after, duration, bones, same, turned }) => {
    assert.match(refused, /loadMotion\(\)/);
    // The script and the WebAssembly.
    assert.deepEqual([before, after, duration, bones, same], [0, 2, 1, 18, true]);
    assert.ok(turned > 0.1);
  },
  capture(),
);

await test(
  "lip sync with a recording and with what is playing",
  async () => {
    let refused;
    try {
      new oxivrm.Speech(48000);
    } catch ({ message }) {
      refused = message;
    }
    // A mouth that stops before lip sync is there.
    const soon = new AudioContext();
    avatar.listen(new GainNode(soon))();
    await soon.close();
    await oxivrm.prepareSpeech();
    new oxivrm.Speech(48000).free();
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
    const pause = oxivrm.Motion.empty();
    for (const thing of [speech, speech, pause, pause]) thing.free();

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
    return { refused, most, along, closed, playing, after };
  },
  (found) => assert.ok(/prepareSpeech\(\)/.test(found.refused) && found.most > 0.2 && found.along > 5 && found.closed < 5 && found.playing > 5 && found.after < 5),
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

await test(
  "packed files look like others, and a page fetches what unpacks them only then",
  async () => {
    const fetched = () => performance.getEntriesByType("resource").flatMap(({ name }) => /unpack_\w+\.wasm/.exec(name) ?? []).sort();
    const before = fetched();
    viewer.setCamera(0, 0.6, 2, 0, 0.5, 0);
    const empty = look();
    const shown = async (name) => {
      const prop = await viewer.loadProp(`/${name}.glb`);
      const picture = look(name);
      const { warnings } = prop;
      viewer.remove(prop);
      prop.free();
      return { picture, warnings };
    };
    const found = { before, warnings: [] };
    for (const name of ["draco", "meshopt"]) {
      const [packed, plain] = [await shown(name), await shown(`${name}.plain`)];
      found.warnings.push(...packed.warnings, ...plain.warnings);
      found[name] = [changes(packed.picture, empty), changes(packed.picture, plain.picture)];
    }
    found.after = fetched();
    // Some pages do not allow workers.
    const { Worker } = window;
    window.Worker = function () {
      throw new Error("no workers");
    };
    const alone = await shown("meshopt");
    window.Worker = Worker;
    found.alone = [changes(alone.picture, empty), alone.warnings.length];
    const cut = new Uint8Array(await (await fetch("/draco.glb")).arrayBuffer());
    const size = new DataView(cut.buffer).getUint32(12, true);
    cut.fill(0, 28 + size, 2000 + size);
    found.damaged = await viewer.loadProp(cut).catch(({ code, message }) => [code, message]);
    viewer.setCamera(0, 0.9, 4, 0, 0.8, 0);
    return found;
  },
  ({ before, after, warnings, draco, meshopt, alone, damaged }) => {
    assert.deepEqual([before, warnings], [[], []]);
    assert.deepEqual(after, ["unpack_images_bg.wasm", "unpack_meshes_bg.wasm"]);
    for (const [seen, different] of [draco, meshopt]) assert.ok(seen > 500 && different === 0);
    assert.ok(alone[0] > 500 && alone[1] === 0);
    assert.equal(damaged[0], "bad-file");
    assert.match(damaged[1], /cannot be unpacked with Draco/);
  },
  undefined,
  /web workers do not start here/,
);

await test(
  "a page can give its own response, and keeps what it is made of",
  async () => {
    const data = new Uint8Array(await (await fetch("/avatar.vrm")).arrayBuffer());
    const size = data.length;
    let at = 0;
    const stream = new ReadableStream({
      pull(controller) {
        if (at >= size) return controller.close();
        controller.enqueue(data.subarray(at, (at += 1_000_000)));
      },
    });
    const other = await viewer.load(new Response(stream));
    viewer.remove(other);
    other.free();
    const refused = [];
    for (const response of [new Response(), new Response(null, { status: 404 })]) {
      await viewer.load(response).catch((error) => refused.push(error.code));
    }
    return { kept: data.length === size, refused };
  },
  (found) => assert.deepEqual(found, { kept: true, refused: ["bad-file", "not-found"] }),
);

await test(
  "the graphics card or web workers prepare images",
  async () => {
    let sent = 0;
    let undo;
    if (navigator.gpu) {
      const { copyExternalImageToTexture } = GPUQueue.prototype;
      GPUQueue.prototype.copyExternalImageToTexture = function (...settings) {
        sent++;
        return copyExternalImageToTexture.apply(this, settings);
      };
      // The software renderer claims to be a graphics card meanwhile.
      const info = GPUAdapterInfo.prototype;
      const honest = Object.getOwnPropertyDescriptor(info, "isFallbackAdapter");
      Object.defineProperty(info, "isFallbackAdapter", { get: () => false, configurable: true });
      undo = () => {
        GPUQueue.prototype.copyExternalImageToTexture = copyExternalImageToTexture;
        Object.defineProperty(info, "isFallbackAdapter", honest);
      };
    }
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
    undo?.();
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
      while (!frames) await new Promise((resolve) => setTimeout(resolve, 100));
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
  "a freed canvas can be used again, and gets empty otherwise",
  async () => {
    const canvas = document.createElement("canvas");
    document.body.append(canvas);
    const wait = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds));
    const drawn = () => {
      const small = new OffscreenCanvas(1, 1).getContext("2d");
      small.drawImage(canvas, 0, 0, 1, 1);
      return small.getImageData(0, 0, 1, 1).data[3];
    };
    const draw = (viewer) => {
      viewer.setBackground("#ff0000");
      viewer.frame(0);
      return drawn();
    };
    const first = await oxivrm.createViewer(canvas);
    const found = { first: draw(first) };
    first.free();
    const second = await oxivrm.createViewer(canvas);
    found.second = draw(second);
    const { clear } = WebGL2RenderingContext.prototype;
    let clears = 0;
    WebGL2RenderingContext.prototype.clear = function (...all) {
      if (this.canvas === canvas) clears++;
      return clear.apply(this, all);
    };
    await wait(500);
    found.disturbed = clears;
    second.free();
    for (let i = 0; i < 100 && clears < 24; i++) await wait(50);
    await wait(200);
    found.clears = clears;
    WebGL2RenderingContext.prototype.clear = clear;
    canvas.remove();
    // Two that leave the page at once share the canvas that helps them.
    const both = [0, 1].map(() => document.body.appendChild(document.createElement("canvas")));
    const viewers = [await oxivrm.createViewer(both[0]), await oxivrm.createViewer(both[1])];
    viewers.forEach(draw);
    const before = document.querySelectorAll("canvas").length - 2;
    const counts = new Set();
    viewers.forEach((viewer, i) => (viewer.free(), both[i].remove()));
    for (let i = 0; i < 100; i++) {
      await new Promise(requestAnimationFrame);
      counts.add(document.querySelectorAll("canvas").length - before);
    }
    found.helpers = Math.max(...counts);
    found.left = document.querySelectorAll("canvas").length - before;
    return found;
  },
  (found) => {
    const expected = { first: 255, second: 255, disturbed: 0, clears: webgl ? 24 : 0, helpers: webgl ? 1 : 0, left: 0 };
    assert.deepEqual(found, expected);
  },
);

await test(
  "WebGL 2 steps in if WebGPU does not start",
  async () => {
    /** Another page, whose graphics card gives no device. */
    const open = async (options) => {
      const frame = document.createElement("iframe");
      frame.srcdoc = "<canvas></canvas>";
      const loaded = new Promise((resolve) => (frame.onload = resolve));
      document.body.append(frame);
      await loaded;
      const inside = frame.contentWindow;
      if (inside.GPUAdapter) inside.GPUAdapter.prototype.requestDevice = async () => {
        throw new inside.Error("no device");
      };
      inside.options = options;
      const address = new URL("/dist/index.js", location.href);
      const done = new Promise((resolve) => (inside.done = resolve));
      const script = inside.document.createElement("script");
      script.type = "module";
      script.textContent = `import { createViewer } from "${address}";
        createViewer(document.querySelector("canvas"), options).then(
          (viewer) => { viewer.frame(0); done(viewer.graphics); viewer.free(); },
          (error) => done([error.code, error.message]));`;
      inside.document.body.append(script);
      const result = await done;
      frame.remove();
      return typeof result === "string" ? result : [...result];
    };
    return [await open(), await open({ graphics: "webgpu" }), !!navigator.gpu];
  },
  ([usual, forced, known]) => {
    assert.deepEqual([usual, forced[0]], ["webgl", "no-gpu"]);
    if (known) assert.equal(forced[1], "this browser or computer cannot start WebGPU: Error: no device");
  },
);

await test(
  "what the graphics card refuses becomes an error, or is done in another way",
  async () => {
    // Some browsers have WebGL only.
    for (const name of ["GPUAdapterInfo", "GPUDevice", "GPUQueue"]) window[name] ??= class {};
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
    if (honest) Object.defineProperty(info, "isFallbackAdapter", honest);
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
    const expected = /Allocation size too large|Allocation failed|due to a previous error|Failed to allocate/;
    problems.splice(0, problems.length, ...problems.filter((problem) => !expected.test(problem)));
  },
);

await test(
  "the camera aims at an avatar, and the mouse turns it",
  async () => {
    // The tests before may have moved everything.
    const viewer = await oxivrm.createViewer(canvas);
    const avatar = await viewer.load("/avatar.vrm");
    const { frameAvatar, orbit } = await import("/dist/camera.js");
    /** The first and the last row of 120 with a part of the avatar. */
    const rows = () => {
      viewer.frame(1 / 60);
      const small = new OffscreenCanvas(90, 120).getContext("2d", { willReadFrequently: true });
      small.drawImage(canvas, 0, 0, 90, 120);
      const { data } = small.getImageData(0, 0, 90, 120);
      const isSeen = (y) => data.slice(y * 360, y * 360 + 360).some((c, i) => i % 4 === 3 && c > 128);
      const seen = [...Array(120).keys()].filter(isSeen);
      return [seen[0], seen.at(-1)];
    };
    const found = { full: frameAvatar(viewer, avatar), all: rows() };
    Object.assign(found, { near: frameAvatar(viewer, avatar, "portrait"), head: rows() });
    viewer.frame(1 / 60);
    window.pictures = { ...window.pictures, portrait: canvas.toDataURL() };
    avatar.place(1, 0, 0, Math.PI / 2, 2);
    viewer.frame(1 / 60);
    Object.assign(found, { placed: frameAvatar(viewer, avatar), again: rows() });

    const view = orbit(viewer);
    const start = view.frame(avatar);
    const mouse = (type, clientX) =>
      canvas.dispatchEvent(new PointerEvent(type, { pointerId: 1, clientX, clientY: 200, buttons: 1 }));
    // There is no real pointer to capture.
    canvas.setPointerCapture = () => {};
    mouse("pointerdown", 100);
    mouse("pointermove", 200);
    mouse("pointerup", 200);
    mouse("pointermove", 300);
    const turned = view.eye;
    const wheel = () => canvas.dispatchEvent(new WheelEvent("wheel", { deltaY: -500, clientX: 188, clientY: 248, cancelable: true }));
    wheel();
    const zoomed = view.eye;
    found.touch = [canvas.style.touchAction];
    view.stop();
    wheel();
    found.touch.push(canvas.style.touchAction);
    found.stopped = view.eye === zoomed;
    const { x, y, z } = Object.fromEntries(["x", "y", "z"].map((axis, i) => [axis, start[i] - [1, start[1], 0][i]]));
    const far = ([a, , b]) => Math.hypot(a - 1, b);
    found.closer = Math.round((far(zoomed) / Math.hypot(x, y, z)) * 10) / 10;
    found.turned = Math.round((Math.atan2(turned[0] - 1, turned[2]) - Math.atan2(x, z)) * 10) / 10;
    try {
      frameAvatar(viewer, avatar, "feet");
    } catch (error) {
      found.message = error.message;
    }
    for (let i = 0; i < 2; i++) avatar.free();
    viewer.free();
    return found;
  },
  (found) => {
    // The avatar is 1.7 meters tall and faces +Z, or +X where it was placed.
    assert.ok(Math.abs(found.full[0]) < 0.1 && found.full[2] > 3 && found.near[2] < 2.5);
    assert.ok(found.placed[0] > 7 && Math.abs(found.placed[2]) < 0.2);
    for (const [first, last] of [found.all, found.again]) assert.ok(first > 4 && first < 20 && last > 100 && last < 117);
    assert.ok(found.head[0] > 3 && found.head[0] < 35 && found.head[1] === 119);
    assert.deepEqual([found.turned, found.closer, found.touch, found.stopped], [-0.8, 0.5, ["none", ""], true]);
    assert.match(found.message, /feet is not a part/);
  },
);

await test(
  "the element shows an avatar, changes it, and gives everything back",
  async () => {
    await import("/dist/element.js");
    const wait = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds));
    const next = (element, name) =>
      new Promise((resolve) => element.addEventListener(name, ({ detail }) => resolve(detail), { once: true }));
    const found = {};
    const place = document.createElement("div");
    place.style.cssText = "position:fixed;left:0;top:0;width:180px";
    document.body.append(place);
    place.innerHTML = `<vrm-avatar src="/avatar.vrm" motion="/dance.vrma" frame="portrait" orbit="turn"
      lighting="sunset" background="#102030"></vrm-avatar>`;
    const element = place.firstChild;
    element.addEventListener("progress", ({ detail }) => (found.share = detail));
    found.same = (await next(element, "load")) === element.avatar;
    const drawn = element.shadowRoot.querySelector("canvas");
    // It draws by itself, in its own size, and plays.
    while (drawn.width !== 180) await wait(50);
    found.size = [element.clientWidth, element.clientHeight];
    while (!(element.avatar.playTime() > 0)) await wait(50);
    element.viewer.frame(1 / 60);
    window.pictures = { ...window.pictures, element: drawn.toDataURL() };
    // Inside of the page it can move without starting again.
    const { viewer } = element;
    document.body.append(element);
    await wait(50);
    found.kept = element.viewer === viewer;
    const failed = next(element, "error");
    element.setAttribute("src", "/missing.vrm");
    found.missing = (await failed).code;
    found.stays = element.avatar !== undefined;
    element.remove();
    await wait(50);
    found.gone = [element.viewer, element.avatar, viewer.__wbg_ptr];
    element.setAttribute("src", "/avatar.vrm");
    place.append(element);
    await next(element, "load");
    found.back = element.viewer !== viewer && element.avatar !== undefined;
    place.remove();
    await wait(50);
    return found;
  },
  (found) => {
    const gone = [undefined, undefined, 0];
    const expected = { share: 1, same: true, size: [180, 240], kept: true, missing: "not-found", stays: true, gone, back: true };
    assert.deepEqual(found, expected);
  },
  undefined,
  /vrm-avatar: |404/,
);

await test(
  "a canvas can be larger than the graphics card allows, and sharper than people see",
  async () => {
    const viewer = await oxivrm.createViewer(canvas);
    const most = viewer.largestSide;
    [canvas.width, canvas.height] = [most + 100, 2];
    viewer.frame(1 / 60);
    const found = { over: canvas.width - most };
    /** The size after one picture. */
    const sizeOf = async (viewer, style) => {
      canvas.style.cssText = style;
      await new Promise((resolve) => {
        const stop = viewer.run(canvas, () => {
          stop();
          setTimeout(resolve, 20);
        });
      });
      return [canvas.width, canvas.height];
    };
    Object.defineProperty(window, "devicePixelRatio", { value: 3, configurable: true });
    found.usual = await sizeOf(viewer, "width:100px;height:50px");
    const [width, height] = await sizeOf(viewer, `width:${most}px;height:4px`);
    found.wide = [width - most, height];
    viewer.free();
    const sharper = await oxivrm.createViewer(canvas, { maxPixelRatio: 3 });
    found.sharper = await sizeOf(sharper, "width:100px;height:50px");
    sharper.free();
    delete window.devicePixelRatio;
    canvas.style.cssText = "width:360px;height:480px";
    [canvas.width, canvas.height] = [360, 480];
    return found;
  },
  (found) => assert.deepEqual(found, { over: 0, usual: [200, 100], wide: [0, 4], sharper: [300, 150] }),
);

await test(
  "a page moves the whole skeleton, and parts that are no bones",
  async () => {
    const viewer = await oxivrm.createViewer(canvas);
    viewer.setCamera(0, 0.9, 4, 0, 0.8, 0);
    const avatar = await viewer.load("/avatar.vrm");
    // The same for the nodes, read from the file.
    const file = await (await fetch("/avatar.vrm")).arrayBuffer();
    const { nodes, extensions } = JSON.parse(new TextDecoder().decode(new Uint8Array(file, 20, new DataView(file).getUint32(12, true))));
    const bones = extensions.VRMC_vrm.humanoid.humanBones;
    const values = nodes.flatMap(({ translation = [0, 0, 0], rotation = [0, 0, 0, 1], scale = [1, 1, 1] }) => [...translation, ...rotation, ...scale]);
    const hand = () => avatar.bonePosition("leftHand").map((c) => Math.round(c * 100) / 100);
    const step = () => viewer.frame(1 / 60);
    const refused = (work) => {
      try {
        work();
      } catch (error) {
        return error.message;
      }
    };
    step();
    const found = { names: avatar.nodeNames.length === nodes.length, hanging: hand() };
    avatar.poseNodes(values);
    for (let i = 0; i < 3; i++) step();
    found.spread = hand();
    const moved = [...values];
    moved[bones.hips.node * 10 + 1] += 0.5;
    avatar.poseNodes(moved);
    avatar.setBone("leftUpperArm", 0, 0, 0, 1);
    step();
    found.lifted = hand();
    avatar.setBone("leftUpperArm", 0, 0, -0.585, 0.811);
    avatar.poseNodes();
    step();
    found.back = hand();
    const strand = avatar.swingingBones[0];
    const at = nodes.findIndex(({ name }) => name === strand);
    found.known = [avatar.turnNode(strand, 0, 0, 0.7, 0.7), avatar.turnNode("nothing", 0, 0, 0, 1), at >= 0];
    found.messages = [
      refused(() => avatar.turnNode(nodes[bones.head.node].name, 0, 0, 0, 1)),
      refused(() => avatar.poseNodes([1, 2, 3])),
      refused(() => avatar.poseNodes(values.map(() => NaN))),
    ];
    avatar.free();
    viewer.free();
    return found;
  },
  (found) => {
    assert.ok(found.names);
    // From hanging arms to a T-pose, half a meter up, and back.
    assert.ok(found.hanging[0] < 0.4 && found.spread[0] > 0.5 && found.spread[1] - found.hanging[1] > 0.3);
    assert.ok(Math.abs(found.lifted[1] - found.spread[1] - 0.5) < 0.02 && found.lifted[0] === found.spread[0]);
    assert.ok(found.back.every((c, i) => Math.abs(c - found.hanging[i]) < 0.02));
    assert.deepEqual(found.known, [true, false, true]);
    assert.match(found.messages.join(), /is the bone head, so use setBone,\d+ nodes need \d+ numbers and not 3,.*not finite/);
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

await test(
  "materials change, and change back",
  async () => {
    const viewer = await oxivrm.createViewer(canvas);
    viewer.setCamera(0, 0.9, 4, 0, 0.8, 0);
    viewer.setBackground("#8d92a0");
    const avatar = await viewer.load("/avatar.vrm");
    const look = () => {
      viewer.frame(1 / 60);
      const small = new OffscreenCanvas(90, 120).getContext("2d", { willReadFrequently: true });
      small.drawImage(canvas, 0, 0, 90, 120);
      return small.getImageData(0, 0, 90, 120).data;
    };
    const before = look();
    const names = avatar.materialNames;
    const all = names.map((_, i) => avatar.getMaterial(i));
    avatar.setMaterial({ color: [0.5, 0, 0] }, 1);
    const reds = names.map((_, i) => avatar.getMaterial(i).color.join() === "0.5,0,0");
    avatar.setMaterial(all[1], 1);
    const wrong = [-1, 0.5, names.length].map((i) => avatar.setMaterial({}, i) || avatar.getMaterial(i) !== undefined);
    const byName = JSON.stringify(avatar.getMaterial(names[0])) === JSON.stringify(all[0]);
    const found = { names: names.length > 1, known: avatar.setMaterial({ color: "#ff0000" }, "nothing") };
    found.places = [reds.indexOf(true), reds.lastIndexOf(true), ...wrong, byName];
    found.red = avatar.setMaterial({ color: "#ff0000", shadeColor: "#400000" });
    found.changed = changes(before, look());
    window.pictures = { ...window.pictures, red: canvas.toDataURL() };
    try {
      avatar.setMaterial({ color: "#000000", shadeColor: "blue" });
    } catch (error) {
      found.message = error.message;
    }
    found.kept = avatar.getMaterial(names[0]).color;
    names.forEach((_, i) => avatar.setMaterial(all[i], i));
    found.back = changes(before, look());
    avatar.setMaterial({ emission: [0, 2, 0] });
    found.glows = changes(before, look());
    avatar.free();
    viewer.free();
    return found;
  },
  (found) => {
    assert.ok(found.changed > 800 && found.back < 30 && found.glows > 800);
    assert.deepEqual([found.names, found.known, found.red, found.kept], [true, false, true, [1, 0, 0]]);
    assert.deepEqual(found.places, [1, 1, false, false, false, true]);
    assert.match(found.message, /blue is not a color/);
  },
);

await test(
  "materials get shaders of the page, which change, show mistakes and outlive a reset",
  async (webgl) => {
    const viewer = await oxivrm.createViewer(canvas);
    viewer.setCamera(0, 0.9, 4, 0, 0.8, 0);
    viewer.setBackground("#8d92a0");
    const avatar = await viewer.load("/avatar.vrm");
    const look = (name, seconds = 0) => {
      viewer.frame(seconds);
      const small = new OffscreenCanvas(90, 120).getContext("2d", { willReadFrequently: true });
      small.drawImage(canvas, 0, 0, 90, 120);
      if (name) window.pictures = { ...window.pictures, [name]: canvas.toDataURL() };
      return small.getImageData(0, 0, 90, 120).data;
    };
    /** How many points have about this color. */
    const count = (data, color) => {
      let found = 0;
      for (let i = 0; i < data.length; i += 4) found += color.every((c, k) => Math.abs(data[i + k] - c) < 6);
      return found;
    };
    // Without film colors, the picture has the numbers of the shader.
    viewer.setStyle({ from: "plain" });
    const before = look();
    const same = await viewer.createShader("");
    avatar.setShader(same);
    const found = { same: changes(before, look()) };

    const red = new OffscreenCanvas(4, 4);
    red.getContext("2d").fillStyle = "#ff0000";
    red.getContext("2d").fillRect(0, 0, 4, 4);
    const blue = new ImageData(new Uint8ClampedArray(Array(4).fill([0, 0, 255, 255]).flat()), 2, 2);
    const code = `
      fn paint(here: Here) -> vec4f {
        let seen = picture(u32(settings.number), here.uv);
        return vec4f(mix(settings.tint, seen.rgb, settings.share) + vec3f(0.0, time(), 0.0), 1.0);
      }`;
    const file = await red.convertToBlob();
    const options = { settings: { tint: "#ff00ff", number: 0, share: 0 }, pictures: [file, blue] };
    const shader = await viewer.createShader(code, options);
    await viewer.prepareShader(shader, avatar);
    found.all = [avatar.setShader(shader), avatar.setShader(shader, "nothing"), avatar.setShader(shader, 99)];
    found.tint = count(look("own shader"), [255, 0, 255]);
    shader.set({ share: 1 });
    found.red = count(look(), [255, 0, 0]);
    shader.set({ number: 1 });
    found.blue = count(look(), [0, 0, 255]);
    found.later = count(look(undefined, 1), [0, 255, 255]);
    found.time = shader.time;
    shader.time = 0;

    const fails = async (work) => {
      try {
        await work();
      } catch (error) {
        return `${error.code}: ${error.message}`;
      }
    };
    found.mistakes = [
      await fails(() => viewer.createShader("fn paint(here: Here) -> vec4f {\n  return vec4f(nothing_like_that);\n}")),
      await fails(() => viewer.createShader("", { settings: { a: "blue" } })),
      await fails(() => shader.set({ other: 1 })),
      await fails(() => shader.set({ share: [1, 2] })),
    ];

    // Everything is made again on the next graphics card.
    const context = canvas.getContext(webgl ? "webgl2" : "webgpu");
    const back = new Promise((resolve) => viewer.on("restored", resolve));
    if (webgl) {
      const loss = context.getExtension("WEBGL_lose_context");
      loss.loseContext();
      setTimeout(() => loss.restoreContext(), 300);
    } else {
      context.getConfiguration().device.destroy();
    }
    await back;
    found.again = count(look(), [0, 0, 255]);
    avatar.setShader();
    found.back = changes(before, look());
    shader.free();
    same.free();
    avatar.free();
    viewer.free();
    return found;
  },
  (found) => {
    assert.deepEqual(found.all, [true, false, false]);
    for (const name of ["tint", "red", "blue", "later", "again"]) assert.ok(found[name] > 800, name);
    assert.ok(found.same < 30 && found.back < 30 && found.time === 1);
    const [code, color, unknown, kind] = found.mistakes;
    assert.match(code, /^bad-shader: .*line 2, column \d+: .*nothing_like_that/);
    assert.match(color, /blue is not a color/);
    assert.match(unknown, /no setting other/);
    assert.match(kind, /share had another number/);
  },
  webgl,
  /lost|nothing_like_that|ShaderModule|WGSL|object does not belong to this context|too many errors/i,
);

await test(
  "a page can ask where every part is, and what an app wrote into the file",
  async () => {
    const { createViewer } = await import("/dist/index.js");
    const viewer = await createViewer(Object.assign(document.createElement("canvas"), { width: 90, height: 120 }));
    const file = new Uint8Array(await (await fetch("/avatar.vrm")).arrayBuffer());
    const length = new DataView(file.buffer).getUint32(12, true);
    const json = JSON.parse(new TextDecoder().decode(file.subarray(20, 20 + length)));
    const plain = await viewer.load(file.slice());
    json.scenes[json.scene ?? 0].extras = { outfit: "winter", steps: [1, 2] };
    let text = new TextEncoder().encode(JSON.stringify(json));
    text = new Uint8Array([...text, ...Array((4 - (text.length % 4)) % 4).fill(32)]);
    const head = new Uint32Array([0x46546c67, 2, file.length - length + text.length, text.length, 0x4e4f534a]);
    const avatar = await viewer.load(new Blob([head, text, file.subarray(20 + length)]));
    avatar.setAlive(true);
    avatar.place(1, 0.2, -0.5, 0.7, 1.5);
    avatar.setBone("leftUpperArm", 0, 0, 0.3, 0.95);
    for (let i = 0; i < 5; i++) viewer.frame(1 / 60);

    const { bones, nodeNames, nodeParents } = avatar;
    const kept = new Float32Array(bones.length * 7 + 3).fill(9);
    const numbers = avatar.readBones();
    const far = bones.map((bone, i) => {
      const alone = [...avatar.bonePosition(bone), ...avatar.worldRotation(bone)];
      return Math.max(...alone.map((value, k) => Math.abs(value - numbers[i * 7 + k])));
    });
    const { humanBones } = json.extensions.VRMC_vrm.humanoid;
    const wanted = Object.keys(humanBones).sort();
    const headNode = humanBones.head.node;
    const close = (one, other) => one.every((value, i) => Math.abs(value - other[i]) < 1e-5);
    const up = json.nodes.findIndex(({ children = [] }) => children.includes(headNode));
    const [below, above] = [headNode, up].map((node) => avatar.nodePosition(node));
    const toHead = [0, 1, 2].map((i) => below[i] - above[i]);
    const [qx, qy, qz, qw] = avatar.nodeRotation(nodeNames[up]);
    const [vx, vy, vz] = json.nodes[headNode].translation;
    const [tx, ty, tz] = [2 * (qy * vz - qz * vy), 2 * (qz * vx - qx * vz), 2 * (qx * vy - qy * vx)];
    const leads = [vx + qw * tx + qy * tz - qz * ty, vy + qw * ty + qz * tx - qx * tz, vz + qw * tz + qx * ty - qy * tx];
    /** Two rotations, one after the other, as `[x, y, z, w]`. */
    const both = ([ax, ay, az, aw], [bx, by, bz, bw]) => [
      aw * bx + ax * bw + ay * bz - az * by,
      aw * by - ax * bz + ay * bw + az * bx,
      aw * bz + ax * by - ay * bx + az * bw,
      aw * bw - ax * bx - ay * by - az * bz,
    ];
    const isSameTurn = (one, other) => Math.abs(one.reduce((sum, value, i) => sum + value * other[i], 0)) > 0.99999;
    const rest = bones.map((bone) => isSameTurn(both(avatar.worldRotation(bone), avatar.nodeRestRotation(bone)), avatar.nodeRotation(bone)));
    // This file has a mesh with the name "head" too. The arms are not at rest, in the last picture or after loading.
    const named = nodeNames.includes("head") && nodeNames[headNode] !== "head";
    const [upper, lower, now] = ["leftUpperArm", "leftHand"].map((bone) => avatar.nodeRestPosition(bone)).concat([plain.nodePosition("leftHand")]);
    const inFile = (node) => (node < 0 ? [0, 0, 0] : inFile(nodeParents[node]).map((value, i) => value + (json.nodes[node].translation?.[i] ?? 0)));
    const isUnturned = json.nodes.every(({ rotation = [0, 0, 0, 1] }) => rotation[3] === 1);
    const restFound = {
      all: rest.every(Boolean),
      named,
      spread: Math.abs(upper[1] - lower[1]) < 0.05 && lower[0] - upper[0] > 0.3 && upper[1] - now[1] > 0.3,
      file: !isUnturned || close([...lower], inFile(humanBones.leftHand.node)),
      none: avatar.nodeRestRotation("nothing") === undefined && avatar.nodeRestPosition(-1) === undefined,
    };
    let message;
    try {
      avatar.readBones(new Float32Array(5));
    } catch (error) {
      ({ message } = error);
    }
    const found = {
      rest: restFound,
      extras: avatar.extras,
      plain: plain.extras === undefined || JSON.stringify(plain.extras),
      bones: JSON.stringify([...bones].sort()) === JSON.stringify(wanted),
      far: Math.max(...far),
      same: avatar.readBones(kept) === kept && close([...kept.slice(0, numbers.length)], [...numbers]) && kept.at(-1) === 9,
      nodes: [
        close([...avatar.nodePosition(headNode)], [...avatar.bonePosition("head")]),
        close([...avatar.nodePosition(nodeNames[headNode])], [...avatar.bonePosition("head")]),
        nodeParents[headNode] === up,
        // The bone above the head leads to it.
        close(toHead.map((value) => value / Math.hypot(...toHead)), leads.map((value) => value / Math.hypot(...leads))),
        nodeParents.length === nodeNames.length,
        nodeParents.includes(-1),
      ],
      none: ["nothing", -1, 0.5, nodeNames.length].map((node) => (avatar.nodePosition(node) ?? avatar.nodeRotation(node)) === undefined),
      message,
    };
    for (const one of [plain, avatar]) one.free();
    viewer.free();
    return found;
  },
  (found) => {
    assert.deepEqual(found.extras, { outfit: "winter", steps: [1, 2] });
    assert.deepEqual(found.rest, { all: true, named: true, spread: true, file: true, none: true });
    assert.ok(found.bones && found.far < 1e-5 && found.same);
    assert.deepEqual([...found.nodes, ...found.none], Array(10).fill(true));
    assert.match(found.message, /readBones needs room for \d+ numbers and not 5/);
  },
);

await keepPictures();
await start();

// This comes last, because Firefox 162 on Linux shows no more pictures of a page that drew with a graphics
// card that was gone. That happens without this library too.
// With WebGL, what was on the graphics card before a reset is still freed and filled for a moment.
if (webgl) harmless = /object does not belong to this context|no texture bound to target|GPU stall due to ReadPixels/;
await test(
  "everything comes back after the graphics card was reset",
  async () => {
    window.avatar = await viewer.load("/avatar.vrm");
    window.room = await viewer.loadProp("/room.glb");
    window.stick = await viewer.loadProp("/stick.glb");
    const recovered = async (test) => {
      const start = performance.now();
      while (!test() && performance.now() - start < 120000) {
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

await test(
  "the graphics card can be reset while a file arrives",
  async () => {
    const wait = (time) => new Promise((resolve) => setTimeout(resolve, time));
    viewer.remove(avatar);
    avatar.free();
    window.avatar = await viewer.load("/avatar.vrm");
    const before = look();
    viewer.remove(avatar);
    avatar.free();
    let restored = false;
    viewer.on("restored", () => (restored = true));
    const data = new Uint8Array(await (await fetch("/avatar.vrm")).arrayBuffer());
    const most = Math.floor(data.length * 0.9);
    const stream = new ReadableStream({
      async start(controller) {
        controller.enqueue(data.subarray(0, most));
        // Until the programs for its beginning are ready.
        await wait(2000);
        reset();
        for (let i = 0; i < 600 && !restored; i++) {
          await wait(50);
          run(1);
        }
        controller.enqueue(data.subarray(most));
        controller.close();
      },
    });
    window.avatar = await viewer.load(new Response(stream));
    run(1);
    return { restored, same: changes(before, look()), kept: data.length > 0 };
  },
  (found) => assert.ok(found.restored && found.same < 30 && found.kept),
);

await test(
  "the graphics card can be reset and come back while an avatar loads",
  async () => {
    // As on a real graphics card, which prepares images itself.
    const info = window.GPUAdapterInfo?.prototype;
    const honest = info && Object.getOwnPropertyDescriptor(info, "isFallbackAdapter");
    if (info) Object.defineProperty(info, "isFallbackAdapter", { get: () => false, configurable: true });
    // `window.device` is always the newest.
    const usual = window.device;
    const canvas = document.createElement("canvas");
    const other = await oxivrm.createViewer(canvas);
    const context = canvas.getContext("webgl2");
    const loss = context?.getExtension("WEBGL_lose_context");
    const file = await (await fetch("/avatar.vrm")).blob();
    let resets = 0;
    other.on("restored", () => resets++);
    const found = [];
    for (const after of [0, 20, 40, 60, 90, 200]) {
      const loading = other.load(file).then((avatar) => avatar.warnings.length, (error) => error.message);
      await new Promise((resolve) => setTimeout(resolve, after));
      if (loss) {
        loss.loseContext();
        setTimeout(() => loss.restoreContext(), 50);
      } else {
        window.device.destroy();
      }
      found.push(await loading);
      for (let i = 0; i < 100 && resets < found.length; i++) await new Promise((resolve) => setTimeout(resolve, 50));
    }
    other.free();
    window.device = usual;
    if (honest) Object.defineProperty(info, "isFallbackAdapter", honest);
    return { found, resets };
  },
  ({ found, resets }) => assert.deepEqual([found, resets], [[0, 0, 0, 0, 0, 0], 6]),
  undefined,
  // After many of the harmless ones above.
  /WebGL: too many errors/,
);

await test(
  "a viewer that is not drawn comes back after a reset",
  async () => {
    const before = look();
    const events = [];
    const stops = ["lost", "restored"].map((event) => viewer.on(event, () => events.push(event)));
    reset();
    for (let i = 0; i < 1200 && events.length < 2; i++) await new Promise((resolve) => setTimeout(resolve, 50));
    stops.forEach((stop) => stop());
    // The first picture already has the avatar.
    return { events, same: changes(before, look()) };
  },
  (found) => {
    assert.deepEqual(found.events, ["lost", "restored"]);
    assert.ok(found.same < 30);
  },
);

await test(
  "a page in the background comes back, and on phones when it is seen",
  async () => {
    const wait = (time) => new Promise((resolve) => setTimeout(resolve, time));
    const before = look();
    let count = 0;
    const stop = viewer.on("restored", () => count++);
    const setHidden = (hidden) => {
      Object.defineProperty(document, "hidden", { value: hidden, configurable: true });
      document.dispatchEvent(new Event("visibilitychange"));
    };
    /** How often it came back, once it did or after a time in which it could have. */
    const counted = async (wanted, most = 60000) => {
      for (let time = 0; time < most && count < wanted; time += 50) await wait(50);
      return count;
    };
    const { matchMedia, fetch } = window;
    const start = performance.now();
    setHidden(true);
    reset();
    const counts = [await counted(1)];
    const same = [changes(before, look())];
    const enough = (performance.now() - start) * 2 + 1000;
    // Once is enough while nobody looks.
    reset();
    counts.push(await counted(2, enough));
    setHidden(false);
    counts.push(await counted(2));
    // A phone.
    window.matchMedia = () => ({ matches: true });
    setHidden(true);
    reset();
    counts.push(await counted(3, enough));
    setHidden(false);
    counts.push(await counted(3));
    window.matchMedia = matchMedia;
    // Without a network.
    let refused = 0;
    window.avatar = (viewer.remove(avatar), avatar.free(), await viewer.load("/avatar.vrm"));
    const again = look();
    window.fetch = async () => (refused++, Promise.reject(new TypeError("no network")));
    setHidden(true);
    reset();
    counts.push(await counted(4, enough));
    window.fetch = fetch;
    setHidden(false);
    counts.push(await counted(4));
    same.push(changes(again, look()));
    delete document.hidden;
    stop();
    return { counts, same, refused };
  },
  ({ counts, same, refused }) => {
    assert.deepEqual(counts, [1, 1, 2, 2, 3, 3, 4]);
    assert.ok(refused === 1 && same.every((points) => points < 30));
  },
);

// Last, because it makes viewers of its own, with other devices than the tests above use.
if (pictures) {
  await keepPictures();
  for (const [name, url] of pictureSets.flatMap(Object.entries)) {
    writeFileSync(join(pictures, `${name}.png`), Buffer.from(url.split(",")[1], "base64"));
  }
}
await page.close();
elsewhere.close();
process.exitCode = failed ? 1 : 0;
