import { createViewer, loadMotion } from "../dist/index.js";

const $ = (id) => document.getElementById(id);
const canvas = $("canvas");
const LIGHTS = {
  studio: ["#565b69", "#8d92a0"],
  day: ["#8bb0e0", "#e2eef6"],
  sunset: ["#5a4b89", "#f99c61"],
  night: ["#0b0f22", "#242f4b"],
  candle: ["#1c1922", "#452c18"],
  neon: ["#161130", "#551c5e"],
};
const BREEZE = [0.15, 0, 0.05];
const FACES = ["happy", "relaxed", "surprised", "sad", "angry"];

let viewer;
let avatar;
let face;
let room;
let loading;
let frames = 0;
let counted = 0;
const view = { yaw: 0, pitch: 0.04, distance: 3.6, x: 0, y: 0.85, z: 0 };

let clearing;
function say(text, isError = false) {
  clearTimeout(clearing);
  if (isError) clearing = setTimeout(say, 8000);
  $("message").hidden = !text;
  $("message").textContent = text ?? "";
  $("message").classList.toggle("error", isError);
}

function button(row, label, onclick) {
  const made = document.createElement("button");
  made.textContent = label;
  made.setAttribute("aria-pressed", "false");
  made.onclick = onclick;
  $(row).append(made);
  return made;
}

function press(row, pressed) {
  for (const other of $(row).children) other.setAttribute("aria-pressed", String(other === pressed));
}

for (const name of Object.keys(LIGHTS)) {
  const made = button("lights", name, () => {
    viewer.setLighting(name, 0.8);
    viewer.setBackground(...LIGHTS[name]);
    press("lights", made);
  });
}
press("lights", $("lights").firstChild);

function showAvatar(next) {
  if (avatar) {
    viewer.remove(avatar);
    avatar.free();
  }
  avatar = next;
  face = undefined;
  avatar.setAlive(true);
  if ($("wind").getAttribute("aria-pressed") === "true") avatar.setWind(...BREEZE);
  $("name").textContent = avatar.name || "Avatar without a name";
  const authors = avatar.authors.filter(Boolean).join(", ");
  $("by").textContent = [authors && `by ${authors}`, `VRM ${avatar.vrmVersion}`].filter(Boolean).join(", ");
  $("faces").replaceChildren();
  const faces = FACES.filter((name) => avatar.expressions.includes(name));
  $("faces-part").hidden = faces.length === 0;
  for (const name of faces) {
    const made = button("faces", name, () => {
      if (face) avatar.releaseExpression(face, 0.25);
      face = face === name ? undefined : name;
      if (face) avatar.setExpression(face, 1, 0.25);
      press("faces", face && made);
    });
  }
  $("stop").hidden = true;
  const height = Math.max(0.1, Math.min(20, avatar.height));
  Object.assign(view, { yaw: 0, pitch: 0.04, distance: height * 2.3, x: 0, y: height * 0.5, z: 0 });
  $("welcome").hidden = true;
  $("panel").hidden = false;
}

/** What is in a file: "avatar", "room", or nothing that can be shown. */
async function kindOf(file) {
  const start = new DataView(await file.slice(0, 20).arrayBuffer());
  // Unity packages are compressed.
  if (start.byteLength > 1 && start.getUint16(0) === 0x1f8b) return "avatar";
  // Binary glTF files begin with "glTF", and at 20 comes a description of what is inside.
  if (start.byteLength < 20 || start.getUint32(0) !== 0x676c5446) return;
  const inside = await file.slice(20, 20 + start.getUint32(12, true)).text();
  return /"VRM(C_vrm)?"\s*:/.test(inside) ? "avatar" : "room";
}

function leaveRoom() {
  if (room) {
    viewer.remove(room);
    room.free();
  }
  room = undefined;
  $("leave").hidden = true;
}

async function open(file, isMotion) {
  loading?.abort();
  const { signal } = (loading = new AbortController());
  try {
    say(`Reading ${file.name}…`);
    viewer = await starting;
    if (isMotion || /\.(vrma|fbx|bvh|vmd|gltf)$/i.test(file.name)) {
      if (!avatar) return say("Open an avatar first, then its animation.", true);
      const motion = await loadMotion(file);
      avatar.play(motion);
      motion.free();
      $("stop").hidden = false;
      return say();
    }
    const kind = await kindOf(file);
    signal.throwIfAborted();
    if (!kind) return say(`${file.name} is not a VRM avatar.`, true);
    const progress = (share) => {
      say(share < 1 ? `Reading ${file.name}: ${Math.floor(share * 100)}%` : `Opening ${file.name}…`);
    };
    if (kind === "avatar") {
      showAvatar(await viewer.load(file, { progress, signal }));
    } else {
      if (!viewer.loadProp) return say("This viewer was built without rooms.", true);
      const next = await viewer.loadProp(file, { progress, signal });
      leaveRoom();
      room = next;
      viewer.useLampsOf(room);
      $("leave").hidden = false;
    }
    say();
  } catch (error) {
    // Someone opened another one meanwhile.
    if (!signal.aborted) say(`${file.name} cannot be opened: ${error.message ?? error}`, true);
  }
}

for (const input of document.querySelectorAll("[data-open]")) {
  input.onchange = () => {
    if (input.files[0]) open(input.files[0], input.dataset.open === "motion");
    // The same file can be chosen again.
    input.value = "";
  };
}
let inside = 0;
addEventListener("dragenter", () => document.body.classList.toggle("dropping", ++inside > 0));
addEventListener("dragleave", () => document.body.classList.toggle("dropping", --inside > 0));
addEventListener("dragover", (event) => event.preventDefault());
addEventListener("drop", (event) => {
  event.preventDefault();
  inside = 0;
  document.body.classList.remove("dropping");
  if (event.dataTransfer.files[0]) open(event.dataTransfer.files[0]);
});

