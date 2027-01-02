import { useRef } from "react";
import { empty, useFrames } from "../draw";
import { Clock, Context, Frame, Notice, type ThemeProps, Words } from "../parts";
import { describe } from "../view";
import { recent } from "../voice";
import "./cove.css";

const WIDTH = 31;
const HEIGHT = 24;
const BARS = 7;
const GREEN = "#b6f5c9";

/** A small control with the level, and a caption above it. */
export function Cove({ view, mode, keys, voice, motion, act }: ThemeProps) {
  const sign = useRef<HTMLCanvasElement>(null);
  const level = useRef(0);
  const { state } = view;

  useFrames(motion, ({ time, ease }) => {
    if (!sign.current) return;
    const context = empty(sign.current, WIDTH, HEIGHT);
    const isReduced = motion === "reduced";
    context.strokeStyle = GREEN;
    context.lineWidth = 2.5;
    context.lineCap = context.lineJoin = "round";
    if (state === "recording") {
      level.current = ease(level.current, isReduced ? 0.5 : voice.levels[0], 12);
      const lit = recent(voice) * BARS;
      for (let i = 0; i < BARS; i++) {
        const sway = isReduced ? 0.7 : 0.68 + 0.32 * Math.cos(i * 2.3 - time * 8);
        const tall = 1 + (1 - Math.abs(i - 3) / 4) * (3 + 10 * level.current) * sway;
        context.globalAlpha = !isReduced || i < lit ? 1 : 0.3;
        stroke(context, [2 + 4.5 * i, HEIGHT / 2 - tall], [2 + 4.5 * i, HEIGHT / 2 + tall]);
      }
    } else if (state === "pasting") {
      context.lineWidth = 2.2;
      stroke(context, [8.5, 12], [13.5, 17], [22.5, 7]);
    } else {
      for (let i = 0; i < 3; i++) {
        context.globalAlpha = isReduced ? 0.8 : 0.6 + 0.38 * Math.cos(time * 5 - i * 1.3);
        stroke(context, [6 + 9 * i, HEIGHT / 2], [9 + 9 * i, HEIGHT / 2]);
      }
    }
  });

  if (view.state === "notice") {
    return (
      <Frame className="cove">
        <Notice {...{ view, keys, act }} />
      </Frame>
    );
  }
  const { label, words, context } = describe(view, mode);
  // A new key fades the content in.
  const key = [state, words && "words", context.length].join();
  return (
    <Frame className="cove">
      <div className="cove-content" key={key} data-recording={state === "recording" || undefined}>
        {words && (
          <div className="cove-caption">
            <Words {...words} />
          </div>
        )}
        <div className="cove-control">
          <canvas ref={sign} />
          {label && <span className="mode">{label}</span>}
          <Context lines={context} />
          {state === "recording" && (
            <span className="cove-side">
              <Clock voice={voice} />
            </span>
          )}
          {state === "formatting" && (
            <span className="cove-side">
              <kbd>Esc</kbd> to cancel
            </span>
          )}
        </div>
      </div>
    </Frame>
  );
}

function stroke(context: CanvasRenderingContext2D, ...points: [number, number][]) {
  context.beginPath();
  for (const point of points) context.lineTo(...point);
  context.stroke();
}
