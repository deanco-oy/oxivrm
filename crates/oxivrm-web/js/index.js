// build.mjs leaves out what stands between `#if` and `#endif` without that feature of Cargo.toml.
import * as image from "./image.js";
import * as webgpu from "./oxivrm_core.js";

// They change in browsers without WebGPU, which use another build of the core.
let { default: init, Gpu } = webgpu;
let { prepare, readBitmap } = image;
export let { Avatar, Motion, Viewer } = webgpu;
// #if props
export let { Prop } = webgpu;
// #endif
// #if shaders
export let { Shader } = webgpu;
// #endif
// #if lipsync
/** `prepareSpeech` puts the real one here. */
class NotReady {
  constructor() {
    throw new Error("await prepareSpeech() before new Speech, or use loadSpeech");
  }
}
export let Speech = NotReady;
// #endif

/** An error with one of the codes in index.d.ts, so that a page can react to it. */
function failure(code, message, cause) {
  const error = new Error(message, { cause });
  error.code = code;
  return error;
}

/** Loads something from an address. */
async function request(address, signal) {
  let response;
  try {
    response = await fetch(address, { signal });
  } catch (error) {
    if (signal?.aborted) throw error;
    throw failure("not-found", `${address} cannot be reached: ${error.message}`, error);
  }
  if (!response.ok) throw failure("not-found", `${address} cannot be loaded: ${response.status}`);
  return response;
}

const badFile = (error) => {
  throw failure("bad-file", error.message, error);
};

/** Gives the errors of `work`, which reads a file, their code. */
function reading(work) {
  try {
    return work();
  } catch (error) {
    badFile(error);
  }
}

/** @type {Promise<WebAssembly.Module> | undefined} */
let core;
let workerUrl = new URL("./worker.js", import.meta.url);

async function compile(source, signal) {
  if (source instanceof ArrayBuffer || ArrayBuffer.isView(source)) return WebAssembly.compile(source);
  const response = await request(source, signal);
  const type = response.headers.get("content-type");
  // Development servers answer with their start page if there is no such file.
  if (type?.startsWith("text/html")) throw failure("not-found", `there is a web page and no WebAssembly at ${source}`);
  // Servers that call it something else than application/wasm do not get streaming.
  const streams = type?.startsWith("application/wasm");
  return streams ? WebAssembly.compileStreaming(response) : WebAssembly.compile(await response.arrayBuffer());
}

// #if unpack
/** Where the files are that unpack avatars, and what is already here of them. */
let unpackers = {};
const unpacking = {};

/** Fetches what unpacks `images` or `meshes`. Few avatars need it. */
function unpacker(kind) {
  const usual = {
    images: () => new URL("./unpack_images_bg.wasm", import.meta.url),
    meshes: () => new URL("./unpack_meshes_bg.wasm", import.meta.url),
  };
  if (!unpacking[kind]) {
    const compiled = (unpacking[kind] = compile(unpackers[kind] ?? usual[kind]()));
    // A later try may work.
    compiled.catch(() => (unpacking[kind] = undefined));
  }
  return unpacking[kind];
}

/** Whether the meshes of a file are packed. */
function isPacked(file) {
  const view = new DataView(file.buffer, file.byteOffset, file.length);
  const isGlb = file.length > 20 && view.getUint32(0) === 0x676c5446;
  // Other files are text, or none that can be packed.
  if (!isGlb && file[0] !== 0x7b) return false;
  const text = new TextDecoder().decode(isGlb ? file.subarray(20, 20 + view.getUint32(12, true)) : file);
  return /"(KHR_draco_mesh|KHR_meshopt|EXT_meshopt)_compression"/.test(text);
}

/** Unpacks the meshes of a file in a web worker, so that the page keeps moving. */
async function unpacked(file) {
  if (!isPacked(file)) return file;
  const meshes = await unpacker("meshes");
  return elsewhere({ meshes, file }, async () => {
    const { unpackMeshes } = await import("./unpack.js");
    return unpackMeshes(meshes, file);
  });
}
// #endif

/** Has a file changed by a web worker of its own, or by `here` on pages that do not allow workers. */
async function elsewhere(message, here) {
  let worker;
  try {
    const answer = await new Promise((resolve, reject) => {
      worker = startWorker();
      worker.onmessage = ({ data }) => resolve(data);
      worker.onerror = (event) => {
        event.preventDefault();
        reject(new Error("web workers do not start here"));
      };
      worker.postMessage(message);
    }).catch(() => here().then((file) => ({ file }), (error) => ({ problem: error.message })));
    if (answer.problem) throw failure("bad-file", answer.problem);
    return answer.file;
  } finally {
    worker?.terminate();
  }
}
// #if webgl
// #if webgpu
/** What has to draw, if the page says so. */
function wanted({ graphics, share }) {
  // #if share
  if (share) return share.context ? "webgl" : "webgpu";
  // #endif
  return graphics;
}

/** Whether WebGPU really starts. Some browsers find a graphics card, and only then fail. */
async function works() {
  try {
    const adapter = await navigator.gpu.requestAdapter();
    (await adapter.requestDevice()).destroy();
    return true;
  } catch {
    return false;
  }
}
// #endif
// #endif

/** Where the page says that files are which only some pages need, by name. */
const places = {};

/** Does it only once, but again if it failed. */
function once(work) {
  let done;
  return () => (done ??= work().catch((error) => ((done = undefined), Promise.reject(error))));
}

/** Starts one of those files. `wasm` is where it is, and `script` belongs to it. */
async function startPart(wasm, script) {
  const [module, part] = await Promise.all([compile(wasm), script]);
  part.initSync({ module });
  return part;
}
// #if convert

const converter = once(() =>
  startPart(places.convert ?? new URL("./oxivrm_convert_bg.wasm", import.meta.url), import("./oxivrm_convert.js")),
);
// #endif
// #if unity

const unity = once(() => compile(places.unity ?? new URL("./oxivrm_unity_bg.wasm", import.meta.url)));

async function fromPackage(file, options) {
  if (file[0] !== 0x1f || file[1] !== 0x8b) throw failure("bad-file", "not a Unity package");
  const module = await unity();
  return elsewhere({ unity: module, file, options }, async () => {
    const { convertPackage } = await import("./unity.js");
    return convertPackage(module, file, options);
  });
}

/** The VRM for a Unity package, and any other file as it is. */
async function converted(file) {
  if (file[0] !== 0x1f || file[1] !== 0x8b) return file;
  const { vrm, name, notes } = await fromPackage(file, {});
  console.info(`oxivrm: ${name} was converted. Its terms of use apply as before.\n${notes.join("\n")}`);
  return vrm;
}

export async function convertUnity(source, { avatar, authors, allShapes } = {}) {
  return fromPackage(await read(source), { avatar, authors, allShapes });
}
// #endif

/** Compiles the core that fits the browser. All of a page uses the same. */
function choose(options) {
  if (options.worker) workerUrl = options.worker;
  // #if unpack
  if (options.unpack) unpackers = options.unpack;
  // #endif
  const stop = new AbortController();
  const usual = () => compile(options.wasm ?? new URL("./oxivrm_core_bg.wasm", import.meta.url), stop.signal);
  // #if webgpu
  // #if webgl
  const { webgl = {} } = options;
  const graphics = wanted(options);
  const instead = async () => {
    stop.abort();
    await useWebgl();
    workerUrl = webgl.worker ?? new URL("./webgl/worker.js", import.meta.url);
    return compile(webgl.wasm ?? new URL("./webgl/oxivrm_core_bg.wasm", import.meta.url));
  };
  if (graphics === "webgl" || (!navigator.gpu && !graphics)) return instead();
  if (!graphics) {
    // Some browsers know WebGPU but cannot draw with it. Do not wait for the answer.
    const compiled = usual();
    compiled.catch(() => {});
    return works().then((works) => (works ? compiled : instead()));
  }
  // #endif
  // #endif
  return usual();
}
// #if webgl

