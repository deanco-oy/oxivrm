// VRM avatars in a scene of three.js. An optional part of the package, which is not an official
// three.js project.
//
// The avatars are drawn with the graphics card connection of three.js itself: its WebGL context,
// or its WebGPU device. So their colors and their depth are textures that three.js can read right
// away, and nothing is copied. A rectangle in the scene shows them, with the depth of the avatars,
// so that they and the rest of the scene hide each other.
import * as THREE from "three";
import { createViewer } from "./index.js";

/** How many lamps the core takes besides the main light. */
const LAMPS = 4;
/** Seconds between looking for new lights in the scene, which takes time in large ones. */
const SEARCH = 0.5;

/** three.js spreads light over all directions, and the core has 1 for white that looks white. */
const share = (color, brightness) => {
  const k = brightness / Math.PI;
  return [color.r * k, color.g * k, color.b * k];
};
const brightest = (color) => Math.max(...color);
/** The objects that `boneObject` made, by avatar and bone. */
const attached = new WeakMap();

const [a, b, c] = [new THREE.Vector3(), new THREE.Vector3(), new THREE.Vector3()];
const turn = new THREE.Quaternion();
const size = new THREE.Vector2();

/** What a lamp of three.js still gives at a distance, compared with one that fades with its square. */
function fading({ distance, decay }, away) {
  const usual = away ** (2 - decay);
  return distance > 0 ? usual * Math.max(0, 1 - (away / distance) ** 4) ** 2 : usual;
}

/** The light of a scene as the core wants it. `middle` is where the avatars are. */
function lightOf(lights, middle) {
  const [sky, ground] = [[0, 0, 0], [0, 0, 0]];
  const add = (sum, color) => color.forEach((value, i) => (sum[i] += value));
  const suns = [];
  const lamps = [];
  for (const light of lights) {
    const { color, intensity } = light;
    a.setFromMatrixPosition(light.matrixWorld);
    if (light.isHemisphereLight) {
      // The core has its sky straight above.
      const up = (a.lengthSq() > 0 ? a.normalize().y : 1) / 2 + 0.5;
      const [above, below] = [share(color, intensity), share(light.groundColor, intensity)];
      add(sky, above.map((value, i) => value * up + below[i] * (1 - up)));
      add(ground, below.map((value, i) => value * up + above[i] * (1 - up)));
    } else if (light.isAmbientLight) {
      add(sky, share(color, intensity));
      add(ground, share(color, intensity));
    } else if (light.isDirectionalLight) {
      const direction = b.setFromMatrixPosition(light.target.matrixWorld).subVectors(a, b).normalize();
      suns.push({ color: share(color, intensity), direction: direction.toArray(), light });
    } else if (light.isPointLight || light.isSpotLight) {
      const away = Math.max(a.distanceTo(middle), 0.1);
      const lamp = { color: share(color, intensity * fading(light, away)), position: a.toArray(), away };
      if (light.isSpotLight) {
        lamp.toward = b.setFromMatrixPosition(light.target.matrixWorld).toArray();
        lamp.angle = THREE.MathUtils.radToDeg(light.angle) * 2;
      }
      lamps.push(lamp);
    }
  }
  suns.sort((one, other) => brightest(other.color) - brightest(one.color));
  const main = suns.shift();
  const arriving = ({ color, away = 1 }) => brightest(color) / away ** 2;
  const rest = [...suns, ...lamps].filter((lamp) => arriving(lamp) > 0);
  rest.sort((one, other) => arriving(other) - arriving(one));
  const settings = {
    direction: main?.direction ?? [0, 1, 0],
    color: main?.color ?? [0, 0, 0],
    sky,
    ground,
    rimWidth: 0,
    lamps: rest.slice(0, LAMPS).map(({ away, light, ...lamp }) => lamp),
  };
  return { settings, castsShadow: main?.light.castShadow === true && brightest(main.color) > 0 };
}

