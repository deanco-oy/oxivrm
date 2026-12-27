// Aims the camera at an avatar, and lets the mouse or fingers move it. Pages that do not import this
// file do not download it.

const FOV = 30;

/** Where the camera looks, from which side and how far away, so that a part of an avatar fills the canvas. */
function around(viewer, avatar, part, { fov = FOV, margin = 0.1 } = {}) {
  const [x, y, z, turn, height, width] = avatar.outline(part);
  const { clientWidth, clientHeight } = viewer.canvas ?? {};
  const shape = clientWidth / clientHeight || 1;
  const seen = Math.max(height, width / shape) * (1 + margin * 2);
  // The front of the body is closer than its middle.
  const distance = seen / 2 / Math.tan((fov * Math.PI) / 360) + width / 4;
  return { x, y, z, yaw: turn, pitch: 0, distance, fov };
}

/** Puts the camera there and returns its place. */
function show(viewer, { x, y, z, yaw, pitch, distance, fov }) {
  const flat = Math.cos(pitch) * distance;
  const eye = [x + Math.sin(yaw) * flat, y + Math.sin(pitch) * distance, z + Math.cos(yaw) * flat];
  viewer.setCamera(...eye, x, y, z, fov);
  return eye;
}

export function frameAvatar(viewer, avatar, part = "full", options) {
  return show(viewer, around(viewer, avatar, part, options));
}

export function orbit(viewer, { canvas = viewer.canvas, zoom = true, nearest = 0.3, farthest = 50 } = {}) {
  let view = { x: 0, y: 0.85, z: 0, yaw: 0, pitch: 0, distance: 3.6, fov: FOV };
  let eye;
  const update = () => (eye = show(viewer, view));

  /** Moves the view by pixels on the screen. */
  const move = (right, down) => {
    const meters = (2 * view.distance * Math.tan((view.fov * Math.PI) / 360)) / canvas.clientHeight;
    const [sin, cos, tilt] = [Math.sin(view.yaw), Math.cos(view.yaw), Math.sin(view.pitch)];
    view.x += (right * cos + down * tilt * sin) * meters;
    view.y -= down * Math.cos(view.pitch) * meters;
    view.z += (down * tilt * cos - right * sin) * meters;
  };
  /** Zooms so that what is under the pointer stays there. */
  const zoomTo = (factor, clientX, clientY) => {
    const { left, top, width, height } = canvas.getBoundingClientRect();
    const distance = Math.max(nearest, Math.min(farthest, view.distance * factor));
    const share = 1 - distance / view.distance;
    move((clientX - left - width / 2) * share, (clientY - top - height / 2) * share);
    view.distance = distance;
  };

  // One finger or the left button turns, two fingers or the right button move and zoom.
  const pointers = new Map();
  const lift = (event) => pointers.delete(event.pointerId);
  const listeners = {
    pointerdown(event) {
      canvas.setPointerCapture(event.pointerId);
      pointers.set(event.pointerId, [event.clientX, event.clientY]);
    },
    pointerup: lift,
    pointercancel: lift,
    pointermove(event) {
      const before = pointers.get(event.pointerId);
      if (!before) return;
      const now = [event.clientX, event.clientY];
      const [dx, dy] = [now[0] - before[0], now[1] - before[1]];
      const other = [...pointers].find(([id]) => id !== event.pointerId)?.[1];
      pointers.set(event.pointerId, now);
      if (!zoom || (!other && !(event.buttons & 2))) {
        view.yaw -= dx * 0.008;
        view.pitch = Math.max(-1.5, Math.min(1.5, view.pitch + dy * 0.008));
      } else {
        const share = other ? 0.5 : 1;
        move(-dx * share, -dy * share);
        if (other) {
          const apart = (point) => Math.hypot(point[0] - other[0], point[1] - other[1]) || 1;
          zoomTo(apart(before) / apart(now), (now[0] + other[0]) / 2, (now[1] + other[1]) / 2);
        }
      }
      update();
    },
  };
  if (zoom) {
    listeners.contextmenu = (event) => event.preventDefault();
    listeners.wheel = (event) => {
      event.preventDefault();
      // Some mice count lines and not pixels.
      zoomTo(1.0015 ** (event.deltaY * (event.deltaMode ? 30 : 1)), event.clientX, event.clientY);
      update();
    };
  }
  for (const [name, listener] of Object.entries(listeners)) canvas.addEventListener(name, listener, { passive: false });
  // Otherwise fingers scroll the page. Without zooming, they still can, up and down.
  const { touchAction } = canvas.style;
  canvas.style.touchAction = zoom ? "none" : "pan-y";

  update();
  return {
    get eye() {
      return eye;
    },
    frame(avatar, part = "full", options) {
      view = around(viewer, avatar, part, options);
      return update();
    },
    stop() {
      for (const [name, listener] of Object.entries(listeners)) canvas.removeEventListener(name, listener);
      canvas.style.touchAction = touchAction;
    },
  };
}