/** Whether everything is drawn with WebGL 2. */
// #if webgpu
let isWebgl = false;

async function useWebgl() {
  const [other, images] = await Promise.all([import("./webgl/oxivrm_core.js"), import("./webgl/image.js")]);
  if (isWebgl) return;
  isWebgl = true;
  // #if layers
  other.Viewer.prototype.setLayers = (layers) => {
    if (layers) throw new Error("own layers need WebGPU, which this browser does not have");
  };
  // #endif
  watchAll(other);
  // What this file adds to the classes.
  for (const [from, to] of [[Viewer, other.Viewer], [Avatar, other.Avatar], [Motion, other.Motion]]) {
    for (const [name, value] of Object.entries(Object.getOwnPropertyDescriptors(from.prototype))) {
      if (!Object.hasOwn(to.prototype, name)) Object.defineProperty(to.prototype, name, value);
    }
  }
  ({ default: init, Gpu, Avatar, Motion, Viewer } = other);
  // #if props
  ({ Prop } = other);
  // #endif
  // #if shaders
  ({ Shader } = other);
  // #endif
  ({ prepare, readBitmap } = images);
}
// #else
const isWebgl = true;
// #endif
// #endif

async function start(options) {
  if (!core) {
    const chosen = (core = choose(options));
    // A later try may work.
    chosen.catch(() => (core = undefined));
  }
  const module = await core;
  await init({ module_or_path: module });
}

/**
 * What index.js knows about each viewer: its canvas and options, `sources` with the file of each avatar
 * and prop by key, `resets`, which counts how often the graphics card was reset, `loading`, which counts
 * what is loading, and `shortages`, which counts those of the graphics card's memory that were told.
 */
const viewers = new WeakMap();
// #if share

/** Lets the core open the device of another library. It only knows how to ask the browser for one. */
function openOn(device, quality) {
  const { gpu } = navigator;
  gpu.requestAdapter = async (settings) => {
    delete gpu.requestAdapter;
    const adapter = await gpu.requestAdapter(settings);
    if (adapter) adapter.requestDevice = async () => device;
    return adapter;
  };
  return Gpu.open(undefined, quality, true);
}

/**
 * Two libraries that draw with one WebGL context disturb each other, because each believes that all
 * settings are as it left them. This makes them as the core expects.
 */
function enter(share) {
  const { context: gl } = share;
  gl.bindVertexArray(share.vertices ?? null);
  gl.depthMask(true);
  gl.colorMask(true, true, true, true);
  gl.stencilMask(0xffffffff);
  gl.frontFace(gl.CCW);
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
  for (const name of [gl.UNPACK_ALIGNMENT, gl.PACK_ALIGNMENT]) gl.pixelStorei(name, 1);
  for (const name of [gl.UNPACK_SKIP_PIXELS, gl.UNPACK_SKIP_ROWS, gl.UNPACK_SKIP_IMAGES]) gl.pixelStorei(name, 0);
  const depths = gl.getExtension("EXT_clip_control");
  depths?.clipControlEXT(depths.LOWER_LEFT_EXT, depths.NEGATIVE_ONE_TO_ONE_EXT);
}

/** And this as a new context has them, after which the other library can set its own. */
function leave(share) {
  const { context: gl } = share;
  gl.bindVertexArray(null);
  for (let unit = 0; unit < 16; unit++) gl.bindSampler(unit, null);
  for (const name of [gl.UNPACK_ALIGNMENT, gl.PACK_ALIGNMENT]) gl.pixelStorei(name, 4);
  for (const name of [gl.UNPACK_ROW_LENGTH, gl.UNPACK_IMAGE_HEIGHT, gl.PACK_ROW_LENGTH]) gl.pixelStorei(name, 0);
  gl.bindBuffer(gl.PIXEL_UNPACK_BUFFER, null);
  gl.bindBuffer(gl.PIXEL_PACK_BUFFER, null);
  share.restore?.();
}
// #endif

// #if webgl

/** By WebGL context: what `withoutRepeats` made of it. */
const lean = new WeakMap();

/**
 * wgpu sets each texture and buffer of a material again for every mesh, with samplers and levels, though
 * most are the same as before. Each call costs time in the page and in the browser. This leaves out those that
 * change nothing, but only between `start` and `stop`: others may use the context the rest of the time.
 */
function withoutRepeats(gl) {
  if (lean.has(gl)) return lean.get(gl);
  const { activeTexture, bindTexture, bindSampler, bindBuffer, bindBufferRange, texParameteri } = gl;
  let isOn = false;
  // The unit that wgpu has chosen, and the one that the browser knows of. Most are chosen for nothing.
  let unit;
  let chosen;
  const textures = new Map();
  const samplers = new Map();
  const uniforms = new Map();
  /** What wgpu switched off, though it often switches it on again before the next draw. */
  const unused = new Set();
  let vertices;
  const settings = new Map();
  const switches = new Map();
  const choose = () => {
    if (unit !== chosen) activeTexture.call(gl, (chosen = unit));
  };
  /** Remembers a value. Returns whether it was the same before. */
  const isKnown = (values, key, value) => {
    if (values.get(key) === value) return true;
    values.set(key, value);
    return false;
  };
  // Targets have less than 17 bits.
  const place = (target) => unit * 2 ** 17 + target;
  gl.activeTexture = (next) => {
    if (isOn) unit = next;
    else activeTexture.call(gl, next);
  };
  gl.bindTexture = (target, texture = null) => {
    if (isOn && unit !== undefined && isKnown(textures, place(target), texture)) return;
    choose();
    bindTexture.call(gl, target, texture);
  };
  gl.bindSampler = (at, sampler = null) => {
    if (!isOn || !isKnown(samplers, at, sampler)) bindSampler.call(gl, at, sampler);
  };
  gl.bindBufferRange = (target, at, buffer, start, size) => {
    const old = uniforms.get(at);
    // wgpu uses it only for uniforms, and chooses a buffer anew before it writes into one.
    if (isOn && old && old[0] === buffer && old[1] === start && old[2] === size) return;
    if (isOn) uniforms.set(at, [buffer, start, size]);
    bindBufferRange.call(gl, target, at, buffer, start, size);
  };
  gl.bindBuffer = (target, buffer = null) => {
    if (target === gl.ARRAY_BUFFER) {
      if (isOn && vertices === buffer) return;
      vertices = buffer;
    }
    bindBuffer.call(gl, target, buffer);
  };
  const { enableVertexAttribArray, disableVertexAttribArray, vertexAttribDivisor } = gl;
  const inputs = new Set();
  const divisors = new Map();
  const settle = () => {
    for (const at of unused) {
      inputs.delete(at);
      disableVertexAttribArray.call(gl, at);
    }
    unused.clear();
  };
  gl.enableVertexAttribArray = (at) => {
    if (isOn && inputs.has(at)) return void unused.delete(at);
    if (isOn) inputs.add(at);
    enableVertexAttribArray.call(gl, at);
  };
  gl.disableVertexAttribArray = (at) => {
    if (isOn && inputs.has(at)) unused.add(at);
    else disableVertexAttribArray.call(gl, at);
  };
  gl.vertexAttribDivisor = (at, divisor) => {
    if (!isOn || !isKnown(divisors, at, divisor)) vertexAttribDivisor.call(gl, at, divisor);
  };
  /** The settings above belong to a vertex array, and drawing needs all of them. */
  const settled = (name, then) => {
    const usual = gl[name];
    gl[name] = (...all) => {
      if (unused.size) settle();
      if (then) then();
      return usual.apply(gl, all);
    };
  };
  for (const name of ["drawElementsInstanced", "drawArraysInstanced", "drawElements", "drawArrays"]) settled(name);
  settled("bindVertexArray", () => (inputs.clear(), divisors.clear()));
  // This also takes the buffer from its place.
  settled("deleteBuffer", () => (vertices = undefined));
  gl.texParameteri = (target, name, value) => {
    const texture = isOn && textures.get(place(target));
    if (texture) {
      if (!settings.has(name)) settings.set(name, new Map());
      if (isKnown(settings.get(name), texture, value)) return;
    }
    choose();
    texParameteri.call(gl, target, name, value);
  };
  for (const [name, value] of [["enable", true], ["disable", false]]) {
    const usual = gl[name];
    gl[name] = (what) => {
      if (!isOn || !isKnown(switches, what, value)) usual.call(gl, what);
    };
  }
  // These also mean the chosen unit.
  const others = /^(generateMipmap|get(Tex)?Parameter|(compressed|copy)?tex(Sub)?(Image|Storage|Parameterf))/i;
  for (const name of Object.getOwnPropertyNames(WebGL2RenderingContext.prototype)) {
    if (!others.test(name)) continue;
    const usual = gl[name];
    gl[name] = (...all) => {
      choose();
      return usual.apply(gl, all);
    };
  }
  const made = {
    start() {
      isOn = true;
      unit = chosen = undefined;
      vertices = undefined;
      for (const values of [textures, samplers, uniforms, inputs, divisors, settings, switches]) values.clear();
    },
    stop() {
      choose();
      settle();
      isOn = false;
      unit = chosen = undefined;
    },
  };
  lean.set(gl, made);
  return made;
}
// #endif

