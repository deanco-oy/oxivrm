// Writes the packed files that `cargo test` reads, and next to each what the official decoder makes
// of it: `node samples.mjs`. Nothing in them comes from elsewhere: a bumpy tube and painted pictures.
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { write } from "./glb.mjs";
import * as ktx2 from "./ktx2.mjs";
import { MeshoptEncoder, draco, meshopt } from "./pack.mjs";

const crates = join(dirname(fileURLToPath(import.meta.url)), "../../crates");
const [meshes, pictures] = ["oxivrm", "oxivrm-wgpu"].map((name) => join(crates, name, "tests/packed"));
for (const folder of [meshes, pictures]) mkdirSync(folder, { recursive: true });

const [AROUND, UP] = [14, 18];
const corners = [];
for (let up = 0; up <= UP; up++) {
  for (let around = 0; around <= AROUND; around++) {
    const angle = (around / AROUND) * 2 * Math.PI;
    const radius = 0.3 + 0.05 * Math.sin(up * 0.9) * Math.cos(angle * 3);
    corners.push({ angle, radius, x: radius * Math.cos(angle), y: up / UP, z: radius * Math.sin(angle) });
  }
}
const triangles = [];
for (let up = 0; up < UP; up++) {
  for (let around = 0; around < AROUND; around++) {
    const at = up * (AROUND + 1) + around;
    triangles.push(at, at + AROUND + 1, at + 1, at + 1, at + AROUND + 1, at + AROUND + 2);
  }
}
const list = (make) => corners.flatMap(make);
const normals = list(({ angle }) => [Math.cos(angle), 0, Math.sin(angle)]);
const colors = list(({ angle, y }) => [y, 0.5 + 0.5 * Math.sin(angle), 1 - y, 1]);
const attributes = {
  POSITION: ["VEC3", Float32Array.from(list(({ x, y, z }) => [x, y, z]))],
  NORMAL: ["VEC3", Float32Array.from(normals)],
  TEXCOORD_0: ["VEC2", Float32Array.from(list(({ angle, y }) => [angle / 2 / Math.PI, y]))],
  COLOR_0: ["VEC4", Uint8Array.from(colors, (c) => Math.round(c * 255))],
  JOINTS_0: ["VEC4", Uint8Array.from(list(({ y }) => [0, y > 0.3 ? 1 : 0, y > 0.6 ? 2 : 0, 0]))],
  WEIGHTS_0: ["VEC4", Float32Array.from(list(({ y }) => [1 - y, y * 0.75, y * 0.25, 0]))],
};
const bulge = Float32Array.from(list(({ x, y, z }) => [x * y, 0, z * y]));
const CODES = new Map([[Uint8Array, 5121], [Uint16Array, 5123], [Float32Array, 5126]]);

/** A file with one mesh. */
function build(targets) {
  const [json, views] = [{ asset: { version: "2.0" }, scenes: [{ nodes: [0] }], accessors: [], bufferViews: [] }, []];
  const add = (type, data, more) => {
    const width = { SCALAR: 1, VEC2: 2, VEC3: 3, VEC4: 4 }[type];
    json.bufferViews.push({ buffer: 0 });
    views.push(Buffer.from(data.buffer));
    const place = { bufferView: views.length - 1, componentType: CODES.get(data.constructor) };
    return json.accessors.push({ ...place, count: data.length / width, type, ...more }) - 1;
  };
  const primitive = { indices: add("SCALAR", Uint16Array.from(triangles)), attributes: {} };
  for (const [name, [type, data]] of Object.entries(attributes)) {
    primitive.attributes[name] = add(type, data, name === "COLOR_0" ? { normalized: true } : {});
  }
  if (targets) primitive.targets = [{ POSITION: add("VEC3", bulge) }];
  json.meshes = [{ primitives: [primitive] }];
  json.nodes = [{ mesh: 0 }];
  return { json, views, add };
}

