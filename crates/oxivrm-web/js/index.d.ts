// build.mjs leaves out what stands between `#if` and `#endif` without that feature of Cargo.toml.
import { Avatar, Motion, Viewer } from "./oxivrm_core.js";
// #if props
import { Prop } from "./oxivrm_core.js";
export { Prop };
// #endif
// #if shaders
import { Shader } from "./oxivrm_core.js";
export { Shader };
// #endif
// #if lipsync
import { Speech } from "./oxivrm_lipsync.js";
export { Speech };
// #endif

export { Avatar, Motion, Viewer };

type Content = string | URL | Blob | ArrayBuffer | Uint8Array | Response;

/**
 * A URL, a file that someone picked or dropped, or the content of a file. Or a promise of one:
 * `fetch(url)` before `createViewer` lets the browser get the file while the graphics card starts.
 */
export type Source = Content | Promise<Content>;

/**
 * Why something failed: the `code` of an error.
 *
 * - "no-gpu": the browser has neither WebGPU nor WebGL 2, or no graphics card answers.
 * - "not-found": a file cannot be loaded from its address, also one of this library.
 * - "bad-file": it is not an avatar, animation, picture or sound that can be read.
 * - "out-of-memory": the graphics card or the page has no room for it.
 // #if shaders
 * - "bad-shader": the code of a shader has mistakes. The message says where.
 // #endif
 * - "gpu-lost": the graphics card was taken away too often, so the viewer gave up.
 *
 * Other errors come from wrong calls and have none. What was stopped with a `signal`, or by freeing
 * the viewer, fails with an "AbortError" as usual.
 */
export type ErrorCode = "no-gpu" | "not-found" | "bad-file" | "out-of-memory" | "gpu-lost" | "bad-shader";

/** The errors of `createViewer`, `load` and other functions that load something. */
export interface CodedError extends Error {
  code: ErrorCode;
}

export interface Options {
  /** Medium by default. Low suits phones and high suits large pictures. */
  quality?: "low" | "medium" | "high";
  /** Where `oxivrm_core_bg.wasm` is, or its content. By default next to this file. */
  wasm?: string | URL | ArrayBuffer | Uint8Array;
  /** Where `worker.js` is. By default next to this file. */
  worker?: string | URL;
  // #if convert
  /** Where `oxivrm_convert_bg.wasm` is, or its content, which only pages load that read other animations than VRMA. */
  convert?: string | URL | ArrayBuffer | Uint8Array;
  // #endif
  // #if lipsync
  /** Where `oxivrm_lipsync_bg.wasm` is, or its content, which only pages load that use lip sync. */
  lipsync?: string | URL | ArrayBuffer | Uint8Array;
  // #endif
  // #if unity
  /** Where `oxivrm_unity_bg.wasm` is, or its content, which only pages load that open Unity packages. */
  unity?: string | URL | ArrayBuffer | Uint8Array;
  // #endif
  // #if unpack
  /**
   * Where `unpack_images_bg.wasm` and `unpack_meshes_bg.wasm` are, or their content. By default next to this
   * file. They are fetched only for avatars with KTX2 images, or with meshes packed with Draco or meshopt.
   */
  unpack?: { images?: string | URL | ArrayBuffer | Uint8Array; meshes?: string | URL | ArrayBuffer | Uint8Array };
  // #endif
  /**
   * What compresses images. By default the graphics card, if it can, which shows avatars sooner.
   * In a test with a large avatar, the browser then held on to about 30 MB more of graphics memory.
   * Web workers do without that, and take one to two seconds longer for such an avatar.
   */
  images?: "gpu" | "workers";
  /**
   * How many pixels `run` draws in the width of a CSS pixel at most. 2 by default. Phones have
   * up to 4, where more than 2 costs a lot of memory and battery, and hardly shows.
   */
  maxPixelRatio?: number;
  // #if webgpu
  // #if webgl
  /**
   * WebGPU, or WebGL 2 where that is missing or does not start. All viewers of a page use the same, and the first
   * call decides, also one of `loadMotion`. "webgl" is for trying out how it looks.
   */
  graphics?: "webgpu" | "webgl";
  /** Where the files for browsers without WebGPU are. By default in the folder `webgl`. */
  webgl?: { wasm?: string | URL | ArrayBuffer | Uint8Array; worker?: string | URL };
  // #endif
  // #endif
  // #if share
  /** Draws with the graphics connection of another library, for `Viewer.frameApart`. */
  share?: Share;
  // #endif
}
// #if share

