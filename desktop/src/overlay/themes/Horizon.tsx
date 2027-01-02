import { useRef } from "react";
import type { Colors, HorizonLook } from "../../look";
import { clamp, empty, useFrames, useMedia } from "../draw";
import { Clock, Context, Notice, type ThemeProps, Words } from "../parts";
import { describe, type Visible } from "../view";
import { recent, type Voice } from "../voice";
import "./horizon.css";

/** How high the glow and the line can get, with the blur and the area behind the ear. */
const GLOW_HEIGHT = 150;
const LINE_HEIGHT = 104;
/** Of the curve, from one edge to the other. */
const PIECES = 160;
/** The blur takes away what a full resolution would add, and costs much less on a small glow. */
const GLOW_SCALE = 0.25;
const REST = 0.07;

/** The strokes of the ear in assets/icon.svg. */
const EAR = [
  "M156 236C152 176 198 136 256 136C318 136 360 178 360 230C360 282 318 298 296 326C280 346 266 358 240 364",
  "M214 270C228 250 212 222 238 204C264 188 300 204 296 238C292 266 256 268 246 300",
];

/** The screen glows from its lower edge, and the voice travels outward along it. */
export function Horizon({ view, mode, keys, voice, look, motion, act }: ThemeProps) {
  const isDark = useMedia("(prefers-color-scheme: dark)");
  const glow = useRef<HTMLCanvasElement>(null);
  const line = useRef<HTMLCanvasElement>(null);
  const ear = useRef<SVGSVGElement>(null);
  const curve = useRef<number[]>(Array(PIECES + 1).fill(0));
  const inner = useRef(0);
  const outer = useRef(0);
  const { state } = view;

  useFrames(motion, ({ time, ease }) => {
    const isReduced = motion === "reduced";
    const { levels } = voice;
    const isRecording = state === "recording";
    curve.current = curve.current.map((height, i) => {
      const x = (i / PIECES) * 2 - 1;
      return ease(height, isReduced ? still(state, x) : target(state, x, levels, time), 16);
    });
    outer.current = ease(outer.current, isRecording ? levels[0] : 0, 18);
    inner.current = ease(inner.current, isRecording ? levels[3] : 0, 18);
    const level = isReduced ? 0 : outer.current;
    const light = isReduced && isRecording ? 0.3 + 0.7 * recent(voice) : 1;

    const heights = smooth(curve.current);
    const colors = paint(look, isDark);
    const width = line.current!.clientWidth;
    drawGlow(glow.current!, width, heights, colors.glow, light);
    drawLine(line.current!, width, heights, colors, level);
    if (ear.current) {
      const strokes = isReduced
        ? stillEar(state, voice)
        : movingEar(state, time, outer.current, inner.current);
      drawEar(ear.current, strokes, 1 + 0.1 * level);
    }
  });

  return (
    <div className="horizon" data-bare={!look.ear || undefined}>
      <canvas className="horizon-glow" ref={glow} aria-hidden="true" />
      <canvas className="horizon-line" ref={line} aria-hidden="true" />
      {look.ear && (
        <svg className="horizon-ear" ref={ear} viewBox="130 118 252 264" aria-hidden="true">
          {EAR.map((path) => (
            <path key={path} d={path} opacity="0.28" />
          ))}
          {EAR.map((path) => (
            <path key={path} className="horizon-lit" d={path} pathLength="1" />
          ))}
        </svg>
      )}
      <div className="horizon-caption">
        {view.state === "notice" ? (
          <Notice {...{ view, keys, act }} />
        ) : (
          <Caption {...describe(view, mode)} voice={view.state === "recording" ? voice : undefined} />
        )}
      </div>
    </div>
  );
}

function Caption(props: ReturnType<typeof describe> & { voice?: Voice }) {
  const { label, hint, words, context, voice } = props;
  return (
    <>
      {words && <Words {...words} />}
      <div className="horizon-about">
        {label && <span className="mode">{label}</span>}
        {voice && <Clock voice={voice} />}
        {hint && <span>{hint}</span>}
        <Context lines={context} />
      </div>
    </>
  );
}

type State = Visible["state"];

const bump = (x: number, center: number, width: number) =>
  Math.exp(-((x - center) ** 2) / (2 * width * width));

