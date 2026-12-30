import { type Camera, Group, type Object3D, type Raycaster, type WebGLRenderer } from "three";
// #if webgpu
import type { WebGPURenderer } from "three/webgpu";
// #endif
// #if touch
import type { Avatar, AvatarOptions, Options, Picked, Source, Viewer } from "./index.js";
// #else
import type { Avatar, AvatarOptions, Options, Source, Viewer } from "./index.js";
// #endif

/** An avatar in a scene of three.js. */
export type SceneAvatar = Avatar & {
  /**
   * Where the avatar stands in the scene. Move it, turn it around its vertical axis, and scale it evenly.
   * What is attached here moves with the place of the avatar, and not with its bones.
   */
  scene: Group;
  /**
   * An object in the scene that follows a bone, for things of three.js that the avatar holds or wears:
   * `avatar.boneObject("leftHand").add(mug)`. Its axes are those of an avatar in T-pose that faces +Z, so its
   * children turn with the bone and grow with the avatar. `update` moves it. Each bone has one, and
   * `avatars.remove(avatar)` takes it out too. `undefined` if the avatar lacks the bone. Throws if the name is not
   * a VRM bone name.
   */
  boneObject(bone: string): Object3D | undefined;
};

// #if touch
export type SceneHit = Picked & { avatar: SceneAvatar };

// #endif
/**
 * The avatars of a scene. Add it once, at the top of the scene.
 *
 * They take the light of the scene: ambient and hemisphere lights, the brightest directional light with its
 * shadow, and the four strongest others of the directional, point and spot lights.
 */
export class Avatars extends Group {
  private constructor();
  /** For everything else that oxivrm offers. Do not call its `frame`, `run`, `setCamera` or `free`. */
  readonly viewer: Viewer;
  /**
   * Whether objects of the scene with `castShadow` shade the avatars, in the light of the main directional light if it
   * casts shadows too. `false` by default: it then costs nothing, and otherwise the objects around the avatars are
   * drawn into one more shadow map.
   */
  receiveShadow: boolean;
  /**
   * Whether `scene.environment` lights the avatars. `true` by default. They get it a few pictures after the scene, and
   * where it changes all the time, once per second. Set it to `false` if you call `viewer.setReflections` yourself.
   */
  receiveEnvironment: boolean;
  /**
   * Whether the environment map of the scene also lights cel-shaded parts. Other viewers for three.js leave them out,
   * so by default it only does where the scene has no other light, and they would be black.
   */
  environmentOnToon?: boolean;
  /**
   * Whether the avatars may be drawn with smaller colors, which takes less graphics memory. `true` at first. It
   * becomes `false` by itself, and stays so, once a picture needs colors brighter than white, such as for an
   * `EffectComposer`. Setting it to `false` right after `createAvatars` spares such a page the change.
   */
  clamps: boolean;
  /**
   * Whether they are drawn that way if the style has `webMixing`. Only with a `WebGLRenderer`, and with
   * `NoToneMapping` or `ACESFilmicToneMapping`.
   */
  readonly clamped: boolean;
  /** Loads a VRM avatar and shows it. */
  load(source: Source, options?: AvatarOptions): Promise<SceneAvatar>;
  /**
   * Moves the avatars on by `seconds` and draws them as `camera` sees them. Call it right before
   * `renderer.render(scene, camera)`, with the render target that the picture goes to already set.
   */
  update(seconds: number, camera: Camera, afterAnimations?: (seconds: number) => void): void;
  // #if touch
  /** The closest avatar that a ray hits, of those loaded with `touch`. */
  pick(raycaster: Raycaster): SceneHit | undefined;
  // #endif
  /** Also takes out avatars, and gives their memory back. */
  remove(...objects: (Object3D | SceneAvatar)[]): this;
  /** Takes everything out of the scene and gives its memory back. The renderer goes on. */
  dispose(): void;
}

/**
 * Prepares avatars for the scenes of a renderer. They are drawn with its WebGPU device or its WebGL
 * context, so nothing has to be copied, and each needs only its own part of oxivrm. A page can use one
 * of both. Call this before `loadMotion`.
 */
export function createAvatars(
  // #if webgpu
  renderer: WebGLRenderer | WebGPURenderer,
  // #else
  renderer: WebGLRenderer,
  // #endif
  options?: Omit<Options, "graphics" | "share">,
): Promise<Avatars>;