// #if webgpu
/**
 * Either the WebGPU device of another library, or its WebGL 2 context. The core changes the settings of
 * a context, so `restore` has to tell the other library that it can't rely on those it knows.
 */
export type Share = { device: GPUDevice } | { context: WebGL2RenderingContext; restore(): void };
// #else
/**
 * The WebGL 2 context of another library. The core changes its settings, so `restore` has to tell the other library
 * that it can't rely on those it knows.
 */
export type Share = { context: WebGL2RenderingContext; restore(): void };
// #endif

/** The camera of another library. */
export interface View {
  /** The size of the whole picture in pixels. */
  width: number;
  height: number;
  /** From the world to the camera, which looks along its -Z axis. All matrices go column by column. */
  view: ArrayLike<number>;
  /** From the camera to the picture. Its depth does not matter. */
  projection: ArrayLike<number>;
  /** The closest distance that is drawn. */
  near: number;
  /** What shades the avatars besides themselves. */
  objects?: {
    /**
     * What the main light sees of them, without the avatars: a square `depth32float` or `DEPTH_COMPONENT32F`
     * texture without mipmaps and `TEXTURE_COMPARE_MODE`, with `side` pixels along each side. Where nothing is, it has the depth that is
     * farthest from the light, 0 or 1.
     */
    depth: GPUTexture | WebGLTexture;
    side: number;
    /**
     * From the world to places in the texture: x and y from 0 at its first pixel to 1, and z as in the texture,
     * a little away from the light, because it decides how far behind the objects their shadows begin. The
     * light has no perspective.
     */
    matrix: ArrayLike<number>;
  };
}

/** Avatars without a canvas. The textures are the core's own: read them before the next frame. */
export interface Apart {
  /**
   * Linear colors, multiplied with their alpha, in `rgba16float`. sRGB colors if `isEncoded`, which can be in
   * `rgba8unorm` after `clampColors`.
   */
  color: GPUTexture | WebGLTexture;
  /** Whether the style has `webMixing`. Divide the colors by their alpha before you turn them into linear ones. */
  isEncoded: boolean;
  /** Whether they have the film curve from `clampColors` already. */
  hasFilm: boolean;
  /**
   * In `depth32float`: `near` divided by the distance, and 0 where nothing is. Outlines and other edges may or may not
   * be in it.
   */
  depth: GPUTexture | WebGLTexture;
  /** The part of the picture that the textures cover, in pixels from its top left corner. */
  origin: [number, number];
  size: [number, number];
  /** Whether no avatar is in sight. */
  isEmpty: boolean;
  /**
   * What the main light sees, if avatars cast shadows. `part` has the left, top, right and bottom of what is not
   * empty in it, from 0 to 1.
   */
  shadow?: { depth: GPUTexture | WebGLTexture; size: number; matrix: Float32Array; part: number[] };
}
// #endif

// #if webgl
// #if webgpu
/** Prepares a canvas. Fails if the browser or the computer has neither WebGPU nor WebGL 2. */
// #else
/** Prepares a canvas. Fails if the browser or the computer has no WebGL 2. */
// #endif
// #else
/** Prepares a canvas. Fails if the browser or the computer has no WebGPU. */
// #endif
export function createViewer(canvas: HTMLCanvasElement, options?: Options): Promise<Viewer>;
// #if share
/** Draws for another library, which gets the pictures from `frameApart`. */
export function createViewer(canvas: undefined, options: Options & { share: Share }): Promise<Viewer>;
// #endif

// #if convert
/** Reads an animation: VRMA, FBX, BVH, glTF or VMD. */
// #else
/** Reads an animation in a VRMA file. */
// #endif
export function loadMotion(source: Source): Promise<Motion>;
// #if unity

