// <vrm-avatar src="avatar.vrm">, for pages that want an avatar and no code. Pages that do not import this
// file do not download it.
import { createViewer, loadMotion } from "./index.js";
import { frameAvatar, orbit } from "./camera.js";

// Servers that prepare pages know no elements.
const Base = globalThis.HTMLElement ?? class {};

class VrmAvatar extends Base {
  static observedAttributes = ["src", "motion", "frame", "orbit", "lighting", "background", "alive"];

  viewer;
  avatar;
  /** Ends the loading of a file that is no longer wanted. */
  #loading = {};
  #canvas;
  #orbit;
  #stop;
  #watchers = [];

  connectedCallback() {
    // Moving the element inside the page takes it out and puts it back.
    if (this.#canvas) return;
    if (!this.shadowRoot) this.attachShadow({ mode: "open" });
    const styles = ":host { display: block; aspect-ratio: 3 / 4 } canvas { display: block; width: 100%; height: 100% }";
    this.shadowRoot.innerHTML = `<style>${styles}</style><canvas></canvas>`;
    const canvas = (this.#canvas = this.shadowRoot.querySelector("canvas"));
    this.#start(canvas).catch((error) => this.#canvas === canvas && this.#fail(error));
  }

  async #start(canvas) {
    const quality = this.getAttribute("quality") ?? undefined;
    const viewer = await createViewer(canvas, { quality });
    if (this.#canvas !== canvas) return viewer.free();
    this.viewer = viewer;
    viewer.on("gaveUp", (error) => this.#fail(error));
    for (const name of VrmAvatar.observedAttributes) if (this.hasAttribute(name)) this.#apply(name);
    // Nothing is drawn while the element is scrolled away.
    const seen = new IntersectionObserver((entries) => {
      this.#stop?.();
      this.#stop = entries.at(-1).isIntersecting ? viewer.run(canvas) : undefined;
    });
    seen.observe(canvas);
    const sized = new ResizeObserver(() => this.#aim());
    sized.observe(canvas);
    this.#watchers = [seen, sized];
  }

  disconnectedCallback() {
    queueMicrotask(() => {
      if (this.isConnected || !this.#canvas) return;
      for (const loading of Object.values(this.#loading)) loading.abort();
      for (const watcher of this.#watchers) watcher.disconnect();
      this.#stop?.();
      this.#orbit?.stop();
      this.avatar?.free();
      this.viewer?.free();
      this.#loading = {};
      this.#watchers = [];
      this.#canvas = this.#stop = this.#orbit = this.avatar = this.viewer = undefined;
    });
  }

  attributeChangedCallback(name, before, now) {
    if (this.viewer && before !== now) this.#apply(name);
  }

  #apply(name) {
    const { viewer } = this;
    const value = this.getAttribute(name);
    try {
      if (name === "src") this.#load(value);
      else if (name === "motion") this.#play(value);
      else if (name === "lighting") viewer.setLighting(value ?? "studio", this.avatar ? 0.5 : 0);
      else if (name === "background") viewer.setBackground(...(value?.trim().split(/\s+/) ?? []));
      else if (name === "alive") this.avatar?.setAlive(value !== "off");
      else {
        if (name === "orbit") {
          this.#orbit?.stop();
          this.#orbit = value === null ? undefined : orbit(viewer, { zoom: value !== "turn" });
        }
        this.#aim();
      }
    } catch (error) {
      this.#fail(error);
    }
  }

  #aim() {
    if (!this.avatar) return;
    const part = this.getAttribute("frame") ?? "full";
    if (this.#orbit) this.#orbit.frame(this.avatar, part);
    else frameAvatar(this.viewer, this.avatar, part);
  }

  /** Loads a file with `work`, unless another one is wanted meanwhile. */
  async #replace(kind, work, use) {
    this.#loading[kind]?.abort();
    const { signal } = (this.#loading[kind] = new AbortController());
    try {
      const loaded = await work(signal);
      if (signal.aborted) loaded?.free();
      else use(loaded);
    } catch (error) {
      if (!signal.aborted) this.#fail(error);
    }
  }

  #load(source) {
    const { viewer } = this;
    const progress = (share) => this.#tell("progress", share);
    const use = (avatar) => {
      if (this.avatar) {
        viewer.remove(this.avatar);
        this.avatar.free();
      }
      this.avatar = avatar;
      if (!avatar) return;
      this.#apply("alive");
      this.#aim();
      this.#apply("motion");
      this.#tell("load", avatar);
    };
    const work = (signal) => source && viewer.load(new URL(source, document.baseURI), { signal, progress });
    this.#replace("avatar", work, use);
  }

  #play(source) {
    if (!this.avatar) return;
    const use = (motion) => {
      if (motion) this.avatar.play(motion);
      else this.avatar.stop();
      motion?.free();
    };
    this.#replace("motion", () => source && loadMotion(new URL(source, document.baseURI)), use);
  }

  #tell(name, detail) {
    this.dispatchEvent(new CustomEvent(name, { detail }));
  }

  #fail(error) {
    console.error("vrm-avatar:", error);
    this.#tell("error", error);
  }
}

if (globalThis.customElements && !customElements.get("vrm-avatar")) customElements.define("vrm-avatar", VrmAvatar);

export { VrmAvatar };
