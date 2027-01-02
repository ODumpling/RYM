import { useRef } from "react";
import { clamp, empty, useFrames } from "../draw";
import { Context, Notice, type ThemeProps, Words } from "../parts";
import { describe, type Visible } from "../view";
import { recent, type Voice } from "../voice";
import { clock } from "../../sound";
import "./dots.css";

const COLUMNS = 72;
/** Next to a notice. */
const FEW_COLUMNS = 9;
const ROWS = 9;
const PITCH = 4;

/** A digit has 7 rows of 5 dots. Each row is a number in base 32. */
const DIGITS: Record<string, string> = {
  0: "eHHHHHe",
  1: "4c4444e",
  2: "eH1248V",
  3: "eH161He",
  4: "26aiV22",
  5: "VGu11He",
  6: "68GuHHe",
  7: "V124888",
  8: "eHHeHHe",
  9: "eHHf12c",
};

const ARROW = [
  "....#....",
  "....#....",
  "....#....",
  "..#.#.#..",
  "...###...",
  "....#....",
  ".........",
  ".#######.",
];

/** Where the lines of the text that it writes end, and where their words do. */
const LINE_ENDS = [70, 62, 44];
const WORD_ENDS = [12, 25, 31, 47, 58];

/** A small hardware screen. */
export function Dots({ view, mode, keys, voice, motion, act }: ThemeProps) {
  const screen = useRef<HTMLCanvasElement>(null);
  const lights = useRef(new Float32Array(COLUMNS * ROWS));
  const { state } = view;

  useFrames(motion, ({ time, ease }) => {
    const columns = state === "notice" ? FEW_COLUMNS : COLUMNS;
    const context = empty(screen.current!, columns * PITCH, ROWS * PITCH);
    const picture = show(state, voice, time, motion === "reduced");
    for (let y = 0; y < ROWS; y++) {
      for (let x = 0; x < columns; x++) {
        const i = y * COLUMNS + x;
        const light = lights.current[i];
        lights.current[i] = ease(light, picture.lit[i], picture.lit[i] > light ? 40 : 16);
        context.fillStyle = picture.colors.get(i) ?? `rgb(255 250 240 / ${0.13 + 0.87 * lights.current[i]})`;
        context.beginPath();
        context.arc(x * PITCH + 2, y * PITCH + 2, 1.1 + 0.5 * lights.current[i], 0, 2 * Math.PI);
        context.fill();
      }
    }
  });

  const isNotice = view.state === "notice";
  return (
    <div className="dots" data-notice={isNotice || undefined}>
      <canvas ref={screen} aria-hidden="true" />
      {view.state === "notice" ? (
        <Notice {...{ view, keys, act }} />
      ) : (
        <Text {...describe(view, mode)} />
      )}
    </div>
  );
}

function Text({ label, hint, words, context }: ReturnType<typeof describe>) {
  return (
    <>
      {words && <Words {...words} />}
      {(label || context.length > 0) && (
        <div className="dots-about">
          {label && <span className="mode">{label}</span>}
          {hint && <span className="dots-hint">{hint}</span>}
          <Context lines={context} />
        </div>
      )}
    </>
  );
}

const RED = "#ff5147";
const AMBER = "#ffb82e";

/** How bright each dot is, from 0 to 1, and those with a color of their own. */
class Picture {
  readonly lit = new Float32Array(COLUMNS * ROWS);
  readonly colors = new Map<number, string>();

  set(x: number, y: number, light = 1, color?: string) {
    if (x < 0 || x >= COLUMNS || y < 0 || y >= ROWS) return;
    const i = y * COLUMNS + x;
    this.lit[i] = Math.max(light, this.lit[i]);
    if (color) this.colors.set(i, color);
  }

  fill(light: (x: number, y: number) => number) {
    for (let y = 0; y < ROWS; y++) for (let x = 0; x < COLUMNS; x++) this.set(x, y, light(x, y));
  }
}

function show(state: Visible["state"], voice: Voice, time: number, isReduced: boolean) {
  const picture = new Picture();
  switch (state) {
    case "recording": {
      const start = write(picture, clock(voice.seconds ?? 0)) + 3;
      if (isReduced) meter(picture, voice, start);
      else wave(picture, voice, start);
      break;
    }
    case "transcribing":
      if (isReduced) picture.fill((_, y) => (y === 4 ? 0.5 : 0));
      else scan(picture, time);
      break;
    case "formatting":
      compose(picture, isReduced ? 1 : clamp(((time * 0.55) % 1) * 1.25), time);
      break;
    case "pasting":
      ARROW.forEach((row, y) => {
        for (let x = 0; x < row.length; x++) if (row[x] === "#") picture.set(31 + x, y);
      });
      break;
    case "notice":
      for (const y of [1, 2, 3, 4, 5, 7]) picture.set(4, y, 1, AMBER);
  }
  return picture;
}

/** Returns the column after the time. */
function write(picture: Picture, time: string) {
  let x = 0;
  for (const character of time) {
    if (character === ":") {
      picture.set(x, 3);
      picture.set(x, 5);
      x += 2;
      continue;
    }
    [...DIGITS[character]].forEach((row, y) => {
      const dots = parseInt(row, 32);
      for (let i = 0; i < 5; i++) if ((dots >> (4 - i)) & 1) picture.set(x + i, y + 1);
    });
    x += 6;
  }
  return x;
}

/** The voice comes in red at the right and moves to the left. */
function wave(picture: Picture, { levels }: Voice, start: number) {
  for (let back = 0; back < COLUMNS - start; back++) {
    const tall = Math.floor(levels[back] * 4.6);
    for (let off = -tall; off <= tall; off++) {
      picture.set(COLUMNS - 1 - back, 4 + off, 1 - back / 95, back < 3 ? RED : undefined);
    }
  }
}

/** Lights up from the left with the level. */
function meter(picture: Picture, voice: Voice, start: number) {
  const end = start + recent(voice) * (COLUMNS - start);
  for (let x = start; x < COLUMNS; x += 2) {
    for (let y = 2; y <= 6; y++) picture.set(x, y, x < end ? 1 : 0.15);
  }
}

/** A column runs over the noise. */
function scan(picture: Picture, time: number) {
  const at = ((time * 62) % 90) - 9;
  const step = Math.floor(time * 14);
  picture.fill((x, y) => {
    const behind = at - x;
    if (behind > 0 && behind < 14) return (1 - behind / 14) * (noise(x + step, y) > 0.45 ? 1 : 0.25);
    return noise(x, y + Math.floor(step / 3)) > 0.8 ? 0.5 : 0;
  });
  for (let y = 0; y < ROWS; y++) picture.set(Math.round(at), y);
}

/** Noise becomes lines of text from the left, as far as `done`. */
function compose(picture: Picture, done: number, time: number) {
  const step = Math.floor(time * 12);
  picture.fill((x, y) => {
    if (x >= done * 74) return noise(x + step, y) > 0.72 ? 0.5 : 0;
    if (y % 3 !== 1) return 0;
    const isText = x > 1 && x < LINE_ENDS[(y - 1) / 3] && !WORD_ENDS.includes(x - y);
    return isText ? 1 : 0;
  });
}

/** From 0 to 1, and always the same for the same dot. */
function noise(x: number, y: number) {
  const value = Math.sin(x * 127.1 + y * 311.7) * 43758.5453;
  return value - Math.floor(value);
}