/** For WebGLRenderer. */
function pictureMaterial() {
  return new THREE.ShaderMaterial({
    name: "oxivrm avatars",
    // Shadows take the side from here.
    side: THREE.DoubleSide,
    transparent: true,
    premultipliedAlpha: true,
    fog: true,
    uniforms: THREE.UniformsUtils.merge([
      THREE.UniformsLib.fog,
      { color: { value: null }, encoded: { value: 0 }, depth: { value: null }, corners: { value: new THREE.Vector4() },
        reach: { value: new THREE.Vector2() }, fallback: { value: 1 } },
    ]),
    vertexShader: /* glsl */ `
      uniform vec4 corners;
      varying vec2 place;
      void main() {
        place = position.xy;
        gl_Position = vec4(mix(corners.xy, corners.zw, position.xy), 0.0, 1.0);
      }`,
    fragmentShader: /* glsl */ `
      uniform sampler2D color;
      uniform float encoded; // whether its colors are sRGB
      uniform highp sampler2D depth;
      uniform vec2 reach; // the closest distance, and 0, or how deep the picture is without perspective
      uniform float fallback;
      uniform mat4 projectionMatrix;
      varying vec2 place;
      #include <common>
      #include <fog_pars_fragment>
      #ifdef USE_LOGARITHMIC_DEPTH_BUFFER
        uniform float logDepthBufFC;
      #endif
      float near_by(ivec2 at, ivec2 last) {
        // Outlines and soft edges reach beyond what has a depth.
        float found = texelFetch(depth, at, 0).x;
        for (int far = 1; far <= 4 && found == 0.0; far += far) {
          for (int i = 0; i < 9; i++) {
            ivec2 other = at + (ivec2(i % 3, i / 3) - 1) * far;
            found = max(found, texelFetch(depth, clamp(other, ivec2(0), last), 0).x);
          }
        }
        return found == 0.0 ? fallback : found;
      }
      void main() {
        vec4 seen = texture2D(color, place);
        if (seen.a <= 0.0) discard;
        ivec2 size = textureSize(depth, 0);
        float found = near_by(ivec2(place * vec2(size)), size - 1);
        float z = reach.y == 0.0 ? -reach.x / found : (found - 1.0) * reach.y - reach.x;
        vec4 clip = projectionMatrix * vec4(0.0, 0.0, z, 1.0);
        #ifdef USE_LOGARITHMIC_DEPTH_BUFFER
          gl_FragDepth = reach.y == 0.0 ? log2(1.0 + clip.w) * logDepthBufFC * 0.5 : clip.z * 0.5 + 0.5;
        #elif defined(USE_REVERSED_DEPTH_BUFFER)
          gl_FragDepth = clip.z / clip.w;
        #else
          gl_FragDepth = clip.z / clip.w * 0.5 + 0.5;
        #endif
        vec3 shown = seen.rgb / seen.a;
        if (encoded > 0.5) {
          shown = mix(pow((shown + 0.055) / 1.055, vec3(2.4)), shown / 12.92, vec3(lessThanEqual(shown, vec3(0.04045))));
        }
        gl_FragColor = vec4(shown, seen.a);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
        #ifdef USE_FOG
          float vFogDepth = -z;
        #endif
        #include <fog_fragment>
        #include <premultiplied_alpha_fragment>
      }`.replace("#include <fog_pars_fragment>", THREE.ShaderChunk.fog_pars_fragment.replace(/varying float vFogDepth;/, "")),
  });
}

