// Packs whole avatars in every way, for trying them out: `node avatars.mjs folder files...`. For Draco
// it also writes what the official decoder makes of it. The results keep the license of the avatar, so
// don't commit them.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { PNG } from "pngjs";
import { WIDTHS, read, write } from "./glb.mjs";
import * as ktx2 from "./ktx2.mjs";
import { draco, meshopt } from "./pack.mjs";

const SIZES = { 5120: 1, 5121: 1, 5122: 2, 5123: 2, 5125: 4, 5126: 4 };

/** How meshopt can pack a buffer view, or nothing. */
function kindOf({ json, views }, index) {
  const used = json.accessors.filter(({ bufferView }) => bufferView === index);
  if (used.length === 0) return;
  const { componentType, type, count } = used[0];
  const isIndex = json.meshes.some((mesh) => mesh.primitives.some(({ indices }) => used.includes(json.accessors[indices])));
  const stride = json.bufferViews[index].byteStride ?? SIZES[componentType] * WIDTHS[type];
  if (views[index].length % stride) return;
  if (isIndex) return stride === 1 ? undefined : { mode: used.length === 1 && count % 3 === 0 ? "TRIANGLES" : "INDICES", stride };
  return stride % 4 || stride > 256 ? undefined : { mode: "ATTRIBUTES", stride };
}

/** Turns the PNG images of a file into KTX2. */
async function images(file, options, folder) {
  const [json, views] = [structuredClone(file.json), [...file.views]];
  for (const [i, image] of json.images.entries()) {
    if (image.mimeType !== "image/png") continue;
    const { width, height, data } = PNG.sync.read(views[image.bufferView]);
    if (width % 4 || height % 4) continue;
    const packed = await ktx2.encode({ width, height, data }, { mipmaps: false, ...options });
    views[image.bufferView] = packed;
    image.mimeType = "image/ktx2";
    for (const texture of json.textures.filter(({ source }) => source === i)) {
      delete texture.source;
      texture.extensions = { ...texture.extensions, KHR_texture_basisu: { source: i } };
    }
    if (folder) {
      const name = join(folder, String(i));
      writeFileSync(`${name}.ktx2`, packed);
      writeFileSync(`${name}.rgba`, (await ktx2.decode(packed)).data);
    }
  }
  for (const key of ["extensionsUsed", "extensionsRequired"]) json[key] = [...(json[key] ?? []), "KHR_texture_basisu"];
  return { json, views };
}

const [folder, ...files] = process.argv.slice(2);
for (const path of files) {
  const file = read(readFileSync(path));
  const name = join(folder, basename(path, ".vrm"));
  mkdirSync(`${name}-images`, { recursive: true });
  const save = (kind, { json, views }) => writeFileSync(`${name}-${kind}.vrm`, write(json, views));
  const packed = draco(file);
  save("draco", packed);
  save("draco-plain", packed.plain);
  save("meshopt", meshopt(file, (view) => kindOf(file, view)));
  save("ktx2", await images(file, { uastc: false }, `${name}-images`));
  // Everything at once, as tools do it.
  const small = await images(file, { uastc: true, zstd: true });
  save("all", meshopt(small, (view) => kindOf(small, view)));
}