for (const button of document.querySelectorAll("[data-licenses]")) {
  button.onclick = () => {
    const text = new Blob([$("notices").textContent], { type: "text/plain;charset=utf-8" });
    window.open(URL.createObjectURL(text));
  };
}
$("stop").onclick = () => {
  avatar.stop();
  $("stop").hidden = true;
};
const toggle = (id, change) => {
  $(id).onclick = () => {
    const on = $(id).getAttribute("aria-pressed") !== "true";
    $(id).setAttribute("aria-pressed", String(on));
    change(on);
  };
};
$("leave").onclick = leaveRoom;
toggle("wind", (on) => avatar.setWind(...(on ? BREEZE : [0, 0, 0])));
toggle("plain", (on) => viewer.setPlain(on));

// One finger or the left button turns, two fingers or the right button move and zoom.
const pointers = new Map();
canvas.onpointerdown = (event) => {
  canvas.setPointerCapture(event.pointerId);
  pointers.set(event.pointerId, [event.clientX, event.clientY]);
};
canvas.onpointerup = canvas.onpointercancel = (event) => pointers.delete(event.pointerId);
canvas.oncontextmenu = (event) => event.preventDefault();
canvas.onpointermove = (event) => {
  const before = pointers.get(event.pointerId);
  if (!before) return;
  const [dx, dy] = [event.clientX - before[0], event.clientY - before[1]];
  const other = [...pointers].find(([id]) => id !== event.pointerId)?.[1];
  pointers.set(event.pointerId, [event.clientX, event.clientY]);
  if (!other && !(event.buttons & 2)) {
    view.yaw -= dx * 0.008;
    view.pitch = Math.max(-1.5, Math.min(1.5, view.pitch + dy * 0.008));
    return;
  }
  const share = other ? 0.5 : 1;
  move(-dx * share, -dy * share);
  if (other) {
    const apart = (point) => Math.hypot(point[0] - other[0], point[1] - other[1]) || 1;
    const [x, y] = [(event.clientX + other[0]) / 2, (event.clientY + other[1]) / 2];
    zoom(apart(before) / apart([event.clientX, event.clientY]), x, y);
  }
};
/** Moves the view by pixels on the screen. */
function move(right, down) {
  const meters = (view.distance * 0.54) / canvas.clientHeight;
  const [sin, cos, tilt] = [Math.sin(view.yaw), Math.cos(view.yaw), Math.sin(view.pitch)];
  view.x += (right * cos + down * tilt * sin) * meters;
  view.y -= down * Math.cos(view.pitch) * meters;
  view.z += (down * tilt * cos - right * sin) * meters;
}
/** Zooms so that what is under the pointer stays there. */
function zoom(factor, x, y) {
  const distance = Math.max(0.3, Math.min(50, view.distance * factor));
  const share = 1 - distance / view.distance;
  move((x - canvas.clientWidth / 2) * share, (y - canvas.clientHeight / 2) * share);
  view.distance = distance;
}
canvas.addEventListener("wheel", (event) => {
  event.preventDefault();
  zoom(1.0015 ** event.deltaY, event.clientX, event.clientY);
}, { passive: false });

const bytesOf = (id) => Uint8Array.from(atob($(id).textContent), (c) => c.charCodeAt(0));
const scriptOf = (id) => URL.createObjectURL(new Blob([$(id).textContent], { type: "text/javascript" }));
const webgl = {
  // Only read where it is needed.
  get wasm() {
    return bytesOf("webgl-wasm");
  },
  get worker() {
    return scriptOf("webgl-worker");
  },
};
const unpack = {
  get images() {
    return bytesOf("unpack-images");
  },
  get meshes() {
    return bytesOf("unpack-meshes");
  },
};
const graphics = new URLSearchParams(location.search).get("graphics") ?? undefined;
const [convert, lipsync, unity] = ["convert", "lipsync", "unity"].map((name) => bytesOf(`${name}-wasm`));
const files = { wasm: bytesOf("wasm"), worker: scriptOf("worker"), convert, lipsync, unity, webgl, unpack };
const starting = createViewer(canvas, { ...files, graphics });
starting.then(
  (made) => {
    viewer = made;
    document.body.dataset.ready = "";
    viewer.setBackground(...LIGHTS.studio);
    viewer.run(canvas, () => {
      const flat = Math.cos(view.pitch) * view.distance;
      const eye = [
        view.x + Math.sin(view.yaw) * flat,
        view.y + Math.sin(view.pitch) * view.distance,
        view.z + Math.cos(view.yaw) * flat,
      ];
      viewer.setCamera(...eye, view.x, view.y, view.z);
      avatar?.lookAt(...eye);
      frames++;
      const now = performance.now();
      if (avatar && now - counted > 1000) {
        const memory = (avatar.gpuBytes + viewer.gpuBytes) / 1e6;
        const rate = (frames * 1000) / (now - counted);
        $("numbers").textContent = `${rate.toFixed(0)} pictures a second, ${memory.toFixed(0)} MB of graphics memory`;
        [frames, counted] = [0, now];
      }
    });
  },
  (error) => {
    $("welcome").hidden = true;
    say(`This page cannot draw here: ${error.message ?? error}. A current browser can.`, true);
  },
);