/** An avatar of a Unity package, converted to VRM. */
export interface ConvertedAvatar {
  /** The content of a .vrm file, for `Viewer.load` or to save. */
  vrm: Uint8Array;
  name: string;
  /** The names of all avatars in the package. */
  avatars: string[];
  /** What looks different from the original, and which files may have the terms of use. */
  notes: string[];
}

/**
 * Turns an avatar in a Unity package into VRM. `Viewer.load` does this too, with the first avatar, when it gets a
 * package. `avatar` is the place in `avatars`, `authors` is written into the file, and `allShapes` keeps the face
 * shapes that no expression uses.
 *
 * Only open avatars whose terms allow it. Files that games have built, such as .vrca, cannot be opened.
 */
export function convertUnity(
  source: Source,
  options?: { avatar?: number; authors?: string[]; allShapes?: boolean },
): Promise<ConvertedAvatar>;
// #endif
// #if lipsync

/** Finds the mouth shapes in a recording, in any format that the browser plays. */
export function loadSpeech(source: Source): Promise<Speech>;

/**
 * Loads what finds mouth shapes, about 40 KB, before it is needed. `loadSpeech` and `Avatar.listen` do it by themselves.
 * Call it for a `listen` that begins at once, and before `new Speech`.
 */
export function prepareSpeech(): Promise<void>;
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
  /**
   * How much shadow of the avatar itself, such as that of its head, falls on the neck, from 0 for none to 1, the
   * default. That goes for `shadows` and `bodyShadow`. Rooms and others still shade it, and the rest of the body
   * keeps its shadows. For avatars that look better with a bright neck.
   */
  neckShadow?: number;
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

/** How avatars are drawn. What is left out stays as it is. */
export interface Style {
  /**
   * Starts from the usual style, or from plain MToon as other viewers draw it. "web" is plain with
   * `physicalLights`: with the lights of an app that uses the usual web libraries, avatars look as they do there.
   */
  from?: "default" | "plain" | "web";
  /** Gap-free outlines, crisp shadow edges, and light and rim light in the colors of the scene. */
  extras?: boolean;
  /** Whether the main light casts shadows. */
  shadows?: boolean;
  /** Whether hair and hats cast shadows on the face. */
  headShadows?: boolean;
  /** Whether lamps cast shadows, like `setLampShadows`. */
  lampShadows?: boolean;
  /**
   * A wide, soft shadow on neck, skin and clothes, for avatars that look flat. `color` is what it
   * multiplies the colors with, and `softness` how far its edge spreads, in meters. Off by default.
   */
  bodyShadow?: boolean | { color?: Color; softness?: number };
  /** More contrast, as in films, at this exposure. `true` is 1. Off by default. */
  film?: boolean | number;
  /** Whether white light shows textures in their own colors at a brightness of π instead of 1, as in physically based renderers. */
  physicalLights?: boolean;
  /**
   * Whether see-through parts and smooth edges mix as in the usual web viewers, so that blush, lashes and soft hair
   * are exactly as strong as there. Off by default, because in linear light layers mix as real ones do.
   */
  webMixing?: boolean;
  /** Lets bright colors keep their hue instead of turning white. `film` replaces it. */
  protectHighlights?: boolean;
  /** How much the shading on faces is calmed, from 0 to 1. */
  softFace?: number;
  /** The thinnest and the thickest outline, in pixels. */
  outlinePixels?: [number, number];
  /** How dark rooms and props get where something touches them, from 0 to 1. */
  contactShadows?: number;
  /** How soft shadows on rooms and props are, in meters. */
  roomShadowSoftness?: number;
  /** How much light spreads from very bright places. 0 is none. */
  glow?: number;
  /** What is brighter than this glows. */
  glowThreshold?: number;
}

/** How the head follows the eyes. Angles are in degrees. */
export interface Follow {
  /** The head stays still while the target is within this angle. 12 by default. */
  eyesOnly?: number;
  /** How far the head turns to each side. 55 by default. */
  headTurn?: number;
  /** How far the head turns up and down. 30 by default. */
  headNod?: number;
  /** Seconds the eyes take. 0.12 by default. */
  eyeSeconds?: number;
  /** Seconds the head takes. 0.7 by default. */
  headSeconds?: number;
  /** Looks ahead when the target is further to the side than this. 110 by default. */
  giveUp?: number;
}

