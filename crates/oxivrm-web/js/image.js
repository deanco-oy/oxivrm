import { prepareImage, preparePixels } from "./oxivrm_core.js";

/** Four letters of a file. */
const word = (file, at) => String.fromCharCode(...file.subarray(at, at + 4));

/**
 * Whether a WebP file has transparent parts. A single picture says so itself, and those in the
 * extended format have a flag for it.
 */
function isTransparent(file) {
  const kind = word(file, 12);
  if (kind === "VP8X") return (file[20] & 16) !== 0;
  return kind === "VP8L" && (file[24] & 16) !== 0;
}

/**
 * The pixels of a picture with transparent parts. A 2D canvas would lose the colors there, which
 * show at the edges of cut-out hair, and WebGL keeps them.
 */
function transparentPixels(bitmap) {
  const { width, height } = bitmap;
  const gl = new OffscreenCanvas(1, 1).getContext("webgl");
  if (!gl || Math.max(width, height) > gl.getParameter(gl.MAX_TEXTURE_SIZE)) return;
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
  gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL, gl.NONE);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, bitmap);
  gl.bindFramebuffer(gl.FRAMEBUFFER, gl.createFramebuffer());
  gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, gl.getParameter(gl.TEXTURE_BINDING_2D), 0);
  const pixels = new Uint8Array(width * height * 4);
  gl.readPixels(0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
  const isRead = gl.getError() === gl.NO_ERROR;
  gl.getExtension("WEBGL_lose_context")?.loseContext();
  return isRead ? pixels : undefined;
}

/**
 * Makes the notes of a camera in a JPEG file unreadable. They can say that the picture has to be
 * turned, which browsers would do, but glTF wants textures as they are stored.
 */
function forgetTurn(file) {
  // Each part starts with 0xff, its kind and its length. After kind 0xda come the pixels.
  for (let at = 2; file[at] === 0xff && file[at + 1] !== 0xda; at += 2 + (file[at + 2] << 8) + file[at + 3]) {
    if (word(file, at + 4) === "Exif") file.fill(0, at + 4, at + 8);
  }
}

/** Reads a file and prepares the image for the graphics card. */
export async function prepare(file, settings) {
  const isWebp = word(file, 0) === "RIFF" && word(file, 8) === "WEBP";
  const isJpeg = file[0] === 0xff && file[1] === 0xd8;
  // Rust reads PNG files, exactly as they are. Browsers have the other formats built in.
  if (!isWebp && !isJpeg) return prepareImage(file, settings);
  if (isJpeg) forgetTurn(file);
  const options = { premultiplyAlpha: "none", colorSpaceConversion: "none" };
  const bitmap = await createImageBitmap(new Blob([file]), options);
  const { width, height } = bitmap;
  let pixels = isWebp && isTransparent(file) ? transparentPixels(bitmap) : undefined;
  if (!pixels) {
    const context = new OffscreenCanvas(width, height).getContext("2d", { willReadFrequently: true });
    context.drawImage(bitmap, 0, 0);
    pixels = new Uint8Array(context.getImageData(0, 0, width, height).data.buffer);
  }
  bitmap.close();
  return preparePixels(width, height, pixels, settings);
}