/** Everything that uses the graphics card goes through here. */
function within(known, work) {
  // #if share
  const { share } = known;
  if (share?.context) enter(share);
  // #endif
  // #if webgl
  known.calls?.start();
  // #endif
  try {
    return work();
  } finally {
    // #if webgl
    known.calls?.stop();
    // #endif
    // #if share
    if (share?.context) leave(share);
    // #endif
  }
}

async function open(known) {
  // #if share
  const { share, quality } = known;
  const device = share?.device;
  if (device) {
    // Only the page can replace it.
    if (device === known.device) throw new Error("the shared device is lost");
    known.device = device;
    return openOn(device, quality);
  }
  if (share) {
    // Those of a context that was lost are gone.
    share.vertices = undefined;
    enter(share);
    try {
      // With WebGL this never waits for the browser, so nobody else draws meanwhile.
      const gpu = await Gpu.open(known.canvas, quality, true);
      share.vertices = share.context.getParameter(share.context.VERTEX_ARRAY_BINDING);
      return gpu;
    } finally {
      leave(share);
    }
  }
  // #endif
  return Gpu.open(known.canvas, known.quality, false);
}

Object.defineProperty(Viewer.prototype, "canvas", {
  get() {
    return viewers.get(this).canvas;
  },
});

/** Tells the page. What goes wrong there must not disturb the viewer. */
function tell(viewer, event, ...details) {
  for (const listener of viewers.get(viewer).listeners[event]) queueMicrotask(() => listener(...details));
}

Viewer.prototype.on = function (event, listener) {
  const all = viewers.get(this).listeners[event];
  if (!all) throw new Error(`there is no event ${event}`);
  all.add(listener);
  return () => all.delete(listener);
};

/** The canvases that viewers draw to. */
const taken = new WeakSet();
// #if webgl

/** How many frames browsers need to give back what was deleted. It was measured with 10 and 24. */
const FRAMES = 24;

function clear(gl) {
  gl.bindFramebuffer(gl.FRAMEBUFFER, null);
  gl.disable(gl.SCISSOR_TEST);
  gl.colorMask(true, true, true, true);
  gl.clearColor(0, 0, 0, 0);
  gl.clear(gl.COLOR_BUFFER_BIT);
}

/** With WebGL, browsers give back what was deleted only while the page gets some more pictures. */
function wipe(canvas) {
  const gl = canvas.getContext("webgl2");
  let left = FRAMES;
  let helped = false;
  const next = () => {
    if (taken.has(canvas) || gl.isContextLost()) return;
    clear(gl);
    // What nobody can see does not count.
    if (!helped && !canvas.getClientRects().length) {
      helped = true;
      stir(canvas.ownerDocument);
    }
    if (--left) requestAnimationFrame(next);
  };
  requestAnimationFrame(next);
}

/** The frames that the canvas of `stir` still gets. All share one, because pages can have only a few. */
let stirring = 0;

/** Keeps the page drawing for some frames, with an empty canvas of one pixel. */
function stir({ body }) {
  const runs = stirring > 0;
  stirring = FRAMES;
  if (runs) return;
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1;
  canvas.ariaHidden = "true";
  canvas.style.cssText = "all: initial; position: fixed; left: 0; top: 0; z-index: 2147483647; pointer-events: none";
  const gl = canvas.getContext("webgl2");
  body.append(canvas);
  const next = () => {
    if (gl) clear(gl);
    if (gl && --stirring > 0) return requestAnimationFrame(next);
    stirring = 0;
    canvas.remove();
    gl?.getExtension("WEBGL_lose_context")?.loseContext();
  };
  requestAnimationFrame(next);
}
// #endif

/** Lets what still loads or draws notice that a viewer is gone. */
function watchFree({ prototype }) {
  const { free } = prototype;
  prototype.free = prototype[Symbol.dispose ?? "free"] = function () {
    const known = viewers.get(this);
    if (known.isFreed) return;
    known.isFreed = true;
    urgent.delete(this);
    within(known, () => free.call(this));
    // #if share
    // What still loads must not bind these again, because they are deleted now.
    if (known.share) known.share.vertices = undefined;
    // #endif
    taken.delete(known.canvas);
    // #if webgl
    if (isWebgl && !known.share) wipe(known.canvas);
    // #endif
  };
}

/** Lets a page free something again, which throws in the core: a `remove` for example freed it already. */
function freeOnce({ prototype }) {
  const { free } = prototype;
  prototype.free = prototype[Symbol.dispose ?? "free"] = function () {
    if (this.__wbg_ptr) free.call(this);
  };
}

/** Makes `free` of all classes of a core safe for pages. */
function watchAll(classes) {
  watchFree(classes.Viewer);
  freeOnce(classes.Avatar);
  freeOnce(classes.Motion);
  // #if props
  freeOnce(classes.Prop);
  // #endif
  // #if shaders
  freeOnce(classes.Shader);
  // #endif
}
watchAll(webgpu);

