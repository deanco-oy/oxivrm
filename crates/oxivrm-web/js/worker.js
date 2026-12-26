import { prepare } from "./image.js";
import init from "./oxivrm_core.js";

let ready;

onmessage = async ({ data }) => {
  if (data.module) {
    ready = init({ module_or_path: data.module });
    return;
  }
  try {
    await ready;
    const image = await prepare(data.file, data.settings);
    postMessage(image, [image[4].buffer]);
  } catch {
    // Rust reports the missing image as a warning.
    postMessage(undefined);
  }
};
