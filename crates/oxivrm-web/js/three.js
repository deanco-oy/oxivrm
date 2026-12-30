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
/** Pixels along each side of the map of what shades avatars. */
const SIDE = 1024;
/** How many of these pixels its shadows begin behind the objects. */
const GAP = 2;
/** How far an avatar reaches from its middle, compared with its height, also with its arms up. */
const REACH = 0.75;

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

/** Whether three.js has all of an environment map, and does not wait for an image. */
function isReady({ isRenderTargetTexture, isCubeTexture, image }) {
  if (isRenderTargetTexture) return true;
  return isCubeTexture ? image?.length === 6 && image.every((side) => side) : image?.height > 0;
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
  // What casts the shadows, if there are any.
  const caster = main?.light.castShadow === true && brightest(main.color) > 0 ? main.light : undefined;
  return { settings, caster };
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
      { color: { value: null }, encoded: { value: 0 }, filmed: { value: 0 }, depth: { value: null }, corners: { value: new THREE.Vector4() },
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
      uniform float filmed; // 1 if they have the film curve already, and 2 if they should not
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
        if (seen.a <= 0.0 || filmed > 1.5) discard;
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
        #ifdef TONE_MAPPING
          if (filmed < 0.5) gl_FragColor.rgb = toneMapping(gl_FragColor.rgb);
        #endif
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
      part: { value: new THREE.Vector4(0, 0, 1, 1) }, objects: { value: null }, toObjects: { value: new THREE.Matrix4() } },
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
      #ifdef LEAVE_OBJECTS
        // The map then has them too, and the light already sees them itself.
        uniform highp sampler2D objects;
        uniform mat4 toWorld;
        uniform mat4 toObjects;
        bool is_object(ivec2 at) {
          float seen = texelFetch(map, at, 0).x;
          vec2 middle = (vec2(at) + 0.5) / vec2(textureSize(map, 0)) * 2.0 - 1.0;
          vec3 there = (toObjects * toWorld * vec4(middle.x, -middle.y, seen, 1.0)).xyz;
          float found = texture2D(objects, there.xy).x;
          #ifdef USE_REVERSED_DEPTH_BUFFER
            return found > 0.0 && there.z <= found + 1e-4;
          #else
            return found < 1.0 && there.z >= found - 1e-4;
          #endif
        }
      #endif
      void main() {
        ivec2 at = ivec2(place * vec2(textureSize(map, 0)));
        float seen = texelFetch(map, at, 0).x;
        if (seen >= 1.0) discard;
        #ifdef LEAVE_OBJECTS
          if (is_object(at)) {
            // Next to an avatar it goes on a little behind the object, or light would come through between
            // the two shadows.
            int away = int(ceil(max(fwidth(place.x), fwidth(place.y)) * float(textureSize(map, 0).x))) + 1;
            bool is_edge = false;
            for (int i = 0; i < 4; i++) {
              ivec2 other = clamp(at + (ivec2(i & 1, i >> 1) * 2 - 1) * away, ivec2(0), textureSize(map, 0) - 1);
              is_edge = is_edge || (texelFetch(map, other, 0).x < 1.0 && !is_object(other));
            }
            if (!is_edge) discard;
            seen += 0.03 / length(toWorld[2].xyz);
          }
        #endif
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
    /** For the next eye, while three.js already draws. */
    change(values) {
      for (const [name, value] of Object.entries(values)) this.set(name, value);
      material.uniformsNeedUpdate = true;
    },
    leaveObjects(leaves) {
      if (leaves === "LEAVE_OBJECTS" in shadow.defines) return;
      shadow.defines = leaves ? { LEAVE_OBJECTS: "" } : {};
      shadow.needsUpdate = true;
    },
    dispose() {
      mesh.geometry.dispose();
      material.dispose();
      shadow.dispose();
    },
  };
}

/**
 * What the main light sees of the scene around the avatars, without them. Only made when it is needed.
 *
 * three.js draws it like its own shadow maps, so cut-outs, skinned meshes and materials of one's own look
 * the same in it. The shadow map of the light itself has the avatars in it too, and larger pixels.
 */
