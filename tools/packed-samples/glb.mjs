// Reads and writes GLB files in the simplest way.

/** The JSON of a file and the bytes of each buffer view. */
export function read(file) {
  const length = file.readUInt32LE(12);
  const json = JSON.parse(file.subarray(20, 20 + length).toString());
  const bin = file.subarray(28 + length);
  const views = (json.bufferViews ?? []).map(({ byteOffset = 0, byteLength }) =>
    Buffer.from(bin.subarray(byteOffset, byteOffset + byteLength)),
  );
  return { json, views };
}

/** Puts buffer views behind each other. Those without bytes stay as they are. */
export function write(json, views) {
  const parts = [];
  let size = 0;
  const add = (bytes) => {
    const at = size;
    const padding = -bytes.length & 3;
    parts.push(bytes, Buffer.alloc(padding));
    size += bytes.length + padding;
    return at;
  };
  json = structuredClone(json);
  views.forEach((bytes, i) => {
    if (bytes) Object.assign(json.bufferViews[i], { buffer: 0, byteOffset: add(bytes), byteLength: bytes.length });
  });
  // Those of meshopt, which know their own place.
  for (const { extensions } of json.bufferViews ?? []) {
    for (const packed of Object.values(extensions ?? {})) {
      const { bytes, ...rest } = packed;
      const data = Buffer.from(bytes, "base64");
      delete packed.bytes;
      Object.assign(packed, rest, { buffer: 0, byteOffset: add(data), byteLength: data.length });
    }
  }
  json.buffers = [{ byteLength: size }, ...(json.buffers ?? []).slice(1)];
  const text = Buffer.from(JSON.stringify(json));
  const whole = Buffer.concat([text, Buffer.alloc(-text.length & 3, " ")]);
  const head = Buffer.alloc(20);
  [0x46546c67, 2, 28 + whole.length + size, whole.length, 0x4e4f534a].forEach((n, i) => head.writeUInt32LE(n, i * 4));
  const middle = Buffer.alloc(8);
  [size, 0x004e4942].forEach((n, i) => middle.writeUInt32LE(n, i * 4));
  return Buffer.concat([head, whole, middle, ...parts]);
}

const TYPES = { 5120: Int8Array, 5121: Uint8Array, 5122: Int16Array, 5123: Uint16Array, 5125: Uint32Array, 5126: Float32Array };
export const WIDTHS = { SCALAR: 1, VEC2: 2, VEC3: 3, VEC4: 4, MAT4: 16 };

/** The numbers of an accessor without `sparse`, as they are stored. */
export function numbers({ json, views }, index) {
  const { bufferView, byteOffset = 0, componentType, count, type } = json.accessors[index];
  const Numbers = TYPES[componentType];
  const width = WIDTHS[type];
  const out = new Numbers(count * width);
  if (bufferView === undefined) return out;
  const packed = width * Numbers.BYTES_PER_ELEMENT;
  const stride = json.bufferViews[bufferView].byteStride ?? packed;
  const bytes = new Uint8Array(out.buffer);
  for (let i = 0; i < count; i++) {
    const at = byteOffset + i * stride;
    bytes.set(views[bufferView].subarray(at, at + packed), i * packed);
  }
  return out;
}
