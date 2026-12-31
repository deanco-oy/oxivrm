// Reads Unity packages with WebAssembly of its own, which pages fetch only for such a file.
import initUnity, { Converted } from "./oxivrm_unity.js";

/** Converts an avatar of a package. `module` is `oxivrm_unity_bg.wasm`. */
export async function convertPackage(module, file, { avatar = 0, authors = [], allShapes = false }) {
  await initUnity({ module_or_path: module });
  const made = new Converted(file, avatar, authors, allShapes);
  const { name, avatars, notes } = made;
  const vrm = made.vrm();
  made.free();
  return { vrm, name, avatars, notes };
}