class Around {
  /** A `WebGPURenderer` needs its picture for this. */
  constructor(renderer, picture) {
    this.renderer = renderer;
    this.picture = picture;
    const depthTexture = new THREE.DepthTexture(SIDE, SIDE, THREE.FloatType);
    // Nobody reads the colors.
    this.target = new THREE.WebGLRenderTarget(SIDE, SIDE, { depthTexture, format: THREE.RedFormat, generateMipmaps: false });
    this.sun = new THREE.DirectionalLight();
    this.sun.shadow.mapSize.set(SIDE, SIDE);
    // Otherwise a VSMShadowMap is blurred right away, which clears the depth.
    this.sun.shadow.isPointLightShadow = true;
    this.matrix = new THREE.Matrix4();
    // three.js draws shadows only while it draws a scene. An empty one does, and changes nothing.
    this.stage = new THREE.Scene();
  }

  get texture() {
    return this.target.depthTexture;
  }

  /** Returns `View.objects` of index.d.ts, or nothing if it has to wait for the next picture. */
  draw(scene, light, sun, balls, camera) {
    const { renderer, stage, target } = this;
    const { shadowMap, info, xr } = renderer;
    const { shadow } = this.sun;
    if (renderer.isWebGPURenderer) return this.drawNodes(scene, light, sun, balls, camera);
    // three.js makes new maps for its lights when it first meets another type, and it must not be here.
    if (this.type !== shadowMap.type) {
      this.type = shadowMap.type;
      return undefined;
    }
    this.fit(light, sun, balls);
    if (scene.matrixWorldAutoUpdate) scene.updateMatrixWorld();
    const before = [renderer.getRenderTarget(), renderer.getActiveCubeFace(), renderer.getActiveMipmapLevel()];
    const kept = [renderer.autoClear, shadowMap.autoUpdate, shadowMap.needsUpdate, info.autoReset, xr.enabled];
    shadow.map = target;
    [renderer.autoClear, info.autoReset, xr.enabled] = [false, false, false];
    stage.onAfterRender = () => {
      shadowMap.autoUpdate = true;
      shadowMap.render([this.sun], scene, camera);
    };
    try {
      renderer.setRenderTarget(target);
      renderer.render(stage, shadow.camera);
    } finally {
      [renderer.autoClear, shadowMap.autoUpdate, shadowMap.needsUpdate, info.autoReset, xr.enabled] = kept;
      renderer.setRenderTarget(...before);
    }
    const depth = renderer.properties.get(this.texture).__webglTexture;
    return { depth, side: SIDE, matrix: this.matrix.elements };
  }

  drawNodes(scene, light, sun, balls, camera) {
    const { renderer } = this;
    const { info, xr } = renderer;
    this.fit(light, sun, balls);
    if (scene.matrixWorldAutoUpdate) scene.updateMatrixWorld();
    const kept = [info.autoReset, xr.enabled];
    this.sun.shadow.map = this.target;
    [info.autoReset, xr.enabled] = [false, false];
    try {
      const { texture, textureGPU } = this.picture.drawShadow(this.sun, scene, camera);
      return { depth: texture ?? textureGPU, side: SIDE, matrix: this.matrix.elements };
    } finally {
      [info.autoReset, xr.enabled] = kept;
    }
  }

