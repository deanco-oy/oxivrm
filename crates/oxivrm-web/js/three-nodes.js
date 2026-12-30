// What three.js in this folder shows avatars with in a WebGPURenderer. Only loaded for that one.
import * as THREE from "three/webgpu";
import {
  Fn, If, Loop, cameraFar, cameraNear, cameraProjectionMatrix, cameraViewMatrix, clamp, float, fwidth, int, ivec2, length, max, mix,
  positionGeometry, select, texture, textureSize, uniform, varying, vec2, vec4, viewZToLogarithmicDepth,
} from "three/tsl";

function empty(renderer, isDepth) {
  if (!isDepth || !renderer.backend.isWebGPUBackend) return new THREE.DataTexture(new Float32Array(4), 1, 1, THREE.RGBAFormat, THREE.FloatType);
  const depth = new THREE.DepthTexture(1, 1, THREE.FloatType);
  depth.compareFunction = null;
  renderer.initTexture(depth);
  return depth;
}

/** The depth in clip space as the buffer has it. */
function stored(renderer, depth) {
  const halves = renderer.coordinateSystem === THREE.WebGLCoordinateSystem && !renderer.reversedDepthBuffer;
  return halves ? depth.mul(0.5).add(0.5) : depth;
}

/** What shows the avatars to one eye, or to the only camera. */
function sight(renderer, geometry) {
  const values = {
    color: texture(empty(renderer, false)),
    encoded: uniform(0),
    depth: texture(empty(renderer, true)),
    corners: uniform(new THREE.Vector4()),
    reach: uniform(new THREE.Vector2(0.1, 0)),
    fallback: uniform(1),
  };
  const { color, corners, depth, encoded, fallback, reach } = values;
  const place = varying(positionGeometry.xy);
  const from = (found) =>
    select(reach.y.equal(0), reach.x.negate().div(found), found.sub(1).mul(reach.y).sub(reach.x));

  const material = new THREE.MeshBasicNodeMaterial();
  material.name = "oxivrm avatars";
  Object.assign(material, { transparent: true, premultipliedAlpha: true, side: THREE.DoubleSide });
  // At the distance of the avatars, from which three.js finds how much fog there is.
  const middle = cameraProjectionMatrix.mul(vec4(0, 0, from(fallback), 1));
  material.vertexNode = vec4(mix(corners.xy, corners.zw, positionGeometry.xy).mul(middle.w), middle.zw);
  const seen = color.sample(place).toVar();
  material.maskNode = seen.a.greaterThan(0);
  const shown = seen.rgb.div(max(seen.a, 1e-5));
  const linear = mix(shown.add(0.055).div(1.055).pow(2.4), shown.div(12.92), shown.lessThanEqual(0.04045));
  material.colorNode = vec4(select(encoded.greaterThan(0.5), linear, shown), seen.a);
  material.depthNode = Fn(() => {
    const size = ivec2(textureSize(depth, int(0)));
    const at = ivec2(place.mul(vec2(size))).toVar();
    // Outlines and soft edges reach beyond what has a depth.
    const found = float(depth.load(at).x).toVar();
    for (const far of [1, 2, 4]) {
      If(found.equal(0), () => {
        Loop(9, ({ i }) => {
          const other = at.add(ivec2(i.mod(3).sub(1), i.div(3).sub(1)).mul(far));
          found.assign(max(found, depth.load(clamp(other, ivec2(0), size.sub(1))).x));
        });
      });
    }
    const z = from(select(found.equal(0), fallback, found));
    if (renderer.logarithmicDepthBuffer) return viewZToLogarithmicDepth(z, cameraNear, cameraFar);
    const clip = cameraProjectionMatrix.mul(vec4(0, 0, z, 1));
    return stored(renderer, clip.z.div(clip.w));
  })();
  return { mesh: new THREE.Mesh(geometry, material), values };
}

