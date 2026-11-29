// Swipe-to-scroll for the terminal on touch screens. xterm.js 6 scrolls only on wheel
// events, so a finger dragged over it on a phone does nothing. This turns a vertical
// swipe into wheel events on the touched element, which xterm handles as it does a
// trackpad: the scrollback moves, or a full-screen program that asked for the mouse
// gets wheel input. A flick keeps gliding for a moment and slows down.
// Taps are left alone, so tapping still focuses the terminal and opens the keyboard.

/** Finger travel (px) before a touch counts as a scroll rather than a tap. */
export const SLOP = 6;
/** Per-frame velocity kept while gliding after a flick (at 60 fps). */
export const FRICTION = 0.94;
/** Glide stops below this speed (px per ms). */
export const MIN_SPEED = 0.02;

/** Velocity (px/ms) from recent samples, newest last, using the last ~100 ms. */
export function flickVelocity(samples: { y: number; t: number }[]): number {
  if (samples.length < 2) return 0;
  const last = samples[samples.length - 1];
  let first = samples[0];
  for (const s of samples) {
    if (last.t - s.t <= 100) {
      first = s;
      break;
    }
  }
  const dt = last.t - first.t;
  return dt > 0 ? (last.y - first.y) / dt : 0;
}

/** Attach swipe scrolling to `host`. Returns a function that removes it. */
export function touchScroll(host: HTMLElement): () => void {
  let id: number | null = null;
  let startX = 0;
  let startY = 0;
  let lastY = 0;
  let scrolling = false;
  let target: EventTarget | null = null;
  let samples: { y: number; t: number }[] = [];
  let raf = 0;

  const wheel = (to: EventTarget | null, dy: number) => {
    if (!to || !dy) return;
    // A finger moving up scrolls the content down, as a wheel turned toward you does.
    to.dispatchEvent(
      new WheelEvent("wheel", { deltaY: -dy, deltaMode: WheelEvent.DOM_DELTA_PIXEL, bubbles: true, cancelable: true }),
    );
  };

  const stopGlide = () => {
    if (raf) cancelAnimationFrame(raf);
    raf = 0;
  };

  const glide = (to: EventTarget | null, v: number) => {
    let prev = performance.now();
    const step = (now: number) => {
      const dt = Math.min(now - prev, 50);
      prev = now;
      v *= Math.pow(FRICTION, dt / 16.7);
      if (Math.abs(v) < MIN_SPEED) {
        raf = 0;
        return;
      }
      wheel(to, v * dt);
      raf = requestAnimationFrame(step);
    };
    raf = requestAnimationFrame(step);
  };

  const onStart = (e: TouchEvent) => {
    stopGlide();
    if (e.touches.length !== 1) {
      id = null;
      return;
    }
    const t = e.touches[0];
    id = t.identifier;
    startX = t.clientX;
    startY = lastY = t.clientY;
    scrolling = false;
    target = e.target;
    samples = [{ y: t.clientY, t: e.timeStamp }];
  };

  const onMove = (e: TouchEvent) => {
    if (id === null) return;
    const t = [...e.changedTouches].find((x) => x.identifier === id);
    if (!t) return;
    if (!scrolling) {
      const dx = Math.abs(t.clientX - startX);
      const dy = Math.abs(t.clientY - startY);
      if (dy < SLOP || dy < dx) {
        // Mostly sideways, or not far yet: leave it to the browser.
        if (dx >= SLOP) id = null;
        return;
      }
      scrolling = true;
      lastY = t.clientY;
    }
    e.preventDefault();
    wheel(target, t.clientY - lastY);
    lastY = t.clientY;
    samples.push({ y: t.clientY, t: e.timeStamp });
    if (samples.length > 20) samples.shift();
  };

  const onEnd = (e: TouchEvent) => {
    if (id === null || ![...e.changedTouches].some((x) => x.identifier === id)) return;
    id = null;
    if (!scrolling) return;
    scrolling = false;
    // A scroll that ended on this touch is not a tap.
    if (e.cancelable) e.preventDefault();
    const v = flickVelocity(samples);
    if (Math.abs(v) >= MIN_SPEED * 5) glide(target, v);
  };

  const onCancel = () => {
    id = null;
    scrolling = false;
  };

  host.addEventListener("touchstart", onStart, { passive: true });
  host.addEventListener("touchmove", onMove, { passive: false });
  host.addEventListener("touchend", onEnd, { passive: false });
  host.addEventListener("touchcancel", onCancel, { passive: true });
  return () => {
    stopGlide();
    host.removeEventListener("touchstart", onStart);
    host.removeEventListener("touchmove", onMove);
    host.removeEventListener("touchend", onEnd);
    host.removeEventListener("touchcancel", onCancel);
  };
}
