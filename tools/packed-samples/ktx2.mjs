// Makes KTX2 images with the encoder of Basis Universal, and reads them with its own decoder.
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { encodeToKTX2 } from "ktx2-encoder";

const require = createRequire(import.meta.url);

/** `uastc` is the larger and finer of the two kinds, which `zstd` makes smaller. */
export async function encode({ width, height, data }, { uastc = false, zstd = false, srgb = true, mipmaps = true } = {}) {
  const options = {
    isUASTC: uastc,
    needSupercompression: zstd,
    generateMipmap: mipmaps,
    isSetKTX2SRGBTransferFunc: srgb,
    isPerceptual: srgb,
    imageDecoder: async () => ({ width, height, data }),
  };
  return Buffer.from(await encodeToKTX2(new Uint8Array(data), options));
}

let basis;
/** The red, green, blue and alpha of the largest picture in a file. */
export async function decode(file) {
  const path = require.resolve("three/examples/jsm/libs/basis/basis_transcoder.js");
  basis ??= await new Function("require", "__dirname", "__filename", `${readFileSync(path, "utf8")}; return BASIS;`)(
    require, "", "",
  )({ wasmBinary: readFileSync(path.replace(/js$/, "wasm")) });
  basis.initializeBasis();
  const picture = new basis.KTX2File(new Uint8Array(file));
  const rgba = basis.transcoder_texture_format?.cTFRGBA32?.value ?? 13;
  if (!picture.isValid() || !picture.startTranscoding()) throw new Error("the image cannot be read");
  const pixels = new Uint8Array(picture.getImageTranscodedSizeInBytes(0, 0, 0, rgba));
  if (!picture.transcodeImage(pixels, 0, 0, 0, rgba, 0, -1, -1)) throw new Error("the image cannot be read");
  const [width, height] = [picture.getWidth(), picture.getHeight()];
  picture.close();
  picture.delete();
  return { width, height, data: Buffer.from(pixels) };
}