export function nodePicture(renderer, geometry) {
  const values = {
    map: texture(empty(renderer, true)),
    toWorld: uniform(new THREE.Matrix4()),
    sun: uniform(new THREE.Vector3()),
    // Where there is anything in the map.
    part: uniform(new THREE.Vector4(0, 0, 1, 1)),
    // With `avatars.receiveShadow`.
    objects: texture(empty(renderer, true)),
    toObjects: uniform(new THREE.Matrix4()),
  };
  const { map, objects, part, sun, toObjects, toWorld } = values;

  // Draws what the core's own shadow map shows into that of the light, instead of the avatars again.
  const caster = new THREE.MeshBasicNodeMaterial();
  caster.name = "oxivrm shadow";
  Object.assign(caster, { side: THREE.DoubleSide, colorWrite: false, depthWrite: false, fog: false });
  // Nothing in the picture itself.
  caster.vertexNode = vec4(2, 2, 2, 1);
  const used = mix(part.xy, part.zw, positionGeometry.xy);
  const lit = used.mul(2).sub(1).mul(vec2(1, -1));
  const spot = (depth) => toWorld.mul(vec4(lit, depth, 1));
  // The map only fits this one light.
  const back = cameraViewMatrix.transpose().mul(vec4(0, 0, 1, 0)).xyz;
  const same = back.dot(sun).greaterThan(0.9999);
  caster.castShadowPositionNode = select(same, spot(0).xyz, spot(0).xyz.add(sun.mul(1e6)));
  const depthOf = (depth) => varying(cameraProjectionMatrix.mul(cameraViewMatrix).mul(spot(depth)).z);
  const inMap = varying(used);
  const written = (seen) => clamp(stored(renderer, mix(depthOf(0), depthOf(1), seen)), 0, 1);
  const shadow = map.sample(inMap).x;
  const everything = { maskShadowNode: shadow.lessThan(1), depthNode: written(shadow) };
  Object.assign(caster, everything);
  let withoutObjects;

  /** The map may also have the objects of the scene, which the light already sees itself. As in three.js. */
  const leaveOut = () => {
    const size = ivec2(textureSize(map, int(0)));
    const isObject = (at, seen) => {
      const middle = vec2(at).add(0.5).div(vec2(size)).mul(2).sub(1);
      const there = toObjects.mul(toWorld).mul(vec4(middle.x, middle.y.negate(), seen, 1)).xyz.toVar();
      // three.js turns depth textures upside down where there is no WebGPU.
      const found = objects.sample(renderer.backend.isWebGPUBackend ? there.xy : vec2(there.x, there.y.oneMinus())).level(0).x.toVar();
      return renderer.reversedDepthBuffer
        ? found.greaterThan(0).and(there.z.lessThanEqual(found.add(1e-4)))
        : found.lessThan(1).and(there.z.greaterThanEqual(found.sub(1e-4)));
    };
    // How deep the shadow is in the map. 1 is nothing.
    const kept = Fn(() => {
      const at = ivec2(inMap.mul(vec2(size))).toVar();
      const seen = float(map.load(at).x).toVar();
      // Next to an avatar, an object goes on a little behind itself, or light would come through between the two.
      const steps = fwidth(inMap);
      const away = int(max(steps.x, steps.y).mul(float(size.x)).ceil()).add(1).toVar();
      If(seen.lessThan(1).and(isObject(at, seen)), () => {
        const isEdge = float(0).toVar();
        for (const [x, y] of [[-1, -1], [1, -1], [-1, 1], [1, 1]]) {
          const other = clamp(at.add(ivec2(x, y).mul(away)), ivec2(0), size.sub(1)).toVar();
          const behind = float(map.load(other).x).toVar();
          If(behind.lessThan(1).and(isObject(other, behind).not()), () => void isEdge.assign(1));
        }
        seen.assign(select(isEdge.greaterThan(0.5), seen.add(float(0.03).div(length(toWorld.mul(vec4(0, 0, 1, 0)).xyz))), 2));
      });
      return seen;
    })().toVar();
    return { maskShadowNode: kept.lessThan(1), depthNode: written(kept) };
  };

  const sights = [sight(renderer, geometry)];
  const meshes = [sights[0].mesh, new THREE.Mesh(geometry, caster)];
  const change = (known, name, value) => {
    if (value?.copy && !value.isTexture) known[name].value.copy(value);
    else known[name].value = value;
  };
  const shadows = new WeakMap();
  return {
    meshes,
    /** Its place matters. */
    caster: meshes[1],
    /** Draws what a light sees into the target of its shadow, as three.js does for lights in the scene. */
    drawShadow(light, scene, camera) {
      if (!shadows.has(light)) shadows.set(light, new THREE.ShadowNode(light));
      const node = shadows.get(light);
      node.shadowMap = light.shadow.map;
      node.updateShadow({ renderer, scene, camera });
      return renderer.backend.get(light.shadow.map.depthTexture);
    },
    leaveObjects(leaves) {
      if (leaves === (caster.maskShadowNode !== everything.maskShadowNode)) return;
      if (leaves) withoutObjects ??= leaveOut();
      Object.assign(caster, leaves ? withoutObjects : everything);
      caster.needsUpdate = true;
    },
    set(name, value) {
      if (name in values) change(values, name, value);
      else for (const one of sights) change(one.values, name, value);
    },
    /**
     * For a headset, whose eyes three.js draws in one go: each has a shape of its own, which the other doesn't see.
     * Without `shown`, there is one camera again.
     */
    showEyes(shown = []) {
      for (let i = sights.length; i < shown.length; i++) {
        sights.push(sight(renderer, geometry));
        meshes.push(sights[i].mesh);
      }
      for (const [i, { mesh, values }] of sights.entries()) {
        // three.js knows the eyes by layers 1 and 2.
        if (i < Math.max(shown.length, 1)) mesh.layers.set(shown.length ? i + 1 : 0);
        else mesh.layers.disableAll();
        for (const [name, value] of Object.entries(shown[i] ?? {})) change(values, name, value);
      }
    },
    castShadow(casts) {
      meshes[1].castShadow = casts;
    },
    dispose() {
      geometry.dispose();
      for (const { mesh } of sights) mesh.material.dispose();
      caster.dispose();
    },
  };
}