/** Something that happened to an animation. */
export interface AnimationEvent {
  layer: number;
  /** With "once", an animation ends when it begins to fade out. */
  kind: "looped" | "ended";
}
// #if layers

/** The picture while it is made, for drawing with WebGPU. All of it is only for this one call. */
export interface Layer {
  /** Another one than before, after the browser took the graphics card away. */
  device: GPUDevice;
  queue: GPUQueue;
  /** What was drawn so far. Load it and store it. Linear, and multiplied by the opacity. */
  color: GPUTextureView;
  /** 1 near the camera and 0 far away. Load it and store it. */
  depth: GPUTextureView;
  width: number;
  height: number;
  /** For the pipeline. */
  samples: number;
  colorFormat: GPUTextureFormat;
  depthFormat: GPUTextureFormat;
  /** From meters in the world to the picture, column by column. */
  viewProjection: Float32Array;
}

/** What a page draws itself. Avatars can be asked there, for `bonePosition` and such, but not changed. */
export interface Layers {
  /** Before the avatars, props and rooms. */
  behind?(layer: Layer): void;
  /** After everything else, and before glow and film colors. */
  front?(layer: Layer): void;
}
// #endif
// #if materials

/** Colors are "#rrggbb", or red, green and blue light, where 1 is not the limit. */
export interface MaterialSettings {
  /** Multiplies the image. */
  color?: string | Point;
  /** From 0 to 1. Only shows where the file has a transparent material. */
  opacity?: number;
  /** Light that it gives off itself. */
  emission?: string | Point;
  /** From 0 to 1. Not for toon materials, like `roughness`. */
  metallic?: number;
  roughness?: number;
  /** How strong the normal map is. 1 is as it was drawn. */
  bumps?: number;
  /** How much creases darken, from 0 to 1. */
  occlusion?: number;

  // The rest is for toon materials, and does nothing for others.

  /** The color in the shade. */
  shadeColor?: string | Point;
  /** Where the shade begins, from -1 to 1. More makes it smaller. */
  shadeShift?: number;
  /** From 0, a soft change between light and shade, to 1, a hard edge. */
  shadeHardness?: number;
  /** How evenly light from all around reaches it, from 0 to 1. */
  ambient?: number;
  /** The glow along the edges. */
  rimColor?: string | Point;
  /** How narrow it is. */
  rimPower?: number;
  rimLift?: number;
  /** How much of the light in the scene the rim takes on, from 0 to 1. */
  rimLit?: number;
  /** In meters, or as a share of the picture's height, as in the file. Needs a material with an outline. */
  outlineWidth?: number;
  outlineColor?: string | Point;
  outlineLit?: number;
  /** Multiplies the image that looks like a reflection, if there is one. */
  sphereColor?: string | Point;
  /** How fast its images turn, in radians per second. */
  turning?: number;
}
// #endif
// #if swing

/** How a bone of hair or clothes swings, in the units of VRM files. */
export interface Swing {
  /** How strongly it returns to its shape. */
  stiffness?: number;
  gravity?: number;
  /** Down by default. */
  gravityDirection?: Point;
  /** How fast it slows down, from 0 to 1. */
  drag?: number;
  /** How thick it is when it bumps into something, in meters. */
  radius?: number;
  /** How much of the swinging shows, from 0 to 1. */
  weight?: number;
}

/** How much hair and clothes feel when the avatar moves. Speeds are in meters per second, for an avatar at its normal size. */
export interface SwingMotion {
  /**
   * How much they feel of what `place` does, from 0 to 1. 1 by default. With 0.25, hair hardly
   * streams out behind an avatar that walks through a room.
   */
  travel?: number;
  /** What `place` does faster than this is not felt. `Infinity` by default. About 1.5 is good for dragging an avatar around. */
  travelSpeed?: number;
  /** If `place` moves it further than this many meters at once, nothing is felt. 1 by default. */
  jump?: number;
  /**
   * The same as `travelSpeed` for its own bones. `Infinity` by default. For animations that walk
   * by moving the hips, or that are too wild.
   */
  bodySpeed?: number;
  /** The same while one animation fades into another. 0.5 by default. */
  fadeSpeed?: number;
  /**
   * Whether bones bump into things with their whole length, and not only with their end. For long
   * bones and thin obstacles. Off by default, as avatars are made without it.
   */
  wholeBones?: boolean;
}

