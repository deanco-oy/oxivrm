// What three.js in this folder finds out about the environment map of a scene. Only loaded for scenes that have one.
import * as THREE from "three";

/** Pixels along each side of the pictures that three.js draws of it. The core shows no more. */
const SIDE = 128;
/** Of the panorama for the core. */
const [WIDTH, HEIGHT] = [512, 256];
/** Where each picture looks to, and what is up in it. */
const FACES = [
  [[1, 0, 0], [0, 1, 0]], [[-1, 0, 0], [0, 1, 0]], [[0, 1, 0], [0, 0, 1]],
  [[0, -1, 0], [0, 0, -1]], [[0, 0, 1], [0, 1, 0]], [[0, 0, -1], [0, 1, 0]],
].map(([forward, up]) => {
  const [f, u] = [new THREE.Vector3(...forward), new THREE.Vector3(...up)];
  return { forward: f, up: u, right: new THREE.Vector3().crossVectors(f, u) };
});

/**
 * All directions of an environment map as `Viewer.setReflections` takes them, turned as `rotation` says. three.js draws
 * a mirror around the camera, because its maps come in many kinds, and some are only on the graphics card. It has
 * to be possible to draw now. The rest happens later.
 */
export async function panoramaOf(renderer, map, rotation) {
  const target = new THREE.WebGLRenderTarget(3 * SIDE, 2 * SIDE, { type: THREE.HalfFloatType, depthBuffer: false });
  const material = new THREE.MeshStandardMaterial({ metalness: 1, roughness: 0, side: THREE.BackSide, depthTest: false, depthWrite: false });
  const mirror = new THREE.Mesh(new THREE.SphereGeometry(1, 64, 32), material);
  const scene = new THREE.Scene();
  scene.environment = map;
  scene.environmentRotation.copy(rotation);
  scene.add(mirror);
  const camera = new THREE.PerspectiveCamera(90, 1, 0.1, 2);
  const { info, xr } = renderer;
  const before = [renderer.getRenderTarget(), renderer.getActiveCubeFace(), renderer.getActiveMipmapLevel()];
  const kept = [renderer.autoClear, info.autoReset, xr.enabled];
  const several = renderer.getMRT?.();
  let pixels;
  try {
    [renderer.autoClear, info.autoReset, xr.enabled] = [false, false, false];
    if (several) renderer.setMRT(null);
    for (const [i, { forward, up }] of FACES.entries()) {
      camera.up.copy(up);
      // A mirror in front of the camera shows what is behind it.
      camera.lookAt(forward.clone().negate());
      target.viewport.set((i % 3) * SIDE, Math.floor(i / 3) * SIDE, SIDE, SIDE);
      target.scissor.copy(target.viewport);
      target.scissorTest = true;
      renderer.setRenderTarget(target);
      renderer.render(scene, camera);
    }
    if (renderer.isWebGPURenderer) {
      pixels = renderer.readRenderTargetPixelsAsync(target, 0, 0, 3 * SIDE, 2 * SIDE);
    } else {
      pixels = renderer.readRenderTargetPixelsAsync(target, 0, 0, 3 * SIDE, 2 * SIDE, new Uint16Array(24 * SIDE * SIDE));
    }
  } finally {
    [renderer.autoClear, info.autoReset, xr.enabled] = kept;
    if (several) renderer.setMRT(several);
    renderer.setRenderTarget(...before);
  }
  try {
    const rows = renderer.isWebGPURenderer ? (renderer.backend.isWebGPUBackend ? "down" : "turned") : "up";
    const panorama = unfold(await pixels, rows);
    // What the core does with it takes as long again. The page may draw in between.
    await new Promise((resolve) => setTimeout(resolve));
    return panorama;
  } finally {
    target.dispose();
    material.dispose();
    mirror.geometry.dispose();
  }
}

/** `rows` says how they lie in memory: from the bottom "up", "down", or "turned" as a whole. */
function unfold(halves, rows) {
  const read = (x, y, face, channel) => {
    const column = (face % 3) * SIDE + x;
    const [top, tile] = [SIDE - 1 - y, Math.floor(face / 3) * SIDE];
    const row = rows === "up" ? tile + y : rows === "down" ? tile + top : 2 * SIDE - 1 - (tile + top);
    return THREE.DataUtils.fromHalfFloat(halves[(row * 3 * SIDE + column) * 4 + channel]);
  };
  const colors = new Float32Array(WIDTH * HEIGHT * 3);
  const direction = new THREE.Vector3();
  for (let i = 0; i < WIDTH * HEIGHT; i++) {
    const around = (((i % WIDTH) + 0.5) / WIDTH) * 2 * Math.PI - Math.PI;
    const down = ((Math.floor(i / WIDTH) + 0.5) / HEIGHT) * Math.PI;
    direction.set(Math.sin(around) * Math.sin(down), Math.cos(down), -Math.cos(around) * Math.sin(down));
    const lengths = [direction.x, direction.y, direction.z].map(Math.abs);
    const axis = lengths.indexOf(Math.max(...lengths));
    const face = axis * 2 + Number(direction.getComponent(axis) < 0);
    const { forward, right, up } = FACES[face];
    const place = (side) => {
      const at = Math.min(Math.max(((direction.dot(side) / direction.dot(forward) + 1) / 2) * SIDE - 0.5, 0), SIDE - 1);
      const from = Math.min(Math.floor(at), SIDE - 2);
      return [from, at - from];
    };
    // In the mirror, the upper side is below.
    const [[x, partX], [y, partY]] = [place(right), place(up)];
    for (let channel = 0; channel < 3; channel++) {
      const line = (row) => read(x, row, face, channel) * (1 - partX) + read(x + 1, row, face, channel) * partX;
      colors[i * 3 + channel] = line(SIDE - 1 - y) * (1 - partY) + line(SIDE - 2 - y) * partY;
    }
  }
  return { width: WIDTH, colors };
}
