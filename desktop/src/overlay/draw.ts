import { useLayoutEffect, useRef, useSyncExternalStore } from "react";

/** With Reduce Motion, nothing moves, and a level only lights something up. A still is drawn once. */
export type Motion = "full" | "reduced" | "still";

export type Frame = {
  /** The seconds since the last frame. */
  passed: number;
  /** The seconds since the first one. */
  time: number;
  /** Brings a value closer to another one. The rate is how often it gets there in a second, about. */
  ease(from: number, to: number, rate: number): number;
};

/**
 * Calls `draw` with every change, before the page reports its size, and then for every frame on the
 * screen.
 */
export function useFrames(motion: Motion, draw: (frame: Frame) => void) {
  const latest = useRef(draw);
  const time = useRef(0);
  const isDrawn = useRef(false);

  useLayoutEffect(() => {
    latest.current = draw;
    draw(frame(0, time.current, motion !== "full" || !isDrawn.current));
    isDrawn.current = true;
  });

  // Not `useEffect`, which would end it after the canvas is gone.
  useLayoutEffect(() => {
    if (motion === "still") return;
    let last = performance.now();
    let request = requestAnimationFrame(function next(now) {
      // After a pause, it goes on where it was.
      const passed = Math.min(Math.max(now - last, 0) / 1000, 0.05);
      last = now;
      time.current += passed;
      latest.current(frame(passed, time.current, motion === "reduced"));
      request = requestAnimationFrame(next);
    });
    return () => cancelAnimationFrame(request);
  }, [motion]);
}

const frame = (passed: number, time: number, isSettled: boolean): Frame => ({
  passed,
  time,
  ease: (from, to, rate) => (isSettled ? to : to - (to - from) * Math.exp(-passed * rate)),
});

/** Empties the canvas and returns its context, which takes CSS pixels at any `scale`. */
export function empty(
  canvas: HTMLCanvasElement,
  width: number,
  height: number,
  scale = devicePixelRatio,
) {
  const [across, down] = [Math.round(width * scale), Math.round(height * scale)];
  if (canvas.width !== across) canvas.width = across;
  if (canvas.height !== down) canvas.height = down;
  const context = canvas.getContext("2d")!;
  context.setTransform(scale, 0, 0, scale, 0, 0);
  context.clearRect(0, 0, width, height);
  return context;
}

export const clamp = (value: number) => Math.min(1, Math.max(0, value));

export function useMedia(query: string) {
  return useSyncExternalStore(
    (changed) => {
      const media = matchMedia(query);
      media.addEventListener("change", changed);
      return () => media.removeEventListener("change", changed);
    },
    () => matchMedia(query).matches,
  );
}