export async function createViewer(canvas, options = {}) {
  for (const name of ["convert", "lipsync", "unity"]) if (options[name]) places[name] = options[name];
  const { images = "gpu", quality = "medium", maxPixelRatio = 2 } = options;
  if (!["low", "medium", "high"].includes(quality)) throw new Error(`${quality} is not a quality`);
  // #if share
  // The page may change its own object, and `open` changes this one.
  const share = options.share && Object.create(options.share);
  if (share && !share.device && !share.context) throw new Error("share needs a device or a context");
  if (share) canvas = share.context?.canvas;
  // #endif
  if (images !== "gpu" && images !== "workers") throw new Error(`${images} cannot prepare images`);
  // #if webgl
  await start(options);
  // #if webgpu
  const graphics = wanted(options);
  if (graphics && isWebgl !== (graphics === "webgl")) {
    throw new Error(`this page already draws with ${isWebgl ? "WebGL" : "WebGPU"}`);
  }
  // #else
  // #if share
  if (share?.device) throw new Error("this part of oxivrm only draws with WebGL");
  // #endif
  // #endif
  // #else
  if (!navigator.gpu) throw failure("no-gpu", "this browser has no WebGPU");
  await start(options);
  // #endif
  const listeners = { lost: new Set(), restored: new Set(), gaveUp: new Set() };
  const counts = { resets: 0, loading: 0, shortages: 0 };
  const known = { canvas, quality, images, maxPixelRatio, listeners, sources: new Map(), shaders: new Map(), ...counts };
  // #if share
  known.share = share;
  // #endif
  let gpu;
  if (canvas) taken.add(canvas);
  try {
    gpu = await open(known);
  } catch (error) {
    taken.delete(canvas);
    throw failure("no-gpu", error.message, error);
  }
  // #if webgl
  if (isWebgl) known.calls = withoutRepeats(known.share?.context ?? canvas.getContext("webgl2"));
  // #endif
  const viewer = within(known, () => new Viewer(canvas, gpu));
  viewers.set(viewer, known);
  watchLoss(viewer);
  makeAtOnce(viewer);
  return viewer;
}

/** Waits for what the page may have begun to fetch by itself. */
async function arrive(source) {
  try {
    source = await source;
    if (!(source instanceof Response)) return source;
    if (!source.ok) throw failure("not-found", `${source.url} cannot be loaded: ${source.status}`);
    return source;
  } catch (error) {
    if (error.code || error.name === "AbortError") throw error;
    throw failure("not-found", `the file cannot be loaded: ${error.message}`, error);
  }
}

/** What the first bytes of a VRM file say: its size, and where the part ends that lists what is in it. */
function sizesOf(bytes, length) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, length);
  // They spell "glTF". Then come the version, the size, and the size and kind of the first part.
  if (length < 20 || view.getUint32(0, true) !== 0x46546c67) return [];
  return [view.getUint32(8, true), 20 + view.getUint32(12, true)];
}

/**
 * Reads a file, and says how far it is, because a busy disk or network can take long. `early` gets the
 * beginning as soon as it says what is in the file, unless the file comes all at once.
 */
async function read(source, { progress, signal, early } = {}) {
  source = await arrive(source);
  if (source instanceof Uint8Array) return source;
  if (source instanceof ArrayBuffer) return new Uint8Array(source);
  let stream;
  let size;
  if (source instanceof Blob) {
    if (!progress && !signal) return new Uint8Array(await source.arrayBuffer());
    [stream, size] = [source.stream(), source.size];
  } else {
    const response = source instanceof Response ? source : await request(source, signal);
    // The length is that of the compressed file, if there is one.
    if (!response.headers.get("content-encoding")) size = Number(response.headers.get("content-length"));
    if (!response.body || (!early && !(progress && size))) {
      const whole = new Uint8Array(await response.arrayBuffer());
      progress?.(1);
      return whole;
    }
    stream = response.body;
  }
  // Who made a response may still need what it is made of.
  const isOurs = !(source instanceof Response);
  // The size is only a guess: pages are not told that a file from another site was compressed.
  const most = 2 ** 26;
  let bytes = new Uint8Array(Math.min(size || 2 ** 16, most));
  let length = 0;
  try {
    const reader = stream.getReader();
    for (let part = await reader.read(); !part.done; part = await reader.read()) {
      if (signal?.aborted) {
        reader.cancel();
        signal.throwIfAborted();
      }
      const needed = length + part.value.length;
      if (needed > bytes.length) {
        if (!size && !length) size = sizesOf(part.value, needed)[0];
        const twice = bytes.length * 2;
        const larger = new Uint8Array(Math.max(needed, size > needed ? Math.min(size, Math.max(twice, most)) : twice));
        larger.set(bytes.subarray(0, length));
        bytes = larger;
      }
      bytes.set(part.value, length);
      if (isOurs) forget(part.value);
      length = needed;
      if (early && sizesOf(bytes, length)[1] <= length) {
        early(bytes.subarray(0, length));
        early = undefined;
      }
      if (size) progress?.(Math.min(length / size, 1));
    }
  } catch (error) {
    if (error.name === "AbortError" || signal?.aborted) throw error;
    throw failure("not-found", `the file cannot be loaded: ${error.message}`, error);
  }
  if (!size) progress?.(1);
  return bytes.subarray(0, length);
}

export async function loadMotion(source) {
  let bytes = await read(source);
  await start({});
  // #if unpack
  bytes = await unpacked(bytes);
  // #endif
  // #if convert
  try {
    return new Motion(bytes);
  } catch {
    const { toVrma } = await converter();
    return reading(() => new Motion(toVrma(bytes)));
  }
  // #else
  return reading(() => new Motion(bytes));
  // #endif
}

/** Lets the page react and draw. Unlike timers, this is not slowed down in hidden tabs. */
const pause = () =>
  new Promise((resolve) => {
    const { port1, port2 } = new MessageChannel();
    port1.onmessage = () => {
      port1.close();
      resolve();
    };
    port2.postMessage(0);
  });

/** Not every browser tells, and with WebGL there is none. */
function deviceOf(viewer) {
  const { canvas, share } = viewers.get(viewer);
  return share?.device ?? canvas?.getContext("webgpu")?.getConfiguration?.()?.device;
}

/** By graphics card: the pipelines that are ready, and when those that images need are. */
const pipelines = new WeakMap();

/**
 * Makes the pipelines that something needs. A browser makes several at once and in the background
 * if asked for them with other functions than those that wgpu calls, and answers later. So this
 * first lets wgpu ask for all of them, hands it nothing, and has them ready when it asks again.
 * `rehearse` lets it ask, and without it those that images need are made.
 */
async function makeAtOnce(viewer, rehearse) {
  // #if webgl
  if (isWebgl && rehearse) return makeProgramsAtOnce(viewer, rehearse);
  // #endif
  // #if webgpu
  const device = deviceOf(viewer);
  if (!device) return;
  let known = pipelines.get(device);
  const kinds = ["createRenderPipeline", "createComputePipeline"];
  // Pipelines, layouts and shaders say nothing about themselves here, but have labels.
  const name = (kind, settings) => kind + JSON.stringify(settings);
  if (!known) {
    known = { ready: new Map(), asked: new Map() };
    pipelines.set(device, known);
    for (const kind of kinds) {
      device[kind] = (settings) =>
        known.ready.get(name(kind, settings)) ?? GPUDevice.prototype[kind].call(device, settings);
    }
  }
  const asked = [];
  const usual = kinds.map((kind) => device[kind]);
  for (const kind of kinds) {
    device[kind] = (settings) => {
      const key = name(kind, settings);
      if (!known.asked.has(key)) {
        known.asked.set(key, device[`${kind}Async`](settings).then((made) => known.ready.set(key, made)));
      }
      asked.push(known.asked.get(key));
      return {};
    };
  }
  try {
    if (rehearse) rehearse();
    else if (viewers.get(viewer).images === "gpu") viewer.rehearseImages();
  } finally {
    kinds.forEach((kind, i) => (device[kind] = usual[i]));
  }
  // If one fails, wgpu asks for it again and reports why.
  const all = Promise.allSettled(asked);
  if (!rehearse) known.images = all;
  await all;
  // #endif
}

