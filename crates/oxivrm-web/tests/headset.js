// A headset that is not there, for tests/three.mjs: just enough of WebXR for three.js. Its pictures can be read.
// Each eye sees `width` x `height` pixels. With `layers`, browsers give pages textures, as the one of a headset does.
// Without, they give them a framebuffer, as on a computer.

/** From the head to each eye, and what it sees. Both see more to their own side. */
function eyesOf({ width, height }, isWebGPU) {
  return ["left", "right"].map((eye, i) => {
    const side = i * 2 - 1;
    const [near, far, up] = [0.1, 50, 0.45];
    const across = (up * width) / height;
    const middle = (side * across) / 6;
    const depth = isWebGPU ? [far / (near - far), (far * near) / (near - far)] : [(far + near) / (near - far), (2 * far * near) / (near - far)];
    const projection = [1 / across, 0, 0, 0, 0, 1 / up, 0, 0, middle / across, 0, depth[0], -1, 0, 0, depth[1], 0];
    return { eye, side, index: i, viewport: { x: isWebGPU ? 0 : i * width, y: 0, width, height }, projection };
  });
}

export function headset(gl, { width, height, layers }) {
  const whole = [width * 2, height];
  const eyes = eyesOf({ width, height });
  const keep = [gl.FRAMEBUFFER_BINDING, gl.RENDERBUFFER_BINDING, gl.TEXTURE_BINDING_2D].map((name) => gl.getParameter(name));
  const texture = (format) => {
    const made = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, made);
    gl.texStorage2D(gl.TEXTURE_2D, 1, format, ...whole);
    return made;
  };
  const buffer = (format, place) => {
    gl.bindRenderbuffer(gl.RENDERBUFFER, gl.createRenderbuffer());
    gl.renderbufferStorageMultisample(gl.RENDERBUFFER, 4, format, ...whole);
    gl.framebufferRenderbuffer(gl.FRAMEBUFFER, place, gl.RENDERBUFFER, gl.getParameter(gl.RENDERBUFFER_BINDING));
  };
  const color = texture(gl.RGBA8);
  const depth = layers && texture(gl.DEPTH_COMPONENT24);
  const readable = gl.createFramebuffer();
  gl.bindFramebuffer(gl.FRAMEBUFFER, readable);
  gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, color, 0);
  const framebuffer = layers ? undefined : gl.createFramebuffer();
  if (framebuffer) {
    gl.bindFramebuffer(gl.FRAMEBUFFER, framebuffer);
    buffer(gl.RGBA8, gl.COLOR_ATTACHMENT0);
    buffer(gl.DEPTH_COMPONENT24, gl.DEPTH_ATTACHMENT);
  }
  gl.bindFramebuffer(gl.FRAMEBUFFER, keep[0]);
  gl.bindRenderbuffer(gl.RENDERBUFFER, keep[1]);
  gl.bindTexture(gl.TEXTURE_2D, keep[2]);

  // A browser would look for a real one.
  gl.makeXRCompatible = async () => {};
  window.XRWebGLLayer = class {
    framebuffer = framebuffer;
    framebufferWidth = whole[0];
    framebufferHeight = whole[1];
    ignoreDepthValues = true;
    getViewport(view) {
      return view.viewport;
    }
  };
  window.XRWebGLBinding = class {
    getViewSubImage(_, { viewport }) {
      return { viewport, colorTexture: color, depthStencilTexture: depth };
    }
  };
  if (layers) {
    XRWebGLBinding.prototype.createProjectionLayer = () => ({ textureWidth: whole[0], textureHeight: whole[1], ignoreDepthValues: true });
  }

  return new Session(eyes, ({ viewport: { x, y } }) => {
    const before = [gl.READ_FRAMEBUFFER_BINDING, gl.DRAW_FRAMEBUFFER_BINDING].map((name) => gl.getParameter(name));
    if (framebuffer) {
      gl.bindFramebuffer(gl.READ_FRAMEBUFFER, framebuffer);
      gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, readable);
      gl.disable(gl.SCISSOR_TEST);
      gl.blitFramebuffer(0, 0, ...whole, 0, 0, ...whole, gl.COLOR_BUFFER_BIT, gl.NEAREST);
    }
    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, readable);
    const pixels = new Uint8Array(width * height * 4);
    gl.readPixels(x, y, width, height, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, before[0]);
    gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, before[1]);
    return pixels;
  });
}

/** The same for WebGPU, which gives each eye a layer of one texture. */
export function headsetGPU(device, { width, height }) {
  const usage = GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC;
  const color = device.createTexture({ size: [width, height, 2], format: "rgba8unorm", usage });
  window.XRGPUBinding = class {
    usesDepthValues = false;
    getPreferredColorFormat() {
      return color.format;
    }
    createProjectionLayer() {
      return { textureWidth: width, textureHeight: height, ignoreDepthValues: true };
    }
    getViewSubImage(_, { viewport, index }) {
      return { viewport, colorTexture: color, getViewDescriptor: () => ({ dimension: "2d", baseArrayLayer: index, arrayLayerCount: 1 }) };
    }
  };
  const session = new Session(eyesOf({ width, height }, true), async ({ index }) => {
    const bytesPerRow = Math.ceil(width / 64) * 256;
    const buffer = device.createBuffer({ size: bytesPerRow * height, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ });
    const encoder = device.createCommandEncoder();
    encoder.copyTextureToBuffer({ texture: color, origin: [0, 0, index] }, { buffer, bytesPerRow }, [width, height]);
    device.queue.submit([encoder.finish()]);
    await buffer.mapAsync(GPUMapMode.READ);
    const rows = new Uint8Array(buffer.getMappedRange());
    const pixels = new Uint8Array(width * height * 4);
    for (let y = 0; y < height; y++) pixels.set(rows.subarray(y * bytesPerRow, y * bytesPerRow + width * 4), (height - 1 - y) * width * 4);
    buffer.destroy();
    return pixels;
  });
  session.enabledFeatures.push("webgpu");
  return session;
}

/** A session as `navigator.xr.requestSession` gives it, and `step` for its next picture. */
class Session extends EventTarget {
  enabledFeatures = [];
  renderState = {};
  waiting = [];
  /** Where the head is, column by column. Without it, the headset does not know. */
  head = undefined;
  /** `read` tells what an eye saw last, from its bottom row up. */
  constructor(eyes, read) {
    super();
    Object.assign(this, { eyes, read });
  }
  updateRenderState(state) {
    Object.assign(this.renderState, state);
  }
  async requestReferenceSpace() {
    return {};
  }
  requestAnimationFrame(call) {
    return this.waiting.push(call);
  }
  cancelAnimationFrame() {
    this.waiting.length = 0;
  }
  /** Where an eye is, from the axes and the place of the head. The eyes are 64 mm apart. */
  eyeMatrix({ side }) {
    const matrix = [...this.head];
    for (let i = 0; i < 3; i++) matrix[12 + i] += matrix[i] * side * 0.032;
    return matrix;
  }
  step(time) {
    const views = this.head && this.eyes.map((one) => ({ ...one, projectionMatrix: one.projection, transform: { matrix: this.eyeMatrix(one) } }));
    for (const call of this.waiting.splice(0)) call(time, { getViewerPose: () => (views ? { views } : null) });
  }
  async end() {
    this.dispatchEvent(new Event("end"));
  }
}