/** Draws what the core's own shadow map shows into that of the light, instead of the avatars again. */
function shadowMaterial() {
  return new THREE.ShaderMaterial({
    name: "oxivrm shadow",
    side: THREE.DoubleSide,
    uniforms: { map: { value: null }, toWorld: { value: new THREE.Matrix4() }, sun: { value: new THREE.Vector3() },
      part: { value: new THREE.Vector4(0, 0, 1, 1) } },
    vertexShader: /* glsl */ `
      uniform mat4 toWorld;
      uniform vec3 sun;
      uniform vec4 part; // where there is anything in the map
      varying vec2 place;
      varying vec2 depths;
      void main() {
        place = mix(part.xy, part.zw, position.xy);
        vec2 at = place * 2.0 - 1.0;
        vec4 near = projectionMatrix * viewMatrix * toWorld * vec4(at.x, -at.y, 0.0, 1.0);
        vec4 far = projectionMatrix * viewMatrix * toWorld * vec4(at.x, -at.y, 1.0, 1.0);
        depths = vec2(near.z, far.z);
        // The map only fits this one light.
        vec3 back = vec3(viewMatrix[0].z, viewMatrix[1].z, viewMatrix[2].z);
        bool same = dot(back, sun) > 0.9999 && projectionMatrix[2].w == 0.0;
        gl_Position = same ? vec4(near.xy, 0.0, 1.0) : vec4(2.0, 2.0, 2.0, 1.0);
      }`,
    fragmentShader: /* glsl */ `
      uniform highp sampler2D map;
      varying vec2 place;
      varying vec2 depths;
      #include <common>
      #include <packing>
      void main() {
        float seen = texture2D(map, place).x;
        if (seen >= 1.0) discard;
        float z = mix(depths.x, depths.y, seen);
        #ifdef USE_REVERSED_DEPTH_BUFFER
          float written = clamp(z, 0.0, 1.0);
        #else
          float written = clamp(z * 0.5 + 0.5, 0.0, 1.0);
        #endif
        gl_FragDepth = written;
        gl_FragColor = packDepthToRGBA(written);
      }`,
  });
}

function plane() {
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute("position", new THREE.BufferAttribute(new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 1, 0]), 3));
  geometry.setIndex([0, 2, 1, 1, 2, 3]);
  return geometry;
}

/** The shape that shows avatars. What it needs from the core changes with every picture. */
function webglPicture() {
  const [material, shadow] = [pictureMaterial(), shadowMaterial()];
  const mesh = new THREE.Mesh(plane(), material);
  mesh.customDepthMaterial = shadow;
  return {
    meshes: [mesh],
    set(name, value) {
      const { uniforms } = name in shadow.uniforms ? shadow : material;
      if (value?.copy && !value.isTexture) uniforms[name].value.copy(value);
      else uniforms[name].value = value;
    },
    castShadow(casts) {
      mesh.castShadow = casts;
    },
    dispose() {
      mesh.geometry.dispose();
      material.dispose();
      shadow.dispose();
    },
  };
}

/** Puts an object where a bone was in the last picture. */
function follow(avatar, bone, object) {
  const { scene } = avatar;
  scene.worldToLocal(object.position.fromArray(avatar.bonePosition(bone)));
  scene.getWorldQuaternion(turn).invert();
  object.quaternion.fromArray(avatar.worldRotation(bone)).premultiply(turn);
}

export class Avatars extends THREE.Group {
  /** Use `createAvatars`. */
  constructor(renderer, viewer, picture) {
    super();
    this.name = "oxivrm";
    this.renderer = renderer;
    this.viewer = viewer;
    this.shown = new Map();
    this.picture = picture;
    this.textures = new Map();
    this.lights = [];
    this.searched = Infinity;
    for (const mesh of picture.meshes) {
      // It covers what it has to, wherever the group is.
      mesh.frustumCulled = false;
      mesh.matrixAutoUpdate = false;
      mesh.matrixWorldAutoUpdate = false;
      mesh.visible = false;
      mesh.raycast = () => {};
      this.add(mesh);
    }
  }

  async load(source, options) {
    const avatar = await this.viewer.load(source, options);
    const scene = new THREE.Group();
    scene.name = avatar.name;
    avatar.scene = scene;
    const objects = new Map();
    attached.set(avatar, objects);
    avatar.boneObject = (bone) => {
      if (!objects.has(bone)) {
        // An avatar may lack the bone, and a name may be no bone at all.
        if (!avatar.worldRotation(bone)) return undefined;
        const object = new THREE.Group();
        object.name = bone;
        objects.set(bone, object);
        scene.add(object);
        follow(avatar, bone, object);
      }
      return objects.get(bone);
    };
    this.shown.set(avatar, options?.touch === true);
    this.add(scene);
    return avatar;
  }