/**
 * Something in the world that hair and clothes bump into: a ball, a capsule between two points, or
 * a floor without end, whose `normal` points to the free side. Balls and capsules with `inside`
 * keep them in instead of out.
 */
export type Obstacle =
  | { center: Point; radius: number; inside?: boolean }
  | { from: Point; to: Point; radius: number; inside?: boolean }
  | { point: Point; normal: Point };
// #endif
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

// #if shaders

/** A number, two to four of them, or a color like "#8090ff", which is three. */
export type ShaderValue = number | string | [number, number] | Point | [number, number, number, number];

export interface ShaderOptions {
  /** What the code reads as `settings.name`: an `f32`, `vec2f`, `vec3f` or `vec4f`. `Shader.set` changes it. */
  settings?: Record<string, ShaderValue>;
  /**
   * What the code reads with `picture(number, uv)`, by its place in this list. All become as large as the
   * largest. After a graphics reset they are read again, so do not close bitmaps.
   */
  pictures?: (string | URL | ImageBitmapSource)[];
  /** Whether the pictures hold numbers, such as directions or noise, which must not be turned into light. */
  numbers?: boolean;
  /**
   * Whether the opacity that `paint` returns counts on solid materials too. These then mix with what is
   * behind them, and cast no shadow.
   */
  seeThrough?: boolean;
  /** How far `bend` moves the surface at most, in meters. 0 by default. */
  reach?: number;
}
// #endif

