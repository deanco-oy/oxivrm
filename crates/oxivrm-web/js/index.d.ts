// build.mjs leaves out what stands between `#if` and `#endif` without that feature of Cargo.toml.
import { Avatar, Motion, Viewer } from "./oxivrm_core.js";
// #if props
import { Prop } from "./oxivrm_core.js";
export { Prop };
// #endif
// #if lipsync
import { Speech } from "./oxivrm_core.js";
export { Speech };
// #endif

export { Avatar, Motion, Viewer };

/** A URL, a file that someone picked or dropped, or the content of a file. */
export type Source = string | URL | Blob | ArrayBuffer | Uint8Array;

export interface Options {
  /** Medium by default. Low suits phones and high suits large pictures. */
  quality?: "low" | "medium" | "high";
  /** Where `oxivrm_core_bg.wasm` is, or its content. By default next to this file. */
  wasm?: string | URL | ArrayBuffer | Uint8Array;
  /** Where `worker.js` is. By default next to this file. */
  worker?: string | URL;
}

/** Prepares a canvas. Fails if the browser or the computer has no WebGPU. */
export function createViewer(canvas: HTMLCanvasElement, options?: Options): Promise<Viewer>;

/** Reads an animation: VRMA, FBX, BVH, glTF or VMD. */
export function loadMotion(source: Source): Promise<Motion>;
// #if lipsync

/** Finds the mouth shapes in a recording, in any format that the browser plays. */
export function loadSpeech(source: Source): Promise<Speech>;
// #endif

export interface LoadOptions {
  /** Called while the file is read, with the share that is done, from 0 to 1. */
  progress?: (share: number) => void;
  /** Stops loading. */
  signal?: AbortSignal;
}

export interface AvatarOptions extends LoadOptions {
  // #if touch
  /** Prepares it for `pick`, which takes some memory and a moment longer. */
  touch?: boolean;
  // #endif
}

/** A bone's name in VRM 1.0, such as "leftHand", or a group of bones. */
export type Part = "upperBody" | "lowerBody" | "leftArm" | "rightArm" | "headAndNeck" | "face" | "gaze" | (string & {});

export interface PlayOptions {
  /** Animations on higher layers go on top of lower ones. 0 by default, and up to 255. */
  layer?: number;
  /** Seconds to move over from what is shown now. 0.4 by default. */
  fade?: number;
  /** 1 by default. */
  speed?: number;
  /** "loop" is the default. "hold" stays in the last pose, and "once" leaves the layer. */
  repeat?: "loop" | "hold" | "once";
  /** Moves only these, such as ["rightArm", "face"]. */
  parts?: Part[];
  /** Adds the movement to the layers below, instead of replacing them. */
  add?: boolean;
}

/** "#rrggbb", or the amounts of red, green and blue light, where 1 is not the limit. */
export type Color = string | [number, number, number];
export type Mood = "studio" | "day" | "sunset" | "night" | "candle" | "neon";
export type Point = [number, number, number];

/** A light bulb, a spotlight that shines toward a point, or a light far away in a direction. */
export type Lamp =
  | { color?: Color; position: Point }
  /** `angle` is how wide the cone is, in degrees. 45 by default. */
  | { color?: Color; position: Point; toward: Point; angle?: number }
  | { color?: Color; direction: Point };

/** A light of your own. What is left out is that of a mood. */
export interface Light {
  /** Where the rest comes from. "studio" by default. */
  from?: Mood;
  /** Points to the main light. */
  direction?: Point;
  /** Of the main light. */
  color?: Color;
  /** Light from above, that reaches everything. */
  sky?: Color;
  /** Light from below. */
  ground?: Color;
  /** The bright edge of the avatar. */
  rim?: Color;
  /** How wide that edge is. 0 leaves it out. */
  rimWidth?: number;
  /** Up to four more. */
  lamps?: Lamp[];
}
// #if touch

/** What is under a point of the canvas. */
export interface Picked {
  /** The bone's name in VRM 1.0. Hair counts as the head and a skirt as the hips. */
  bone: string | undefined;
  position: Point;
  /** The direction away from the surface. */
  normal: Point;
  /** Meters from the camera. */
  distance: number;
}
// #endif

declare module "./oxivrm_core.js" {
  interface Viewer {
    /** Loads a VRM avatar and shows it. The page keeps moving meanwhile. */
    load(source: Source, options?: AvatarOptions): Promise<Avatar>;
    // #if props
    /** Loads a room, a piece of furniture or a thing to hold, from a .glb file. */
    loadProp(source: Source, options?: LoadOptions): Promise<Prop>;
    /** Stops showing an avatar or prop. Its memory is freed once its `free()` was called too. */
    remove(shown: Avatar | Prop): void;
    /**
     * Lights the scene with the lamps in the file of a prop, besides `setLighting`. The
     * brightest gets `brightness`, 1 by default. Without a prop they go out.
     */
    useLampsOf(prop?: Prop, brightness?: number): void;
    // #else
    /** Stops showing an avatar. Its memory is freed once its `free()` was called too. */
    remove(shown: Avatar): void;
    // #endif
    /** Changes the light to a mood, or to one of your own, over `seconds`. */
    setLighting(light: Mood | Light, seconds?: number): void;
    /**
     * Gives metal and leather something to reflect: "studio" has soft lights, and a panorama that
     * is twice as wide as high shows all directions. Nothing switches it off. `turn` is in
     * radians. The brightness, 1 by default, does not follow `setLighting`.
     */
    setReflections(source?: "studio" | Source, options?: { brightness?: number; turn?: number }): Promise<void>;
    /**
     * Shows what an avatar sees, without its own head. Without an avatar, the camera is back
     * where `setCamera` put it. `fov` is the vertical field of view in degrees, 60 by default.
     */
    setFirstPerson(avatar?: Avatar, fov?: number): void;
    // #if touch
    /**
     * Finds what part of an avatar is at a point of the canvas, in the pixels of the page, such
     * as `offsetX` and `offsetY` of a click. Needs an avatar loaded with `touch`.
     */
    pick(avatar: Avatar, x: number, y: number): Picked | undefined;
    // #endif
    /**
     * Moves everything on by `seconds` and draws it, as large as `canvas.width` and
     * `canvas.height`. Call it once per animation frame, or let `run` do it. If the graphics
     * card was reset, it loads everything again by itself.
     */
    frame(seconds: number): void;
    /**
     * Draws the canvas in every animation frame, in the size it has on the page.
     * Returns a function that stops it.
     */
    run(canvas: HTMLCanvasElement, beforeFrame?: (seconds: number) => void): () => void;
  }

  interface Avatar {
    /** Plays an animation. It replaces the one on the same layer. */
    play(motion: Motion, options?: PlayOptions): void;
    /**
     * Adds an expression, or replaces the one with this name. `morphs` are names from
     * `Avatar.morphs` and how far each moves, such as { smile: 1, brow_up: 0.3 }.
     * `setExpression` and animations can use it from then on.
     */
    addExpression(name: string, morphs: Record<string, number>): void;
    // #if lipsync
    /**
     * Moves the mouth to the voice that an audio node plays, such as a
     * `MediaElementAudioSourceNode` or a microphone. Returns a function that stops it.
     */
    listen(node: AudioNode): () => void;
    // #endif
  }
}