// #if webgl
/**
 * The same with WebGL, whose programs also compile in the background until someone asks how it went,
 * which wgpu does right away. So this answers for the browser, and waits. Returns the programs, each
 * with its text, for `handOver`.
 */
async function makeProgramsAtOnce(viewer, rehearse) {
  const gl = viewers.get(viewer).canvas.getContext("webgl2");
  if (!gl || gl.isContextLost()) return;
  const done = gl.getExtension("KHR_parallel_shader_compile")?.COMPLETION_STATUS_KHR;
  // Without it, nobody can tell when they are ready.
  if (!done) return;
  const programs = [];
  let text = "";
  const answers = {
    getShaderParameter: () => true,
    getShaderInfoLog: () => "",
    shaderSource(shader, part) {
      text += part;
      WebGL2RenderingContext.prototype.shaderSource.call(gl, shader, part);
    },
    getProgramParameter: () => true,
    getProgramInfoLog: () => "",
    getUniformBlockIndex: () => 0,
    getUniformLocation: () => null,
    uniformBlockBinding() {},
    uniform1i() {},
    useProgram() {},
    linkProgram(program) {
      programs.push({ program, text });
      text = "";
      WebGL2RenderingContext.prototype.linkProgram.call(gl, program);
    },
    // It would stop compiling.
    deleteProgram() {},
  };
  answering(gl, answers, () => within(viewers.get(viewer), rehearse));
  const isReady = ({ program }) => gl.isContextLost() || gl.getProgramParameter(program, done);
  while (!programs.every(isReady)) await new Promise((resolve) => setTimeout(resolve, 10));
  return programs;
}

/** Answers for the browser while `work` runs. */
function answering(gl, answers, work) {
  Object.assign(gl, answers);
  try {
    return work();
  } finally {
    for (const name of Object.keys(answers)) delete gl[name];
  }
}

/** Gives wgpu these programs when it asks for the same ones again, which it does in the same order. */
function handOver(viewer, programs, make) {
  const gl = viewers.get(viewer).canvas.getContext("webgl2");
  if (!gl || gl.isContextLost()) return;
  const usual = WebGL2RenderingContext.prototype;
  let known;
  let text = "";
  let shaders = [];
  const answers = {
    createProgram() {
      known = programs.shift();
      return known ? known.program : usual.createProgram.call(gl);
    },
    shaderSource(shader, part) {
      text += part;
      usual.shaderSource.call(gl, shader, part);
    },
    // Only `linkProgram` knows whether they are needed.
    compileShader: (shader) => shaders.push(shader),
    getShaderParameter: () => true,
    getShaderInfoLog: () => "",
    attachShader() {},
    linkProgram(program) {
      if (text !== known?.text) {
        // It is another one after all.
        for (const old of usual.getAttachedShaders.call(gl, program)) usual.detachShader.call(gl, program, old);
        for (const shader of shaders) {
          usual.compileShader.call(gl, shader);
          usual.attachShader.call(gl, program, shader);
        }
        usual.linkProgram.call(gl, program);
      }
      text = "";
      shaders = [];
    },
  };
  answering(gl, answers, () => within(viewers.get(viewer), make));
}

/** Throws away programs that nobody took. */
function dropPrograms(viewer, programs) {
  const gl = programs?.length && viewers.get(viewer).canvas.getContext("webgl2");
  if (gl) programs.splice(0).forEach(({ program }) => gl.deleteProgram(program));
}
// #endif

/** Hands images that the browser can read to the graphics card. Returns the others. */
async function sendBitmaps(viewer, loading, signal) {
  if (viewers.get(viewer).images === "workers") return [...Array(loading.count).keys()];
  const rest = [];
  const ready = pipelines.get(deviceOf(viewer))?.images;
  let next = 0;
  const work = async () => {
    while (next < loading.count && !signal?.aborted) {
      const index = next++;
      try {
        if (!loading.takesBitmap(index)) throw undefined;
        const bitmap = await readBitmap(loading.file(index) ?? new Uint8Array());
        await ready;
        if (!signal?.aborted) loading.addBitmap(index, bitmap);
        bitmap.close();
      } catch {
        rest.push(index);
      }
    }
  };
  // Each image takes memory until it is on the graphics card.
  await Promise.all(Array.from({ length: 6 }, work));
  return rest;
}

/** Starts a web worker. Browsers refuse files from other sites, but one from here may load them. */
function startWorker() {
  const url = new URL(workerUrl, location.href);
  if (url.origin === location.origin || !url.protocol.startsWith("http")) return new Worker(url);
  const loader = URL.createObjectURL(new Blob([`importScripts(${JSON.stringify(url.href)})`], { type: "text/javascript" }));
  const worker = new Worker(loader);
  // The browser has read it by the first message, or failed to.
  const revoke = () => URL.revokeObjectURL(loader);
  worker.addEventListener("message", revoke, { once: true });
  worker.addEventListener("error", revoke, { once: true });
  return worker;
}

/** Gives memory back at once. Pages often stand still after loading, and browsers then keep it for long. */
const forget = (bytes) => bytes.buffer.transfer?.(0);

/** Prepares other images in web workers, so that the page keeps moving. */
async function prepareAll(viewer, loading, images, signal) {
  const total = images.length;
  const cores = navigator.hardwareConcurrency || 4;
  // Each worker takes the memory of an image. Phones have fewer than 12 cores.
  const count = Math.min(cores < 12 ? 4 : 6, Math.max(1, cores - 1), total);
  // A large image that comes last would keep everyone waiting.
  images.sort((a, b) => loading.size(b) - loading.size(a));
  const module = await core;
  let ktx2;
  let forWorkers = {};
  // #if unpack
  if (loading.hasKtx2 && total) {
    const images = await unpacker("images");
    forWorkers = { images };
    ktx2 = async (file) => (await import("./unpack.js")).readKtx2(images, file);
  }
  // #endif
  let next = 0;
  let warned = false;
  const inAdvance = [];
  const work = () =>
    new Promise((resolve, reject) => {
      // The images that the worker has, in its order.
      const given = [];
      let worker;
      // Ending the worker is also what gives its memory back.
      const end = () => {
        worker?.terminate();
        resolve();
      };
      // Some pages do not allow workers. Then the page has to do it, and stutters.
      const alone = async () => {
        if (!warned) console.warn("oxivrm: web workers do not start here, so the page stutters while something loads");
        warned = true;
        worker?.terminate();
        worker = undefined;
        for (let index; (index = given.shift() ?? images[next++]) !== undefined; ) {
          await pause();
          try {
            const image = await prepare(loading.file(index) ?? new Uint8Array(), loading.settings(index), ktx2);
            within(viewers.get(viewer), () => loading.add(index, image));
          } catch {
            // Rust reports it as a warning.
          }
        }
        resolve();
      };
      /** Sends the next image. */
      const give = () => {
        const index = images[next++];
        given.push(index);
        const file = loading.file(index) ?? new Uint8Array();
        worker.postMessage({ file, settings: loading.settings(index) }, [file.buffer]);
      };
      // The page can be busy when the worker has finished one, so it gets another in advance. Not the
      // last ones, which go to whoever is free.
      const giveMore = () => total - next >= count && give();
      /** Hands over what is ready. */
      const go = (image) => {
        try {
          const index = given.shift();
          if (image) {
            within(viewers.get(viewer), () => loading.add(index, image));
            forget(image[4]);
          }
          if (signal?.aborted) return end();
          giveMore();
          if (!given.length) next < total ? give() : end();
        } catch (error) {
          // Nobody else would notice, and loading would never end.
          worker.terminate();
          reject(error);
        }
      };
      try {
        worker = startWorker();
      } catch {
        return alone();
      }
      worker.onmessage = ({ data }) => go(data);
      worker.onerror = (event) => {
        event.preventDefault();
        alone();
      };
      worker.postMessage({ module, ...forWorkers });
      give();
      inAdvance.push(giveMore);
    });
  const all = Array.from({ length: count }, work);
  // The last worker has the smallest image, so it gets the next large one.
  for (const giveMore of inAdvance.reverse()) giveMore();
  await Promise.all(all);
}