declare module "./oxivrm_core.js" {
  // #if shaders
  interface Shader {
    /**
     * Changes settings. Each keeps its kind: a number stays a number. Avatars that share the shader share them, so
     * make another one for other values.
     */
    set(settings: Record<string, ShaderValue>): void;
    /** Gives its memory back. Take it off all avatars before, with `setShader()`. */
    free(): void;
  }
  // #endif
  interface Viewer {
    // #if unity
    /** Loads a VRM avatar, or one in a Unity package, and shows it. The page keeps moving meanwhile. */
    // #else
    /** Loads a VRM avatar and shows it. The page keeps moving meanwhile. */
    // #endif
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
    /** What it draws with. */
    // #if webgpu
    readonly graphics: "webgpu" | "webgl";
    // #else
    readonly graphics: "webgl";
    // #endif
    readonly canvas: HTMLCanvasElement;
    /**
     * Calls `listener` when the browser took the graphics card away, and when everything is back. That also happens
     * while nothing is drawn, so what a page hides is ready when it is shown. Returns a function that stops it.
     */
    on(event: "lost" | "restored", listener: () => void): () => void;
    /** Calls `listener` when that happened too often. Nothing is drawn anymore: make a new viewer. */
    on(event: "gaveUp", listener: (error: CodedError) => void): () => void;
    /**
     * Gives all its memory back. That of the graphics card follows after the last picture was shown, and with WebGL 2 the canvas gets empty.
     * `run` stops, and what still loads fails with an "AbortError".
     */
    free(): void;
    /** Changes the light to a mood, or to one of your own, over `seconds`. */
    setLighting(light: Mood | Light, seconds?: number): void;
    // #if layers
    /**
     * Calls the page for its own drawing in every frame, behind and in front of the avatars.
     * Without `layers`, it stops.
     // #if webgl
     * Fails in browsers without WebGPU: `Viewer.graphics` tells.
     // #endif
     */
    setLayers(layers?: Layers): void;
    // #endif
    /** Changes parts of how avatars are drawn. `setPlain` starts over. */
    setStyle(style: Style): void;
    // #if shaders
    /**
     * Makes a shader for `Avatar.setShader` from WGSL. It works in all browsers, also in those with WebGL only.
     * The code has a function that returns the color of a pixel, in linear light, and its opacity:
     *
     * ```wgsl
     * fn paint(here: Here) -> vec4f { return usual() + vec4f(settings.tint * here.uv.y, 0.0); }
     * ```
     *
     * What else it can do and use is in SHADERS.md. Fails with the code "bad-shader" if it has mistakes.
     */
    createShader(code: string, options?: ShaderOptions): Promise<Shader>;
    /**
     * Compiles in the background what `avatar.setShader(shader, which)` needs. Without it, the first picture
     * with the shader does that, which can hold the page up for a moment.
     */
    prepareShader(shader: Shader, avatar: Avatar, which?: string | number): Promise<void>;
    // #endif
    /**
     * Gives metal and leather something to reflect: "studio" has soft lights, and a panorama that
     * is twice as wide as high shows all directions, as a file or as linear colors from the top left corner,
     * with three numbers for each pixel. Nothing switches it off. `turn` is in
     * radians. The brightness, 1 by default, does not follow `setLighting`. `diffuse` is how much it also lights
     * parts that don't shine: 0 by default, and as in other engines with 1. `toon` is the same for cel-shaded
     * parts, which otherwise get nothing from all this.
     */
    setReflections(
        source?: "studio" | Source | { width: number; colors: Float32Array },
        options?: { brightness?: number; turn?: number; diffuse?: number; toon?: number },
    ): Promise<void>;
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
     *
     * `afterAnimations` is called when animations have moved the avatars, and nothing else has yet.
     * There, `Avatar.boneRotation` tells what they did, and `Avatar.adjustBone` changes it.
     */
    frame(seconds: number, afterAnimations?: (seconds: number) => void): void;
    // #if share
    /** Like `frame` for viewers with `share`. Returns textures, or nothing without a graphics card. */
    frameApart(seconds: number, view: View, afterAnimations?: (seconds: number) => void): Apart | undefined;
    /**
     * The same for several cameras that see one moment, such as the eyes in a headset. Everything moves only
     * once. Each has textures of its own, in the order of `views`, and keeps them as long as there are as many views.
     */
    frameApart(seconds: number, views: View[], afterAnimations?: (seconds: number) => void): Apart[] | undefined;
    // #if touch
    /** Like `pick`, along a ray in the world. */
    pickRay(avatar: Avatar, origin: Point, direction: Point): Picked | undefined;
    // #endif
    // #endif
    /**
     * Draws the canvas in every animation frame, in the size it has on the page.
     * Returns a function that stops it. For `afterAnimations`, see `frame`.
     */
    run(
      canvas: HTMLCanvasElement,
      beforeFrame?: (seconds: number) => void,
      afterAnimations?: (seconds: number) => void,
    ): () => void;
  }

  interface Motion {
    // #if record
    /**
     * Data that an app keeps in the file of an animation, such as the times of steps or sounds.
     * Any JSON. `toVrma` saves it.
     */
    extras: any;
    // #else
    /** Data that an app keeps in the file of an animation, such as the times of steps or sounds. */
    readonly extras: any;
    // #endif
  }

