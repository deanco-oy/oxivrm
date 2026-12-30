// Packs GLB and VRM files with the encoders that other tools use, and reads the results with their
// decoders, so that the tests can compare.
import { createRequire } from "node:module";
import { MeshoptDecoder } from "meshoptimizer/decoder";
import { MeshoptEncoder } from "meshoptimizer/encoder";
import { WIDTHS, numbers } from "./glb.mjs";

const draco3d = createRequire(import.meta.url)("draco3dgltf");
const [encoder, decoder] = await Promise.all([draco3d.createEncoderModule({}), draco3d.createDecoderModule({})]);
await Promise.all([MeshoptEncoder.ready, MeshoptDecoder.ready]);

const use = (json, name) => {
  for (const key of ["extensionsUsed", "extensionsRequired"]) json[key] = [...new Set([...(json[key] ?? []), name])];
};

/**
 * Packs buffer views with meshopt. `choose` gets the number of a view and returns its mode, stride
 * and what else belongs there, or nothing to leave it as it is. With `filter`, the view has to hold
 * what the filter makes already encoded.
 */
export function meshopt({ json, views }, choose, { name = "KHR_meshopt_compression", version = 1 } = {}) {
  [json, views] = [structuredClone(json), [...views]];
  const plain = [...views];
  views.forEach((bytes, i) => {
    const chosen = choose(i);
    if (!chosen) return;
    const { mode, stride, filter, encoded = bytes } = chosen;
    const count = bytes.length / stride;
    const packed = MeshoptEncoder.encodeGltfBuffer(encoded, count, stride, mode, version);
    plain[i] = Buffer.alloc(bytes.length);
    MeshoptDecoder.decodeGltfBuffer(plain[i], count, stride, packed, mode, filter);
    const extension = { bytes: Buffer.from(packed).toString("base64"), byteStride: stride, count, mode };
    if (filter) extension.filter = filter;
    Object.assign(json.bufferViews[i], { buffer: 1, byteOffset: 0, byteLength: bytes.length, extensions: { [name]: extension } });
    views[i] = undefined;
  });
  json.buffers = [{}, { byteLength: 1 << 28, extensions: { [name]: { fallback: true } } }];
  use(json, name);
  return { json, views, plain };
}
export { MeshoptEncoder };

const KINDS = { POSITION: "POSITION", NORMAL: "NORMAL", COLOR_0: "COLOR", TEXCOORD_0: "TEX_COORD" };
const TYPES = { 5121: "UInt8", 5123: "UInt16", 5126: "Float" };

/**
 * Packs all meshes with Draco. Meshes with morph targets keep the order of their corners, because
 * those of the targets have to fit. Also returns the plain file with what the decoder makes of it.
 */