  /** Lets the light look at the avatars, from as far away as the one of the scene. */
  fit(light, sun, balls) {
    const { target, shadow } = this.sun;
    const { camera } = shadow;
    // The same axes as those of the camera that looks along the light.
    const toLight = new THREE.Matrix4().lookAt(sun, a.set(0, 0, 0), camera.up).transpose();
    const box = new THREE.Box3();
    for (const { center, radius } of balls) {
      a.copy(center).applyMatrix4(toLight);
      box.expandByPoint(b.copy(a).addScalar(radius)).expandByPoint(b.copy(a).subScalar(radius));
    }
    const middle = box.getCenter(new THREE.Vector3());
    const half = Math.max(box.max.x - box.min.x, box.max.y - box.min.y) / 2;
    const pixel = (2 * half) / SIDE;
    // Moves by whole pixels, so that edges stay calm while somebody walks.
    middle.x = Math.round(middle.x / pixel) * pixel;
    middle.y = Math.round(middle.y / pixel) * pixel;
    middle.z = a.setFromMatrixPosition(light.matrixWorld).applyMatrix4(toLight).z - light.shadow.camera.near;
    const deep = Math.max(middle.z - box.min.z, pixel);
    this.sun.position.copy(middle).applyMatrix4(toLight.transpose());
    target.position.copy(this.sun.position).sub(sun);
    this.sun.updateMatrixWorld();
    target.updateMatrixWorld();
    Object.assign(camera, { left: -half, right: half, top: half, bottom: -half, near: 0, far: deep });
    const { renderer } = this;
    const isReversed = renderer.isWebGPURenderer ? renderer.reversedDepthBuffer : renderer.state.buffers.depth.getReversed();
    camera._reversedDepth = isReversed;
    camera.coordinateSystem = renderer.coordinateSystem;
    camera.updateProjectionMatrix();
    shadow.updateMatrices(this.sun);
    this.matrix.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse);
    // To places from 0 to 1. Shadows begin a little behind the objects that cast them.
    const gap = ((isReversed ? -GAP : GAP) * pixel) / deep;
    const isWebGPU = renderer.coordinateSystem === THREE.WebGPUCoordinateSystem;
    // WebGPU begins at the top, and has depths from 0 to 1.
    const [up, deeper] = [isWebGPU ? -0.5 : 0.5, isReversed || isWebGPU ? 1 : 0.5];
    const places = new THREE.Matrix4().set(0.5, 0, 0, 0.5, 0, up, 0, 0.5, 0, 0, deeper, 1 - deeper - gap, 0, 0, 0, 1);
    this.matrix.premultiply(places);
  }

  dispose() {
    this.target.depthTexture.dispose();
    this.target.dispose();
  }
}

/** Puts an object where a bone was in the last picture. */
function follow(avatar, bone, object) {
  const { scene } = avatar;
  scene.worldToLocal(object.position.fromArray(avatar.bonePosition(bone)));
  scene.getWorldQuaternion(turn).invert();
  object.quaternion.fromArray(avatar.worldRotation(bone)).premultiply(turn);
}

/** The exposure of the film curve that the core has too, if what is drawn now gets it. */
function filmOf(renderer) {
  return renderer.toneMapping === THREE.ACESFilmicToneMapping ? renderer.toneMappingExposure : undefined;
}