  interface Avatar {
    /**
     * Data that an app keeps in the file as glTF `extras`, those of the scene or else of the file. `undefined` if
     * there is none.
     */
    readonly extras: any;
    /** Plays an animation. It replaces the one on the same layer. */
    play(motion: Motion, options?: PlayOptions): void;
    /** Which animations started over or ended in the last frame. */
    readonly events: AnimationEvent[];
    /**
     * Changes how the head follows the eyes in `lookAt` and `lookToward`. What is left out gets
     * its usual value. With `false`, only the eyes move, at once.
     */
    setFollow(follow: Follow | false): void;
    /**
     * Where all bones of the avatar are, in the order of `bones`. Each has seven numbers: its position in the world
     * in meters, like `bonePosition`, and how it is turned as a quaternion, like `worldRotation`. With `into`, they
     * go there and nothing new is made, for pages that read them in every frame.
     */
    readBones(into?: Float32Array): Float32Array;
    /**
     * How much of "blink", "mouth" or "gaze" an expression takes away while it shows, from 0 to 1, in place of what
     * the file says. With 0.3, eyes still close by 70% in a blink. "block" takes away all as soon as the expression
     * shows at all. Returns whether the avatar has that expression.
     */
    setOverride(expression: string, what: "blink" | "mouth" | "gaze", part: number | "block"): boolean;
    /** The same as it is now, at first as in the file. `undefined` if the avatar lacks the expression. */
    getOverride(expression: string, what: "blink" | "mouth" | "gaze"): number | "block" | undefined;
    // #if nodes
    /**
     * Where a node of the skeleton was in the last picture, as `[x, y, z]` in the world in meters. By its place in
     * `nodeNames`, as a VRM bone, or by its name in the file, which can repeat. `undefined` if there is none.
     */
    nodePosition(node: string | number): Float32Array | undefined;
    /**
     * How a node was turned in the last picture, as `[x, y, z, w]` in the world. This is about the axes that the file
     * gave it, which differ from avatar to avatar. For a VRM bone, `worldRotation` means the same on all of them.
     *
     * Right after loading this is not the pose of the file, because arms hang down: `nodeRestRotation` has that.
     */
    nodeRotation(node: string | number): Float32Array | undefined;
    /**
     * Where a node is in the T-pose of the file, whatever the avatar does now: of an avatar that stands at 0, 0, 0 in
     * its normal size and faces +Z.
     */
    nodeRestPosition(node: string | number): Float32Array | undefined;
    /**
     * How a node is turned in that pose. It leads from the axes of the file to those of `worldRotation`: for a VRM
     * bone, `nodeRotation` is `worldRotation` multiplied by it.
     */
    nodeRestRotation(node: string | number): Float32Array | undefined;
    // #endif
    // #if shaders
    /**
     * Draws a material with a shader of your own, or as usual again without one. `which` is the name of the
     * material or its place in `materialNames`. Without `which` it means all of them. Returns false if there is no
     * such material. The avatar still moves, casts shadows and has outlines.
     */
    setShader(shader?: Shader | null, which?: string | number): boolean;
    // #endif
    // #if materials
    /**
     * Changes a material, by its name or its place in `materialNames`, or all without `which`. A name that repeats
     * means all of them. What `settings` leaves out stays.
     * Expressions that change colors go on top. Returns false if there is no such material.
     */
    setMaterial(settings: MaterialSettings, which?: string | number): boolean;
    /** The settings of a material as they are now, with colors as numbers. */
    getMaterial(which: string | number): MaterialSettings | undefined;
    // #endif
    // #if swing
    /**
     * Changes how a part and everything below it swings, or all without `which`. That is a strand by its number,
     * which is its place in `swingingBones`, or a VRM bone, such as "head" for all hair, or else a node by its name
     * in the file. A name that repeats means all of them. Returns whether anything swings there. Use `getSwing`
     * first to change it by a factor.
     */
    setSwing(settings: Swing, which?: string | number): boolean;
    /** How a strand swings, by its number or its name in `swingingBones`. */
    getSwing(which: string | number): Required<Swing> | undefined;
    /** Changes how much hair and clothes feel when the avatar moves. What is left out stays. */
    setSwingMotion(settings: SwingMotion): void;
    /**
     * Lets hair and clothes rest on things, such as a bed, a floor or a hand that pats. These replace
     * those from before, so [] takes them away. To move one, call it again with the same order.
     * What the file has for the avatar's own body stays.
     */
    setObstacles(obstacles: Obstacle[]): void;
    /**
     * The strand of hair or clothes that ends closest to a point in the world, for `holdStrand`,
     * and how many meters away that is. With `within`, only of what `setSwing` would change with it.
     */
    nearestStrand(x: number, y: number, z: number, within?: string | number): { strand: number; bone?: string; distance: number } | undefined;
    // #endif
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
    /** Moves the mouth to a recording that `Speech` has heard. Call it every frame, with how far the player is in seconds. */
    speakAlong(speech: Speech, seconds: number): void;
    // #endif
  }
}