/** Reads a file and prepares everything that is in it. `begin` gets its content. */
async function readAll(viewer, source, begin, options = {}) {
  const { signal } = options;
  const known = viewers.get(viewer);
  const { resets } = known;
  // Programs are gone after a reset, even if the graphics card is back.
  const isSameCard = () => resets === known.resets;
  // The graphics card can prepare for the materials while the rest of the file arrives.
  let started;
  const early = (part) => {
    started = makeAtOnce(viewer, () => viewer.rehearseEarly(part, options.neckShadow ?? 1)).catch(() => {});
  };
  let loading;
  try {
    let bytes = await read(source, { ...options, early });
    // #if unity
    bytes = await converted(bytes);
    // #endif
    // #if unpack
    bytes = await unpacked(bytes);
    // #endif
    signal?.throwIfAborted();
    loading = within(known, () => begin(bytes));
  } catch (error) {
    // #if webgl
    if (isWebgl) started?.then((programs) => isSameCard() && dropPrograms(viewer, programs));
    // #endif
    throw error;
  }
  let failed = false;
  // If one part of the work fails, the others stop too.
  const stop = {
    get aborted() {
      return failed || known.isFreed || signal?.aborted;
    },
  };
  const steps = async () => {
    do await pause();
    while (!stop.aborted && within(known, () => loading.step()));
  };
  const images = async () => prepareAll(viewer, loading, await sendBitmaps(viewer, loading, stop), stop);
  const makeAll = async () => {
    // Web workers should have their first images before the page is busy with this.
    await pause();
    let programs = await started;
    if (!programs?.length) programs = await makeAtOnce(viewer, () => viewer.rehearse(loading));
    // #if webgl
    if (!isWebgl || !programs || !isSameCard()) return;
    try {
      if (!stop.aborted) handOver(viewer, programs, () => viewer.prepareFor(loading));
    } finally {
      dropPrograms(viewer, programs);
    }
    // #endif
  };
  const parts = [makeAll(), images(), steps()];
  try {
    await Promise.all(parts);
    signal?.throwIfAborted();
    // The graphics card may be gone some time before the viewer hears of it. After a reset, `load` begins again.
    if (!(await loading.settle()) && !(await isLost(viewer, resets))) {
      throw failure("gpu-lost", "the graphics card does not answer");
    }
    await pause();
    signal?.throwIfAborted();
  } catch (error) {
    failed = true;
    await Promise.allSettled(parts);
    release(loading);
    throw error;
  }
  return loading;
}

const GAVE_UP = "the graphics card was reset too often";

/** Whether the graphics card is gone, will be in the next seconds, or was and is back since there were `resets`. */
async function isLost(viewer, resets) {
  const known = viewers.get(viewer);
  const isGone = () => viewer.lost || resets !== known.resets;
  for (let i = 0; i < 20 && !isGone(); i++) await new Promise((resolve) => setTimeout(resolve, 100));
  return isGone();
}

/** Frees something after an error. If that fails too, the first error is the one to tell. */
function release(thing) {
  try {
    thing.free();
  } catch (error) {
    console.warn("oxivrm: the memory of a failed file stays in use:", error);
  }
}

/** Loads something and remembers where it came from, for when the graphics card is reset. */
async function load(viewer, source, begin, options) {
  const known = viewers.get(viewer);
  known.loading++;
  try {
    source = await arrive(source);
    // The browser keeps blobs outside of the memory of the page.
    if (source instanceof ArrayBuffer || ArrayBuffer.isView(source)) source = new Blob([source]);
    let file;
    // A response can be read only once, and a graphics card that is reset needs the file again.
    const keep = () => {
      if (file && source instanceof Response) source = new Blob([file]);
    };
    for (;;) {
      keep();
      await known.recovering;
      if (known.isFreed) throw new DOMException("the viewer was freed meanwhile", "AbortError");
      if (known.gaveUp) throw failure("gpu-lost", GAVE_UP);
      const { resets } = known;
      const before = viewer.shortages;
      let loading;
      try {
        loading = await readAll(viewer, source, (bytes) => begin((file = bytes), true), options);
      } catch (error) {
        if (known.isFreed) continue;
        if (error.code || error.name === "AbortError" || (!viewer.lost && resets === known.resets)) throw error;
        // It failed because the graphics card was taken away. The next try waits until it is back.
        if (viewer.lost) recover(viewer);
        continue;
      }
      if (known.isFreed) {
        loading.free();
        continue;
      }
      // What is ready belongs to a graphics card that is gone.
      if (viewer.lost || resets !== known.resets) {
        loading.free();
        if (viewer.lost) recover(viewer);
        continue;
      }
      const made = within(known, () => viewer.finish(loading));
      keep();
      forget(file);
      // If the graphics card is reset meanwhile, `recover` reads this file again.
      known.sources.set(made.key, { source, begin });
      await viewer.answer();
      if (known.isFreed) {
        made.free();
        continue;
      }
      // Something without its textures would spoil the whole picture.
      if (resets === known.resets && viewer.shortages > before) {
        viewer.remove(made);
        made.free();
        throw failure("out-of-memory", "the graphics card has not enough memory for this file");
      }
      return made;
    }
  } finally {
    known.loading--;
    if (!known.isFreed) known.shortages = viewer.shortages;
  }
}

Viewer.prototype.load = function (source, options = {}) {
  const { touch = false, neckShadow = 1 } = options;
  return load(this, source, (bytes, first) => reading(() => this.beginAvatar(bytes, first, touch === true, neckShadow)), options);
};
// #if props

Viewer.prototype.loadProp = function (source, options) {
  return load(this, source, (bytes) => reading(() => this.beginProp(bytes)), options);
};

Viewer.prototype.useLampsOf = function (prop, brightness) {
  this.setLamps(prop?.key, brightness);
};
// #endif

Viewer.prototype.setFirstPerson = function (avatar, fov) {
  this.setEyes(avatar?.key, fov);
};

Viewer.prototype.setReflections = async function (source, { brightness = 1, turn = 0, diffuse = 0, toon = 0 } = {}) {
  const known = viewers.get(this);
  if (!source || source === "studio") {
    within(known, () => this.setSurroundings(source ? brightness : undefined, turn, diffuse, toon, 0));
    return;
  }
  if (source.colors) {
    within(known, () => this.setSurroundings(brightness, turn, diffuse, toon, source.width, undefined, source.colors));
    return;
  }
  const image = await createImageBitmap(new Blob([await read(source)])).catch(badFile);
  // Reflections show no more than that.
  const [width, height] = [512, 256];
  const context = new OffscreenCanvas(width, height).getContext("2d");
  context.drawImage(image, 0, 0, width, height);
  image.close();
  const { data } = context.getImageData(0, 0, width, height);
  within(known, () => this.setSurroundings(brightness, turn, diffuse, toon, width, new Uint8Array(data.buffer)));
};