/** Whether what is drawn now shows colors above 1 like 1, apart from that film curve. */
function clamps(renderer) {
  const target = renderer.getRenderTarget();
  // three.js has film curves only on the screen and in headsets.
  const isShown = !target || target.isXRRenderTarget === true;
  const isKnown = renderer.toneMapping === THREE.NoToneMapping || (isShown && filmOf(renderer) !== undefined);
  const isUsual = isKnown && (target?.texture.type ?? THREE.UnsignedByteType) === THREE.UnsignedByteType;
  // A WebGPURenderer mostly draws into something else first.
  return isUsual && !renderer.isWebGPURenderer;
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
    this.adopt();
    this.receiveEnvironment = true;
    this.clamps = true;
    this.clamp();
    // Only here three.js tells what it draws into, such as the pictures of an EffectComposer.
    picture.meshes[0].onBeforeRender = (_, scene, seenBy) => {
      const values = this.eyes?.get(seenBy);
      if (values) picture.change(values);
      this.clamps &&= clamps(renderer);
      // The next picture is right. Until then nothing is better than the film curve twice.
      if (!this.clamps && this.film !== undefined) picture.set("filmed", 2);
    };
  }

  /** Puts the shapes of the picture into the group. */
  adopt() {
    for (const mesh of this.picture.meshes) {
      if (mesh.parent) continue;
      // It covers what it has to, wherever the group is.
      mesh.frustumCulled = false;
      mesh.matrixAutoUpdate = false;
      mesh.matrixWorldAutoUpdate = false;
      mesh.visible = false;
      mesh.raycast = () => {};
      this.add(mesh);
    }
  }

  /** Smaller colors save power. Once a picture needed more, it keeps them, because others take time to make. */
  clamp() {
    this.clamps &&= clamps(this.renderer);
    const film = this.clamps ? filmOf(this.renderer) : undefined;
    if (this.clamped === this.clamps && this.film === film) return;
    Object.assign(this, { clamped: this.clamps, film });
    this.viewer.clampColors(this.clamps, film);
  }

  async load(source, options) {
    this.clamp();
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
      this.top = this;
      while (this.top.parent) this.top = this.top.parent;
      this.top.traverse((object) => object.isLight && this.lights.push(object));
    }
    const on = this.lights.filter((light) => {
      for (let object = light; object; object = object.parent) if (!object.visible) return false;
      return true;
    });
    for (const light of on) {
      light.updateWorldMatrix(true, false);
      light.target?.updateWorldMatrix(true, false);
    }
    const { settings, caster } = lightOf(on, c);
    this.environment(settings);
    const key = JSON.stringify(settings);
    if (key !== this.lit) {
      this.lit = key;
      this.viewer.setLighting(settings, 0);
    }
    return { sun: settings.direction, caster };
  }

  /** Lets the environment map of the scene light the avatars. `settings` is the other light. */
  environment(settings) {
    const { environment: map, environmentIntensity = 1, environmentRotation = new THREE.Euler() } = this.top;
    const { room } = this;
    if (!map || !this.receiveEnvironment) {
      if (room?.numbers) this.viewer.setReflections();
      this.room = undefined;
      return;
    }
    // The core can turn it around the vertical axis itself.
    const isUpright = environmentRotation.x === 0 && environmentRotation.z === 0;
    const { x, y, z, order } = environmentRotation;
    const key = [map.uuid, map.version, map.pmremVersion, isUpright ? "" : [x, y, z, order]].join();
    // Some pages change it all the time, and each time takes a while.
    const isDue = !room || (!room.isBusy && performance.now() - room.time > 1000);
    if (room?.key !== key && isDue && isReady(map)) this.look(key, map, isUpright ? new THREE.Euler() : environmentRotation);
    if (!this.room?.isThere) return;
    const { color, sky, ground, lamps } = settings;
    const isAlone = [color, sky, ground].every((one) => brightest(one) === 0) && lamps.length === 0;
    const numbers = [environmentIntensity, isUpright ? y : 0, 1, Number(this.environmentOnToon ?? isAlone)];
    if (this.room.numbers?.join() === numbers.join()) return;
    this.room.numbers = numbers;
    this.viewer.tuneSurroundings(...numbers);
  }

  /** Reads an environment map, which takes a few pictures. Until then the last one stays. */
  async look(key, map, rotation) {
    const room = { ...this.room, key, isBusy: true, time: performance.now() };
    this.room = room;
    const found = await import("./three-room.js").then(({ panoramaOf }) => panoramaOf(this.renderer, map, rotation)).catch(console.warn);
    room.isBusy = false;
    if (!found || this.room !== room) return;
    Object.assign(room, { isThere: true, numbers: undefined });
    this.viewer.setReflections(found);
  }

  /** What shades the avatars, as `View.objects` of index.d.ts. */
  objects(caster, sun, balls, camera) {
    const { renderer } = this;
    if (!this.receiveShadow || !caster || balls.length === 0 || !renderer.shadowMap.enabled) return undefined;
    this.around ??= new Around(renderer, this.picture);
    // The avatars shade themselves without it.
    for (const mesh of this.picture.meshes) mesh.visible = false;
    return this.around.draw(this.top, caster, new THREE.Vector3(...sun).normalize(), balls, camera);
  }

  /** The cameras of the eyes if a headset shows the picture, where they are now. */
  eyesOf(camera) {
    const { renderer } = this;
    const { xr } = renderer;
    if (!xr?.enabled || !xr.isPresenting) return undefined;
    if (xr.useMultiview?.()) throw new Error("oxivrm can't draw for headsets with the option multiview of WebGPURenderer");
    // three.js otherwise moves them while it draws, which is too late. A second time changes nothing.
    camera.parent?.updateWorldMatrix(true, false);
    if (xr.cameraAutoUpdate) xr.updateCamera(camera);
    const { cameras } = xr.getCamera();
    // A headset may not know yet where it is.
    return cameras.length ? cameras : undefined;
  }

  /** How many rows the picture has that three.js draws next. */
  targetHeight() {
    const target = this.renderer.getRenderTarget();
    return target ? target.height : this.renderer.getDrawingBufferSize(size).y;
  }

  /** What the shape needs to show a picture of the core. `index` counts the eyes. */
  placeOf(seen, { width, height, projection, near }, camera, middle, index) {
    const parallel = projection[11] === 0;
    const [x, y] = [seen.origin[0] / width, seen.origin[1] / height];
    const [right, down] = [x + seen.size[0] / width, y + seen.size[1] / height];
    const away = -a.copy(middle).applyMatrix4(camera.matrixWorldInverse).z;
    return {
      color: this.wrap(`color ${index}`, seen.color, false),
      depth: this.wrap(`depth ${index}`, seen.depth, true),
      corners: new THREE.Vector4(x * 2 - 1, 1 - y * 2, right * 2 - 1, 1 - down * 2),
      reach: new THREE.Vector2(near, parallel ? 1000 : 0),
      fallback: parallel ? 1 + (near - away) / 1000 : near / Math.max(away, near),
    };
  }

  update(seconds, camera, afterAnimations) {
    this.clamp();
    const { picture, renderer } = this;
    const hide = () => picture.meshes.forEach((mesh) => (mesh.visible = false));
    // Someone may stand on something that moves.
    const middle = c.set(0, 0, 0);
    const balls = [];
    let count = 0;
    for (const [avatar] of this.shown) {
      const { scene } = avatar;
      scene.updateWorldMatrix(true, false);
      scene.matrixWorld.decompose(a, turn, b);
      const toward = 2 * Math.atan2(turn.y, turn.w);
      avatar.place(a.x, a.y, a.z, toward, b.y);
      middle.add(a.setY(a.y + (avatar.height * b.y) / 2));
      balls.push(new THREE.Sphere(a.clone(), avatar.height * b.y * REACH));
      count++;
    }
    middle.divideScalar(Math.max(count, 1));
    const eyes = this.eyesOf(camera);
    camera.updateWorldMatrix(true, false);
    const { sun, caster } = this.light(seconds);

    const objects = this.objects(caster, sun, balls, camera);
    const cameras = eyes ?? [camera];
    const views = cameras.map((seenBy) => {
      const projection = seenBy.projectionMatrix.elements;
      const height = Math.max(1, eyes ? seenBy.viewport.w : this.targetHeight());
      // The picture is stretched if the camera has another shape than the canvas.
      const width = Math.max(1, Math.round((height * projection[5]) / projection[0]));
      return { width, height, view: seenBy.matrixWorldInverse.elements, projection, near: seenBy.near, objects };
    });
    const seenNow = this.viewer.frameApart(seconds, eyes ? views : views[0], afterAnimations);
    const all = eyes || !seenNow ? seenNow : [seenNow];
    for (const avatar of this.shown.keys()) {
      for (const [bone, object] of attached.get(avatar)) follow(avatar, bone, object);
    }
    this.eyes = undefined;
    if (!all || count === 0) return hide();

    // After a headset, the second eye is gone.
    for (const [name, texture] of this.textures) {
      if (!(name.split(" ")[1] >= all.length)) continue;
      texture.dispose();
      this.textures.delete(name);
    }
    const shown = all.map((seen, i) => this.placeOf(seen, views[i], cameras[i], middle, i));
    // The last one also saw the shadow.
    const seen = all.at(-1);
    for (const [name, value] of Object.entries(shown[0])) picture.set(name, value);
    // three.js draws them one after the other, and tells before each.
    if (eyes) this.eyes = new Map(cameras.map((seenBy, i) => [seenBy, shown[i]]));
    picture.set("encoded", Number(seen.isEncoded));
    if (!renderer.isWebGPURenderer) picture.set("filmed", Number(seen.hasFilm));
    const casts = caster !== undefined && seen.shadow !== undefined;
    if (casts) {
      picture.set("map", this.wrap("map", seen.shadow.depth, true));
      picture.set("toWorld", new THREE.Matrix4().fromArray(seen.shadow.matrix).invert());
      picture.set("sun", a.fromArray(sun).normalize());
      picture.set("part", new THREE.Vector4().fromArray(seen.shadow.part));
      if (objects) {
        picture.set("objects", this.around.texture);
        picture.set("toObjects", new THREE.Matrix4().fromArray(objects.matrix));
      }
      picture.leaveObjects?.(objects !== undefined);
    }
    picture.castShadow(casts);
    // A WebGPURenderer draws all eyes in one go.
    picture.showEyes?.(eyes && shown);
    this.adopt();
    for (const mesh of picture.meshes) {
      mesh.visible = !all.every(({ isEmpty }) => isEmpty) || casts;
      // Only for sorting it among other see-through things.
      if (mesh !== picture.caster) mesh.matrixWorld.makeTranslation(middle);
    }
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
    this.room = undefined;
    this.around?.dispose();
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
