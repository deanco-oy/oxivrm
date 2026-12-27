import type { Avatar, Viewer } from "./index.js";

export type Point = [x: number, y: number, z: number];

/** "full" is from head to toe, and "portrait" the head and shoulders. */
export type Part = "full" | "portrait";

export interface FrameOptions {
  /** How much the camera sees from top to bottom, in degrees. 30 by default. */
  fov?: number;
  /** What stays free on each side, as a part of the avatar's height in the picture. 0.1 by default. */
  margin?: number;
}

/**
 * Aims the camera so that an avatar fills the canvas, seen from its front. Returns where the camera is, such
 * as for `avatar.lookAt(...eye)`. Call it again when the avatar goes somewhere else or the canvas gets another shape.
 */
export function frameAvatar(viewer: Viewer, avatar: Avatar, part?: Part, options?: FrameOptions): Point;

export interface OrbitOptions {
  /** What listens to the mouse and fingers. By default the canvas of the viewer. */
  canvas?: HTMLElement;
  /**
   * Whether the wheel, two fingers and the right button move and zoom. Yes by default. Without it
   * people can still scroll a page while they are over the canvas.
   */
  zoom?: boolean;
  /** Meters between the camera and what it turns around. 0.3 and 50 by default. */
  nearest?: number;
  farthest?: number;
}

export interface Orbit {
  /** Where the camera is. */
  readonly eye: Point;
  /** Like `frameAvatar`, and people turn it from there. */
  frame(avatar: Avatar, part?: Part, options?: FrameOptions): Point;
  /** Stops listening. The camera stays where it is. */
  stop(): void;
}

/** Lets people turn the camera with the mouse or a finger, and zoom. */
export function orbit(viewer: Viewer, options?: OrbitOptions): Orbit;
