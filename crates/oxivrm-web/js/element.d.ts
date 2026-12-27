import type { Avatar, CodedError, Viewer } from "./index.js";

/**
 * The element `<vrm-avatar>`, which importing this file makes known. Its attributes can change at any time,
 * except `quality`:
 *
 * - `src`: the address of the avatar.
 * - `motion`: the address of an animation, which repeats.
 * - `frame`: "full", which it does by itself, or "portrait".
 * - `orbit`: lets people turn and zoom. With `orbit="turn"` they only turn, and can scroll the page over it.
 * - `lighting`: a mood, such as "sunset".
 * - `background`: one color, or two from top to bottom. Without it the page shows through.
 * - `alive="off"`: no breathing and blinking.
 * - `quality`: "low", "medium" or "high".
 *
 * It draws only while it is on the screen, and gives its memory back when it leaves the page.
 */
export class VrmAvatar extends HTMLElement {
  /** For everything else. Missing until it is ready, which the event "load" tells. */
  readonly viewer?: Viewer;
  readonly avatar?: Avatar;

  addEventListener<K extends keyof VrmAvatarEvents>(
    type: K,
    listener: (this: VrmAvatar, event: VrmAvatarEvents[K]) => void,
    options?: boolean | AddEventListenerOptions,
  ): void;
  addEventListener(type: string, listener: EventListenerOrEventListenerObject, options?: boolean | AddEventListenerOptions): void;
}

export interface VrmAvatarEvents extends Omit<HTMLElementEventMap, "load" | "error" | "progress"> {
  /** An avatar has appeared. */
  load: CustomEvent<Avatar>;
  /** A file cannot be loaded, or nothing can be drawn. For the page to say so. */
  error: CustomEvent<CodedError>;
  /** The share of the avatar's file that was read, from 0 to 1. */
  progress: CustomEvent<number>;
}

declare global {
  interface HTMLElementTagNameMap {
    "vrm-avatar": VrmAvatar;
  }
}