  remove(...objects) {
    for (const object of objects) {
      if (!this.shown.has(object)) {
        super.remove(object);
        continue;
      }
      this.shown.delete(object);
      super.remove(object.scene);
      this.viewer.remove(object);
      object.free();
    }
    return this;
  }

  /** A texture of the core as one of three.js. It changes when the core makes others. */
  wrap(name, handle, isDepth) {
    let texture = this.textures.get(name);
    if (texture?.sourceTexture !== handle) {
      texture?.dispose();
      texture = new THREE.ExternalTexture(handle);
      const filter = isDepth ? THREE.NearestFilter : THREE.LinearFilter;
      Object.assign(texture, { minFilter: filter, magFilter: filter, generateMipmaps: false });
      texture.type = isDepth ? THREE.FloatType : THREE.HalfFloatType;
      // With WebGL, a WebGPURenderer would turn what it knows as a depth texture upside down.
      if (isDepth && !(this.renderer.isWebGPURenderer && this.viewer.graphics === "webgl")) {
        Object.assign(texture, { isDepthTexture: true, compareFunction: null, format: THREE.DepthFormat });
      }
      // A WebGPURenderer sees now that it has one sample per pixel, and doesn't guess.
      if (this.renderer.isWebGPURenderer) this.renderer.initTexture(texture);
      this.textures.set(name, texture);
    }
    return texture;
  }

  light(seconds) {
    this.searched += seconds;
    if (this.searched > SEARCH) {
      this.searched = 0;
      this.lights.length = 0;
      let top = this;
      while (top.parent) top = top.parent;
      top.traverse((object) => object.isLight && this.lights.push(object));
    }
    const on = this.lights.filter((light) => {
      for (let object = light; object; object = object.parent) if (!object.visible) return false;
      return true;
    });
    for (const light of on) {
      light.updateWorldMatrix(true, false);
      light.target?.updateWorldMatrix(true, false);
    }
    const { settings, castsShadow } = lightOf(on, c);
    const key = JSON.stringify(settings);
    if (key !== this.lit) {
      this.lit = key;
      this.viewer.setLighting(settings, 0);
    }
    return { sun: settings.direction, castsShadow };
  }

  update(seconds, camera, afterAnimations) {
    const { picture, renderer } = this;
    const hide = () => picture.meshes.forEach((mesh) => (mesh.visible = false));
    // Someone may stand on something that moves.
    const middle = c.set(0, 0, 0);
    let count = 0;
    for (const [avatar] of this.shown) {
      const { scene } = avatar;
      scene.updateWorldMatrix(true, false);
      scene.matrixWorld.decompose(a, turn, b);
      const toward = 2 * Math.atan2(turn.y, turn.w);
      avatar.place(a.x, a.y, a.z, toward, b.y);
      middle.add(a.setY(a.y + (avatar.height * b.y) / 2));
      count++;
    }
    middle.divideScalar(Math.max(count, 1));
    camera.updateWorldMatrix(true, false);
    const { sun, castsShadow } = this.light(seconds);

    const target = renderer.getRenderTarget();
    if (target) size.set(target.width, target.height);
    else renderer.getDrawingBufferSize(size);
    const projection = camera.projectionMatrix.elements;
    // The picture is stretched if the camera has another shape than the canvas.
    const width = Math.max(1, Math.round((size.y * projection[5]) / projection[0]));
    const height = Math.max(1, size.y);
    const view = camera.matrixWorldInverse.elements;
    const near = camera.near;
    const seen = this.viewer.frameApart(seconds, { width, height, view, projection, near }, afterAnimations);
    for (const avatar of this.shown.keys()) {
      for (const [bone, object] of attached.get(avatar)) follow(avatar, bone, object);
    }
    if (!seen || count === 0) return hide();

    const parallel = projection[11] === 0;
    const [x, y] = [seen.origin[0] / width, seen.origin[1] / height];
    const [right, down] = [x + seen.size[0] / width, y + seen.size[1] / height];
    picture.set("color", this.wrap("color", seen.color, false));
    picture.set("encoded", Number(seen.isEncoded));
    picture.set("depth", this.wrap("depth", seen.depth, true));
    picture.set("corners", new THREE.Vector4(x * 2 - 1, 1 - y * 2, right * 2 - 1, 1 - down * 2));
    picture.set("reach", new THREE.Vector2(near, parallel ? 1000 : 0));
    const away = -a.copy(middle).applyMatrix4(camera.matrixWorldInverse).z;
    picture.set("fallback", parallel ? 1 + (near - away) / 1000 : near / Math.max(away, near));
    const casts = castsShadow && seen.shadow !== undefined;
    if (casts) {
      picture.set("map", this.wrap("map", seen.shadow.depth, true));
      picture.set("toWorld", new THREE.Matrix4().fromArray(seen.shadow.matrix).invert());
      picture.set("sun", a.fromArray(sun).normalize());
      picture.set("part", new THREE.Vector4().fromArray(seen.shadow.part));
    }
    picture.castShadow(casts);
    for (const mesh of picture.meshes) mesh.visible = !seen.isEmpty || casts;
    // Only for sorting it among other see-through things.
    picture.meshes[0].matrixWorld.makeTranslation(middle);
  }