const save = (name, { json, views, plain }) => {
  writeFileSync(join(meshes, `${name}.glb`), write(json, views));
  writeFileSync(join(meshes, `${name}.plain.glb`), write(plain.json, plain.views));
};
save("draco", draco(build(false), { speed: 7 }));
save("draco-small", draco(build(false), { speed: 0 }));
save("draco-in-order", draco(build(true)));

for (const [name, extension, version] of [
  ["meshopt", "KHR_meshopt_compression", 1],
  ["meshopt-old", "EXT_meshopt_compression", 0],
]) {
  const { json, views, add } = build(true);
  const count = corners.length;
  const four = Float32Array.from({ length: count * 4 }, (_, i) => (i % 4 < 3 ? normals[((i / 4) | 0) * 3 + (i % 4)] : 1));
  const turns = Float32Array.from(list(({ angle, y }) => {
    const turn = [Math.sin(angle), y - 0.5, Math.cos(angle * 2), 0.3 - y];
    const length = Math.hypot(...turn);
    return turn.map((part) => part / length);
  }));
  const encoded = {
    1: { mode: "ATTRIBUTES", stride: 12, filter: "EXPONENTIAL", encoded: MeshoptEncoder.encodeFilterExp(attributes.POSITION[1], count, 12, 15) },
  };
  // What no mesh uses, to have every filter in every size.
  const extra = (stride, filter, encoded, mode = "ATTRIBUTES") => {
    add("SCALAR", Uint8Array.from({ length: stride * encoded.length / stride }));
    encoded = Uint8Array.from(encoded);
    encodedViews.set(views.length - 1, { mode, stride, filter, encoded });
  };
  const encodedViews = new Map(Object.entries(encoded).map(([i, what]) => [Number(i), what]));
  extra(4, "OCTAHEDRAL", MeshoptEncoder.encodeFilterOct(four, count, 4, 8));
  extra(8, "OCTAHEDRAL", MeshoptEncoder.encodeFilterOct(four, count, 8, 12));
  extra(8, "QUATERNION", MeshoptEncoder.encodeFilterQuat(turns, count, 8, 14));
  if (version === 1) {
    extra(4, "COLOR", MeshoptEncoder.encodeFilterColor(Float32Array.from(colors), count, 4, 8));
    extra(8, "COLOR", MeshoptEncoder.encodeFilterColor(Float32Array.from(colors), count, 8, 11));
  }
  const wide = Uint32Array.from(triangles, (corner) => corner * 70_000);
  extra(4, undefined, new Uint8Array(wide.buffer), "INDICES");
  extra(4, undefined, new Uint8Array(Uint32Array.from(triangles).buffer), "TRIANGLES");
  extra(2, undefined, new Uint8Array(Uint16Array.from(triangles).buffer), "INDICES");
  const strides = { 0: 2, 2: 12, 3: 8, 4: 4, 5: 4, 6: 16, 7: 12 };
  const choose = (i) => encodedViews.get(i) ?? { mode: i === 0 ? "TRIANGLES" : "ATTRIBUTES", stride: strides[i] };
  const packed = meshopt({ json, views }, choose, { name: extension, version });
  save(name, { ...packed, plain: { json, views: packed.plain } });
}

const [width, height] = [64, 48];
const paint = (alpha) => ({
  width,
  height,
  data: Uint8Array.from({ length: width * height * 4 }, (_, i) => {
    const [x, y] = [(i >> 2) % width, Math.floor((i >> 2) / width)];
    const inside = Math.hypot(x - 32, y - 24) < 18;
    return [inside ? 230 : x * 4, inside ? 60 : y * 5, 255 - x * 3, alpha && !inside ? y * 5 : 255][i % 4];
  }),
});
for (const [name, alpha, options] of [
  ["small", false, {}],
  ["small-alpha", true, {}],
  ["fine", true, { uastc: true }],
  ["fine-zstd", false, { uastc: true, zstd: true }],
]) {
  const file = await ktx2.encode(paint(alpha), options);
  writeFileSync(join(pictures, `${name}.ktx2`), file);
  writeFileSync(join(pictures, `${name}.rgba`), (await ktx2.decode(file)).data);
}
