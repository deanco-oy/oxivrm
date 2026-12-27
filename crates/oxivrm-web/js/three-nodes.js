// What three.js in this folder shows avatars with in a WebGPURenderer. Only loaded for that one.
import * as THREE from "three/webgpu";
import {
  Fn, If, Loop, cameraFar, cameraNear, cameraProjectionMatrix, cameraViewMatrix, clamp, float, int, ivec2, max, mix,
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

export function nodePicture(renderer, geometry) {
  const values = {
    color: texture(empty(renderer, false)),
    encoded: uniform(0),
    depth: texture(empty(renderer, true)),
    map: texture(empty(renderer, true)),
    corners: uniform(new THREE.Vector4()),
    reach: uniform(new THREE.Vector2(0.1, 0)),
    fallback: uniform(1),
    toWorld: uniform(new THREE.Matrix4()),
    sun: uniform(new THREE.Vector3()),
    // Where there is anything in the map.
    part: uniform(new THREE.Vector4(0, 0, 1, 1)),
  };
  const { color, corners, depth, encoded, fallback, map, part, reach, sun, toWorld } = values;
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
  const shadow = map.sample(varying(used)).x;
  caster.maskShadowNode = shadow.lessThan(1);
  caster.depthNode = clamp(stored(renderer, mix(depthOf(0), depthOf(1), shadow)), 0, 1);

  const meshes = [new THREE.Mesh(geometry, material), new THREE.Mesh(geometry, caster)];
  return {
    meshes,
    set(name, value) {
      if (value?.copy && !value.isTexture) values[name].value.copy(value);
      else values[name].value = value;
    },
    castShadow(casts) {
      meshes[1].castShadow = casts;
    },
    dispose() {
      geometry.dispose();
      material.dispose();
      caster.dispose();
    },
  };
}