// #if shaders

/** The pixels of pictures, one after the other, as large as the largest. */
async function pixelsOf(pictures) {
  const all = await Promise.all(pictures.map(async (picture) => {
    // Its numbers stay as they are. A canvas would lose the colors where nothing shows.
    if (picture.data) return picture;
    const isFile = typeof picture === "string" || picture instanceof URL || picture instanceof Blob;
    const image = isFile ? new Blob([await read(picture)]) : picture;
    return createImageBitmap(image, { colorSpaceConversion: "none" }).catch(badFile);
  }));
  const [width, height] = ["width", "height"].map((side) => Math.max(1, ...all.map((one) => one[side])));
  const pixels = new Uint8Array(width * height * 4 * all.length);
  for (const [i, one] of all.entries()) {
    let { data } = one;
    if (!data || one.width !== width || one.height !== height) {
      const context = new OffscreenCanvas(width, height).getContext("2d", { willReadFrequently: true });
      const image = data ? await createImageBitmap(new ImageData(new Uint8ClampedArray(data), one.width, one.height)) : one;
      context.drawImage(image, 0, 0, width, height);
      image.close();
      ({ data } = context.getImageData(0, 0, width, height));
    }
    pixels.set(data, width * height * 4 * i);
  }
  return [width, height, pixels];
}

async function compileShader(viewer, shader, { pictures = [], numbers = false }) {
  const [width, height, pixels] = await pixelsOf(pictures);
  // It was freed meanwhile.
  if (!shader.__wbg_ptr || viewers.get(viewer).isFreed) return;
  await within(viewers.get(viewer), () => viewer.compile(shader, width, height, numbers, pixels));
}

Viewer.prototype.createShader = async function (code, options = {}) {
  const known = viewers.get(this);
  const shader = new Shader(code, options);
  for (;;) {
    await known.recovering;
    if (known.isFreed) throw new DOMException("the viewer was freed meanwhile", "AbortError");
    if (known.gaveUp) throw failure("gpu-lost", GAVE_UP);
    const { resets } = known;
    const mistake = await compileShader(this, shader, options).then(() => undefined, (error) => error);
    if (known.isFreed) continue;
    if (this.lost) recover(this);
    else if (resets === known.resets) {
      if (mistake) {
        shader.free();
        throw mistake.code ? mistake : failure("bad-shader", mistake.message, mistake);
      }
      known.shaders.set(shader, options);
      const { free } = shader;
      shader.free = shader[Symbol.dispose ?? "free"] = () => {
        known.shaders.delete(shader);
        free.call(shader);
      };
      return shader;
    }
  }
};

Viewer.prototype.prepareShader = async function (shader, avatar, which) {
  const known = viewers.get(this);
  const { resets } = known;
  const make = (rehearse) => this.prepareMaterials(shader, avatar, which, rehearse);
  const programs = await makeAtOnce(this, () => make(true));
  const isGone = () => known.isFreed || this.lost || resets !== known.resets || !shader.__wbg_ptr || !avatar.__wbg_ptr;
  // #if webgl
  if (isWebgl) {
    if (programs?.length && !isGone()) handOver(this, programs, () => make(false));
    if (!known.isFreed) dropPrograms(this, programs);
    return;
  }
  // #endif
  // #if webgpu
  if (isGone()) return;
  within(known, () => make(false));
  // The shader has them now, and nothing else can use them.
  const { ready, asked } = pipelines.get(deviceOf(this)) ?? {};
  for (const all of ready ? [ready, asked] : []) {
    for (const name of [...all.keys()]) if (name.includes(" of own.wgsl ")) all.delete(name);
  }
  // #endif
};

Avatar.prototype.setShader = function (shader, which) {
  return shader ? this.wear(shader, which) : this.undress(which);
};
// #endif

Viewer.prototype.remove = function (shown) {
  viewers.get(this).sources.delete(shown.key);
  // #if lipsync
  listeners.get(shown)?.stop();
  // #endif
  this.drop(shown.key);
};

// #if webgl

/** With WebGL the canvas says when the graphics card can be used again. */
async function contextIsBack(canvas) {
  if (!isWebgl || !canvas.getContext("webgl2")?.isContextLost()) return;
  await new Promise((resolve) => canvas.addEventListener("webglcontextrestored", resolve, { once: true }));
}
// #endif

async function pageIsVisible() {
  while (document.hidden) {
    await new Promise((resolve) => document.addEventListener("visibilitychange", resolve, { once: true }));
  }
}

/**
 * Waits until connecting again makes sense, and returns whether the page is in the background then.
 * Phones take the graphics card from such pages because they need its memory, so there it waits for
 * the page to be seen. Others get one try each time that they are hidden, in case it is taken again.
 */
async function mayConnect(known) {
  if (document.hidden && !known.hasTried && !matchMedia("(pointer: coarse)").matches) {
    known.hasTried = true;
    document.addEventListener("visibilitychange", () => (known.hasTried = false), { once: true });
    return true;
  }
  await pageIsVisible();
  return false;
}

/** Viewers that a page draws while they have no graphics card. Those that it hides wait for them. */
const urgent = new Set();

/** Also a viewer that is not drawn comes back, so that it is ready when it is shown. */
function watchLoss(viewer) {
  const known = viewers.get(viewer);
  // #if share
  // Only the page can replace such a device, and then it draws.
  if (known.share?.device) return;
  // #endif
  viewer.untilLost().then(() => {
    if (!known.isFreed && !known.gaveUp && viewer.lost) recover(viewer);
  });
}