export function draco(file, { speed = 5, bits = 14, sequential = false } = {}) {
  const [json, views] = [structuredClone(file.json), [...file.views]];
  const plain = { json: structuredClone(file.json), views: [...file.views] };
  /** Accessors that only meshes used which are packed now. */
  const old = new Set();
  const store = (index, data, count) => {
    plain.json.bufferViews.push({ buffer: 0, byteLength: data.byteLength });
    plain.views.push(Buffer.from(data.buffer, data.byteOffset, data.byteLength));
    const change = (accessor) => {
      accessor.count = count;
      delete accessor.byteOffset;
      return accessor;
    };
    change(plain.json.accessors[index]).bufferView = plain.views.length - 1;
    delete change(json.accessors[index]).bufferView;
  };
  // Several parts of a mesh often share their corners. Each gets its own.
  const copy = (accessor) => {
    for (const { accessors } of [json, plain.json]) accessors.push({ ...accessors[accessor] });
    return json.accessors.length - 1;
  };
  json.meshes.forEach((mesh, m) =>
    mesh.primitives.forEach((primitive, p) => {
      const ordered = sequential || primitive.targets?.length > 0;
      const mesh3d = new encoder.Mesh();
      const builder = new encoder.MeshBuilder();
      const work = new encoder.Encoder();
      const indices = Uint32Array.from(numbers(file, primitive.indices));
      builder.AddFacesToMesh(mesh3d, indices.length / 3, indices);
      const ids = {};
      for (const [name, accessor] of Object.entries(primitive.attributes)) {
        const { componentType, count, type } = file.json.accessors[accessor];
        const kind = encoder[KINDS[name] ?? "GENERIC"];
        const add = `Add${TYPES[componentType]}Attribute`;
        ids[name] = builder[add](mesh3d, kind, count, WIDTHS[type], numbers(file, accessor));
        if (componentType === 5126) work.SetAttributeQuantization(kind, bits);
      }
      work.SetSpeedOptions(speed, speed);
      work.SetEncodingMethod(ordered ? encoder.MESH_SEQUENTIAL_ENCODING : encoder.MESH_EDGEBREAKER_ENCODING);
      const out = new encoder.DracoInt8Array();
      const size = work.EncodeMeshToDracoBuffer(mesh3d, out);
      if (size === 0) throw new Error("Draco refused a mesh");
      const packed = Buffer.from(Uint8Array.from({ length: size }, (_, i) => out.GetValue(i)));
      json.bufferViews.push({ buffer: 0 });
      views.push(packed);
      const extension = { bufferView: views.length - 1, attributes: ids };
      primitive.extensions = { ...primitive.extensions, KHR_draco_mesh_compression: extension };

      const reader = new decoder.Decoder();
      const shape = new decoder.Mesh();
      if (!reader.DecodeArrayToMesh(new Int8Array(packed), size, shape).ok()) throw new Error("Draco cannot read it");
      const read = (Numbers, count, get) => {
        const place = decoder._malloc(count * Numbers.BYTES_PER_ELEMENT);
        get(count * Numbers.BYTES_PER_ELEMENT, place);
        const heap = new Uint8Array(decoder.HEAPF32.buffer, place, count * Numbers.BYTES_PER_ELEMENT);
        const numbers = new Numbers(heap.slice().buffer);
        decoder._free(place);
        return numbers;
      };
      const [corners, points] = [shape.num_faces() * 3, shape.num_points()];
      const other = plain.json.meshes[m].primitives[p];
      const change = (holder, twin, key, data, count) => {
        old.add(holder[key]);
        const accessor = copy(holder[key]);
        holder[key] = twin[key] = accessor;
        store(accessor, data, count);
      };
      const faces = read(Uint32Array, corners, (size, place) => reader.GetTrianglesUInt32Array(shape, size, place));
      const small = json.accessors[primitive.indices].componentType === 5123;
      change(primitive, other, "indices", small ? Uint16Array.from(faces) : faces, corners);
      for (const [name, id] of Object.entries(ids)) {
        const { componentType, type } = file.json.accessors[primitive.attributes[name]];
        const attribute = reader.GetAttributeByUniqueId(shape, id);
        const [Numbers, code] = { 5121: [Uint8Array, "DT_UINT8"], 5123: [Uint16Array, "DT_UINT16"], 5126: [Float32Array, "DT_FLOAT32"] }[componentType];
        const get = (size, place) => reader.GetAttributeDataArrayForAllPoints(shape, attribute, decoder[code], size, place);
        change(primitive.attributes, other.attributes, name, read(Numbers, points * WIDTHS[type], get), points);
      }
      for (const thing of [mesh3d, builder, work, out]) encoder.destroy(thing);
      for (const thing of [reader, shape]) decoder.destroy(thing);
    }),
  );
  use(json, "KHR_draco_mesh_compression");
  for (const { accessors } of [json, plain.json]) {
    for (const i of old) accessors[i] = { componentType: 5121, count: 1, type: "SCALAR" };
  }
  for (const { json: { accessors, images, bufferViews, meshes }, views: all } of [{ json, views }, plain]) {
    const used = new Set([...accessors.flatMap(({ bufferView, sparse }) => [bufferView, sparse?.indices.bufferView, sparse?.values.bufferView])]);
    images?.forEach(({ bufferView }) => used.add(bufferView));
    for (const { extensions } of meshes.flatMap(({ primitives }) => primitives)) {
      used.add(extensions?.KHR_draco_mesh_compression?.bufferView);
    }
    bufferViews.forEach((_, i) => used.has(i) || (all[i] = Buffer.alloc(4)));
  }
  return { json, views, plain };
}
