import { prepare } from "./image.js";
import init from "./oxivrm_core.js";

let ready;
/** The page sends an image in advance, but two at once would take more memory. */
let last;

async function work(data) {
  try {
    await ready;
    const image = await prepare(data.file, data.settings);
    postMessage(image, [image[4].buffer]);
  } catch {
    // Rust reports the missing image as a warning.
    postMessage(undefined);
  }
}

onmessage = ({ data }) => {
  if (data.module) ready = init({ module_or_path: data.module });
  else last = Promise.resolve(last).then(() => work(data));
};