/** Connects to the graphics card again, and sends it every avatar and prop again. */
function recover(viewer) {
  const known = viewers.get(viewer);
  known.recovering ??= (async () => {
    tell(viewer, "lost");
    // Seconds. The browser may need a while until it has a graphics card again.
    for (const wait of [0, 1, 3, 10, 30]) {
      await new Promise((resolve) => setTimeout(resolve, wait * 1000));
      let isHidden = await mayConnect(known);
      try {
        // #if webgl
        await contextIsBack(known.canvas);
        // #endif
        const gpu = await open(known);
        if (known.isFreed) return within(known, () => gpu.free());
        within(known, () => viewer.replaceGpu(gpu));
        watchLoss(viewer);
        // It counts from the start.
        known.shortages = 0;
        makeAtOnce(viewer);
        known.resets++;
      } catch (error) {
        if (known.isFreed) return;
        console.warn("oxivrm: the graphics card does not answer:", error);
        continue;
      }
      for (let i = 0; i < 100 && urgent.size && !urgent.has(viewer); i++) {
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      // #if shaders
      for (const [shader, options] of known.shaders) {
        if (known.isFreed) return;
        if (viewer.lost) break;
        await compileShader(viewer, shader, options).catch((error) => {
          console.warn("oxivrm: a shader cannot be made again, so materials look as usual:", error);
        });
      }
      // #endif
      const files = [...known.sources];
      for (const [key, { source, begin }] of files) {
        if (known.isFreed) return;
        if (viewer.lost) break;
        try {
          const loading = await readAll(viewer, source, (bytes) => begin(bytes, false));
          within(known, () => viewer.renew(key, loading));
        } catch (error) {
          if (known.isFreed) return;
          if (isHidden) {
            // A computer that wakes up may have no network yet. When someone looks, it probably has.
            isHidden = false;
            await pageIsVisible();
            files.push([key, { source, begin }]);
            continue;
          }
          console.warn("oxivrm: a file cannot be read again, so it stays invisible:", error);
        }
      }
      if (!viewer.lost) return tell(viewer, "restored");
    }
    console.error(`oxivrm: ${GAVE_UP}, so nothing is drawn anymore`);
    known.gaveUp = true;
    tell(viewer, "gaveUp", failure("gpu-lost", GAVE_UP));
  })().finally(() => {
    known.recovering = undefined;
    urgent.delete(viewer);
  });
  return known.recovering;
}

function move(viewer, seconds, afterAnimations) {
  const { gaveUp, recovering } = viewers.get(viewer);
  if (!gaveUp && (viewer.lost || recovering)) {
    urgent.add(viewer);
    recover(viewer);
  }
  // #if lipsync
  for (const listener of listeners.values()) listener.hear();
  // #endif
  viewer.animate(seconds);
  afterAnimations?.(seconds);
}

function tellShortages(viewer) {
  const known = viewers.get(viewer);
  // While something loads, it is `load` that fails.
  if (viewer.shortages > known.shortages && !known.loading) {
    known.shortages = viewer.shortages;
    throw failure("out-of-memory", "the graphics card has not enough memory for the picture");
  }
}

Viewer.prototype.frame = function (seconds, afterAnimations) {
  move(this, seconds, afterAnimations);
  this.draw(seconds);
  tellShortages(this);
};
// #if share

/** Textures of the core that other libraries can read. */
const readable = new WeakSet();

Viewer.prototype.frameApart = function (seconds, seenBy, afterAnimations) {
  const all = Array.isArray(seenBy) ? seenBy : [seenBy];
  move(this, seconds, afterAnimations);
  const known = viewers.get(this);
  const seen = within(known, () => all.map(({ width, height, view, projection, near, objects }, i) => {
    this.setCameraMatrices(view, projection, near);
    if (known.hadObjects || objects) this.setObjects(objects?.depth, objects?.side ?? 0, objects?.matrix ?? []);
    known.hadObjects = objects !== undefined;
    const apart = this.drawApart(seconds, width, height, i, all.length);
    const gl = known.share?.context;
    for (const [texture, filter] of gl && apart ? [[apart.color, gl.LINEAR], [apart.depth, gl.NEAREST], [apart.shadow?.depth, gl.NEAREST]] : []) {
      if (!texture || readable.has(texture)) continue;
      readable.add(texture);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, texture);
      for (const name of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, name, filter);
      for (const name of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, name, gl.CLAMP_TO_EDGE);
    }
    return apart;
  }));
  tellShortages(this);
  // Without a graphics card there is nothing for any of them.
  if (!seen?.every(Boolean)) return undefined;
  return Array.isArray(seenBy) ? seen : seen[0];
};
// #if touch

Viewer.prototype.pickRay = function (avatar, origin, direction) {
  return this.pickAlong(avatar, new Float32Array([...origin, ...direction]));
};
// #endif
// #endif

Viewer.prototype.run = function (canvas, beforeFrame, afterAnimations) {
  let last;
  let request = requestAnimationFrame(function frame(now) {
    if (viewers.get(this).isFreed) return;
    request = requestAnimationFrame(frame.bind(this));
    // A tab in the background gets no frames. Do not make up for minutes at once.
    const seconds = Math.min((now - (last ?? now)) / 1000, 0.1);
    last = now;
    const { clientWidth, clientHeight } = canvas;
    const fitting = this.largestSide / Math.max(clientWidth, clientHeight, 1);
    const scale = Math.min(window.devicePixelRatio || 1, viewers.get(this).maxPixelRatio, fitting);
    const [width, height] = [clientWidth * scale, clientHeight * scale].map(Math.round);
    if (width > 0 && height > 0 && (canvas.width !== width || canvas.height !== height)) {
      canvas.width = width;
      canvas.height = height;
    }
    beforeFrame?.(seconds);
    this.frame(seconds, afterAnimations);
  }.bind(this));
  return () => cancelAnimationFrame(request);
};

Object.defineProperty(Motion.prototype, "extras", {
  get() {
    return JSON.parse(this.extrasJson) ?? undefined;
  },
  // #if record
  set(value) {
    this.setExtrasJson(JSON.stringify(value ?? null));
  },
  // #endif
});

Object.defineProperty(Avatar.prototype, "extras", {
  get() {
    return JSON.parse(this.extrasJson) ?? undefined;
  },
});

Avatar.prototype.play = function (motion, options = {}) {
  const { layer = 0, fade = 0.4, speed = 1, repeat = "loop", parts = [], add = false } = options;
  this.playOn(motion, layer, fade, speed, repeat, parts, add);
};

Avatar.prototype.addExpression = function (name, morphs) {
  this.addShapes(name, Object.keys(morphs), Object.values(morphs));
};
// #if lipsync

const mouthShapes = once(() =>
  startPart(places.lipsync ?? new URL("./oxivrm_lipsync_bg.wasm", import.meta.url), import("./oxivrm_lipsync.js")),
);

export async function prepareSpeech() {
  const part = await mouthShapes();
  if (Speech !== NotReady) return;
  freeOnce(part.Speech);
  ({ Speech } = part);
}

/** The avatars that speak what an audio node plays. */
const listeners = new Map();

Avatar.prototype.listen = function (node) {
  listeners.get(this)?.stop();
  const { context } = node;
  const analyser = new AnalyserNode(context, { fftSize: 16384 });
  const newest = new Float32Array(analyser.fftSize);
  let speech;
  const now = () => Math.round(context.currentTime * context.sampleRate);
  let begun = now();
  let heard = begun;
  node.connect(analyser);
  const stop = () => {
    if (listeners.get(this)?.stop !== stop) return;
    listeners.delete(this);
    node.disconnect(analyser);
    speech?.free();
  };
  const hear = () => {
    if (!speech) {
      begun = heard = now();
      return;
    }
    const count = Math.min(now() - heard, newest.length);
    if (count <= 0) return;
    heard = now();
    analyser.getFloatTimeDomainData(newest);
    speech.hear(newest.subarray(newest.length - count));
    speech.forgetBefore((heard - begun) / context.sampleRate - 1);
    const shape = speech.shape();
    // In silence the mouth closes, and animations get it back.
    if (shape.some((weight) => weight > 0)) this.speak(...shape);
  };
  listeners.set(this, { hear, stop });
  prepareSpeech().then(
    () => {
      if (listeners.get(this)?.stop === stop) speech = new Speech(context.sampleRate);
    },
    (error) => console.warn("oxivrm: the mouth cannot follow the sound:", error),
  );
  return stop;
};

Avatar.prototype.speakAlong = function (speech, seconds) {
  this.speak(...speech.shapeAt(seconds + this.mouthAhead));
};

export async function loadSpeech(source) {
  const [bytes] = await Promise.all([read(source), prepareSpeech()]);
  // Lip sync works with 16,000 samples a second, and the browser converts them well.
  const context = new OfflineAudioContext(1, 1, 16000);
  const sound = await context.decodeAudioData(bytes.slice().buffer).catch(badFile);
  const speech = new Speech(sound.sampleRate);
  const channels = Array.from({ length: sound.numberOfChannels }, (_, i) => sound.getChannelData(i));
  const part = new Float32Array(sound.sampleRate);
  for (let from = 0; from < sound.length; from += part.length) {
    await pause();
    const count = Math.min(part.length, sound.length - from);
    for (let i = 0; i < count; i++) {
      part[i] = channels.reduce((sum, channel) => sum + channel[from + i], 0) / channels.length;
    }
    speech.hear(part.subarray(0, count));
  }
  speech.finish();
  return speech;
}
// #endif