/** How high the curve goes at `x`, from -1 at the left edge to 1 at the right one. */
function target(state: State, x: number, levels: readonly number[], time: number) {
  const far = Math.abs(x);
  switch (state) {
    case "recording": {
      const at = far * 34;
      const before = Math.floor(at);
      const level = levels[before] + (levels[before + 1] - levels[before]) * (at - before);
      return REST + level * (1 - far) ** 0.9;
    }
    case "transcribing":
      return 0.06 + 0.5 * bump(far, (time * 0.75) % 1.15, 0.1);
    case "formatting":
      return 0.06 + 0.42 * bump(far, 0.14 + 0.5 * Math.abs(Math.cos(time * 2.2)), 0.09);
    case "pasting":
      return 0.9 * bump(x, 0, 0.16);
    case "notice":
      return REST;
  }
}

/** The same without motion. The level only lights up what is there. */
function still(state: State, x: number) {
  if (state === "recording") return REST + 0.35 * (1 - Math.abs(x));
  return state === "notice" ? REST : REST + 0.3 * bump(x, 0, 0.3);
}

const smooth = (heights: number[]) =>
  heights.map((_, i) => {
    let sum = 0;
    for (let off = -4; off <= 4; off++) {
      sum += (5 - Math.abs(off)) * heights[Math.min(PIECES, Math.max(0, i + off))];
    }
    return sum / 25;
  });

/** From the middle out: how far, up to 0.5, and the color there. */
type Stops = [number, string][];

type Paint = { glow: Stops; line: Stops; behindEar?: string };

/** Without colors of the user. On a dark screen, the middle is bright unless it has to carry the ear. */
function ink(isDark: boolean, ear: boolean) {
  if (!isDark) {
    const glow: Stops = [
      [0, "#15151c"],
      [0.09, "#3a3a43"],
      [0.2, "#74747e"],
      [0.35, "#a9a9b1"],
      [0.5, "#b5b5bd00"],
    ];
    return { glow, line: ["#15151c", "#6a6a74", "#a5a5ad"], behindEar: "#15151c" };
  }
  const glow: Stops = [
    [0, ear ? "#08080b" : "#c9c9d0"],
    [0.1, ear ? "#2c2c33" : "#a5a5ad"],
    [0.24, "#85858e"],
    [0.38, "#6c6c75"],
    [0.5, "#6c6c7500"],
  ];
  return { glow, line: ["#ffffff", "#a9a9b1", "#777777"], behindEar: "#0b0b10" };
}

function chosen({ middle, edges }: Colors) {
  const glow: Stops = [
    [0, middle],
    [0.16, middle],
    [0.34, edges],
    [0.5, `${edges}00`],
  ];
  return { glow, line: [middle, middle, edges], behindEar: behindWhite(middle) };
}

function paint({ colors, ear }: HorizonLook, isDark: boolean): Paint {
  const { glow, line, behindEar } = colors ? chosen(colors) : ink(isDark, ear);
  const [near, middle, far] = line;
  return {
    glow,
    line: [
      [0, near],
      [0.1, near],
      [0.3, middle],
      [0.5, `${far}00`],
    ],
    behindEar: ear ? behindEar : undefined,
  };
}

/** The color, or as much darker as the white ear needs for a contrast of 7:1. */
function behindWhite(color: string) {
  let channels = [1, 3, 5].map((at) => parseInt(color.slice(at, at + 2), 16));
  while (contrastToWhite(channels) < 7) channels = channels.map((channel) => Math.floor(channel * 0.94));
  return `#${channels.map((channel) => channel.toString(16).padStart(2, "0")).join("")}`;
}

function contrastToWhite(channels: number[]) {
  const [red, green, blue] = channels.map((channel) => {
    const part = channel / 255;
    return part <= 0.04045 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4;
  });
  return 1.05 / (0.2126 * red + 0.7152 * green + 0.0722 * blue + 0.05);
}

function gradient(context: CanvasRenderingContext2D, width: number, stops: Stops) {
  const across = context.createLinearGradient(0, 0, width, 0);
  for (const [out, color] of stops) {
    across.addColorStop(0.5 - out, color);
    across.addColorStop(0.5 + out, color);
  }
  return across;
}

