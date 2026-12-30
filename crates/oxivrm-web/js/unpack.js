// Unpacks files with WebAssembly of its own, which pages fetch only when an avatar needs it.
import initImages, { Picture } from "./unpack_images.js";
import initMeshes, { unpack } from "./unpack_meshes.js";

/** Unpacks the meshes of a file. `module` is `unpack_meshes_bg.wasm`. */
export async function unpackMeshes(module, file) {
  await initMeshes({ module_or_path: module });
  return unpack(file);
}

/** Reads a KTX2 file. `module` is `unpack_images_bg.wasm`. */
export async function readKtx2(module, file) {
  await initImages({ module_or_path: module });
  const picture = new Picture(file);
  const { width, height } = picture;
  return { width, height, pixels: picture.pixels() };
}