  // #if touch
  pick(raycaster) {
    const { origin, direction } = raycaster.ray;
    let closest;
    for (const [avatar, touch] of this.shown) {
      if (!touch) continue;
      const hit = this.viewer.pickRay(avatar, origin.toArray(), direction.toArray());
      if (hit && hit.distance < (closest?.distance ?? Infinity)) closest = { ...hit, avatar };
    }
    return closest;
  }
  // #endif

  dispose() {
    for (const avatar of [...this.shown.keys()]) this.remove(avatar);
    this.removeFromParent();
    for (const texture of this.textures.values()) texture.dispose();
    this.picture.dispose();
    this.viewer.free();
  }
}

export async function createAvatars(renderer, options = {}) {
  let shared;
  let picture;
  // The state that it knows would be wrong after the core has drawn.
  const restore = () => {
    const [target, face, level] = [renderer.getRenderTarget(), renderer.getActiveCubeFace(), renderer.getActiveMipmapLevel()];
    // A WebGPURenderer without WebGPU forgets too much (0.188): what belongs to framebuffers stays as it
    // was, but three.js then sets it only for the first of them, and most of the scene disappears.
    const { state } = renderer.backend ?? {};
    const kept = state?.currentDrawbuffers;
    // A WebGLRenderer turns a reversed depth buffer on only once, and forgets it here (0.188).
    const depth = renderer.isWebGPURenderer ? undefined : renderer.state.buffers.depth;
    const reversed = depth?.getReversed?.();
    renderer.resetState();
    if (kept) state.currentDrawbuffers = kept;
    if (reversed) {
      depth.setReversed(true);
      depth.setClear(1);
    }
    if (target) renderer.setRenderTarget(target, face, level);
  };
  if (renderer.isWebGPURenderer) {
    // #if webgpu
    await renderer.init();
    const { backend } = renderer;
    shared = backend.isWebGPUBackend
      ? { get device() { return backend.device; } }
      : { context: backend.gl, restore };
    picture = (await import("./three-nodes.js")).nodePicture(renderer, plane());
    // #else
    throw new Error("this part of oxivrm only draws with a WebGLRenderer");
    // #endif
  } else {
    shared = { context: renderer.getContext(), restore };
    picture = webglPicture();
  }
  const viewer = await createViewer(undefined, { ...options, share: shared });
  // As other viewers for three.js draw them.
  viewer.setStyle({ from: "plain", shadows: true, headShadows: false });
  return new Avatars(renderer, viewer, picture);
}