/** Curves from piece to piece, because a wide screen would show the corners. */
function trace(
  context: CanvasRenderingContext2D,
  heights: number[],
  width: number,
  bottom: number,
  height: number,
) {
  const at = (i: number) => [(i / PIECES) * width, bottom - heights[i] * height] as const;
  context.beginPath();
  context.moveTo(...at(0));
  for (let i = 1; i < PIECES; i++) {
    const [x, y] = at(i);
    const [nextX, nextY] = at(i + 1);
    context.quadraticCurveTo(x, y, (x + nextX) / 2, (y + nextY) / 2);
  }
  context.lineTo(...at(PIECES));
}

function drawGlow(
  canvas: HTMLCanvasElement,
  width: number,
  heights: number[],
  stops: Stops,
  light: number,
) {
  const context = empty(canvas, width, GLOW_HEIGHT, GLOW_SCALE);
  trace(context, heights, width, GLOW_HEIGHT - 4, 84);
  context.lineTo(width, GLOW_HEIGHT);
  context.lineTo(0, GLOW_HEIGHT);
  context.globalAlpha = light;
  context.fillStyle = gradient(context, width, stops);
  context.fill();
}

function drawLine(
  canvas: HTMLCanvasElement,
  width: number,
  heights: number[],
  { line, behindEar }: Paint,
  level: number,
) {
  const context = empty(canvas, width, LINE_HEIGHT);
  let stops = line;
  if (behindEar) {
    const radius = 58 + level * 12;
    const [x, y] = [width / 2, LINE_HEIGHT - 28];
    const area = context.createRadialGradient(x, y, 0, x, y, radius);
    for (const [at, alpha] of EAR_AREA) area.addColorStop(at, behindEar + hex(alpha));
    context.fillStyle = area;
    context.fillRect(x - radius, y - radius, 2 * radius, 2 * radius);
    // The line begins beside the ear.
    const gap = Math.min(0.2, 34 / width);
    const [[, near], , ...rest] = line;
    stops = [[0, `${near}00`], [gap, `${near}00`], [gap + 0.05, near], ...rest];
  }
  trace(context, heights, width, LINE_HEIGHT - 2, 62);
  context.lineWidth = 2.2;
  context.lineJoin = "round";
  context.strokeStyle = gradient(context, width, stops);
  context.stroke();
}

/** How opaque the area behind the ear is, from its center to its edge. */
const EAR_AREA = [
  [0, 1],
  [0.36, 0.97],
  [0.5, 0.8],
  [0.64, 0.48],
  [0.8, 0.17],
  [1, 0],
];

const hex = (alpha: number) =>
  Math.round(alpha * 255)
    .toString(16)
    .padStart(2, "0");

/** The white part of a line of the ear, from 0 to 1 along it. */
type Stroke = { from: number; length: number; opacity?: number };

const WHOLE: Stroke = { from: 0, length: 1 };
const NONE: Stroke = { from: 0, length: 0 };

function movingEar(state: State, time: number, outer: number, inner: number): Stroke[] {
  switch (state) {
    case "recording":
      return [
        { from: 0, length: 0.03 + outer * 0.97 },
        { from: 0, length: inner },
      ];
    case "transcribing": {
      const at = (time % 1) * 1.9;
      return [
        { from: at - 0.35, length: 0.35 },
        { from: at - 0.9, length: 0.5 },
      ];
    }
    case "formatting": {
      const at = (time * 0.8) % 1;
      const opacity = clamp((1 - at) * 6);
      return [
        { from: 0, length: at * 1.5, opacity },
        { from: 0, length: at * 1.5 - 0.5, opacity },
      ];
    }
    case "pasting":
      return [WHOLE, WHOLE];
    case "notice":
      return [NONE, NONE];
  }
}

function stillEar(state: State, voice: Voice): Stroke[] {
  if (state === "notice") return [NONE, NONE];
  const stroke = state === "recording" ? { ...WHOLE, opacity: recent(voice) } : WHOLE;
  return [stroke, stroke];
}

function drawEar(ear: SVGSVGElement, strokes: Stroke[], scale: number) {
  ear.style.scale = String(scale);
  ear.querySelectorAll<SVGPathElement>(".horizon-lit").forEach((path, i) => {
    const { from, length, opacity = 1 } = strokes[i];
    const start = clamp(from);
    const part = clamp(from + length) - start;
    // A round end is visible even without a length.
    path.style.opacity = String(part > 0.004 ? opacity : 0);
    path.setAttribute("stroke-dasharray", `${part} 3`);
    path.setAttribute("stroke-dashoffset", String(-start));
  });
}
