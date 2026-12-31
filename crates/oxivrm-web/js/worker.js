import { prepare } from "./image.js";
import init from "./oxivrm_core.js";
// #if unpack
import { readKtx2, unpackMeshes } from "./unpack.js";
// #endif
// #if unity
import { convertPackage } from "./unity.js";
// #endif

let ready;
/** The page sends an image in advance, but two at once would take more memory. */
let last;
/** Reads KTX2 files, if the avatar has any. */
let ktx2;

async function work(data) {
  try {
    await ready;
    const image = await prepare(data.file, data.settings, ktx2);
    postMessage(image, [image[4].buffer]);
  } catch {
    // Rust reports the missing image as a warning.
    postMessage(undefined);
  }
}
// #if unpack

async function unpack({ meshes, file }) {
  try {
    const plain = await unpackMeshes(meshes, file);
    postMessage({ file: plain }, [plain.buffer]);
  } catch (error) {
    postMessage({ problem: error.message });
  }
}
// #endif
// #if unity

async function convert({ unity, file, options }) {
  try {
    const made = await convertPackage(unity, file, options);
    postMessage({ file: made }, [made.vrm.buffer]);
  } catch (error) {
    postMessage({ problem: error.message });
  }
}
// #endif

onmessage = ({ data }) => {
  // #if unity
  if (data.unity) return convert(data);
  // #endif
  // #if unpack
  if (data.meshes) return unpack(data);
  if (data.images) ktx2 = (file) => readKtx2(data.images, file);
  // #endif
  if (data.module) ready = init({ module_or_path: data.module });
  else last = Promise.resolve(last).then(() => work(data));
};
