import { useEffect, useRef, useState } from "react";
import { clamp, empty, useFrames } from "../draw";
import { Context, Frame, Notice, type ThemeProps, Words } from "../parts";
import { describe } from "../view";
import { recent, useClock, type Voice } from "../voice";
import "./chronograph.css";

const SIZE = 54;
/** Around the rim. Each is a tenth of a second, so one lap takes six seconds. */
const MARKS = 60;
/** How long the mode shows when nothing else is next to the dial. */
const INTRO_MS = 1500;
const WHITE = "#f7f7f5";
const YELLOW = "#ffd028";

/** A dial. The voice stays on its rim where the hand went by. */
export function Chronograph({ view, mode, keys, voice, motion, act }: ThemeProps) {
  const dial = useRef<HTMLCanvasElement>(null);
  const hand = useRef(0);
  const level = useRef(0);
  /** What the hand wrote, and how long and how bright each mark is now. */
  const written = useRef<number[] | null>(null);
  const lengths = useRef<number[]>(Array(MARKS).fill(0));
  const lights = useRef<number[]>(Array(MARKS).fill(0.3));
  const isHandShown = useRef(1);
  const isSignShown = useRef(0);
  const isIntro = useIntro(motion !== "still");
  const { state } = view;

  useFrames(motion, ({ passed, ease }) => {
    const isRecording = state === "recording";
    const isOver = state === "pasting" || state === "notice";
    const isReduced = motion === "reduced";
    level.current = ease(level.current, isRecording ? voice.levels[0] : 0, 18);
    if (isRecording) hand.current = (voice.seconds ?? 0) * 10;
    else if (!isOver) hand.current += passed * (state === "formatting" ? 30 : 20);
    const at = Math.floor(hand.current) % MARKS;
    const marks = (written.current ??= rim(voice, at));
    if (isRecording) marks[at] = Math.max(level.current, marks[at] * 0.9);

    const context = empty(dial.current!, SIZE, SIZE);
    context.translate(SIZE / 2, SIZE / 2);
    for (let i = 0; i < MARKS; i++) {
      const age = (((hand.current - i) % MARKS) + MARKS) % MARKS;
      let length = 0;
      let light = i % 5 === 0 ? 0.5 : 0.3;
      if (isReduced) {
        if (isRecording && i < recent(voice) * MARKS) light = 1;
      } else if (state === "recording") {
        // The oldest marks shrink just before the hand comes back.
        length = marks[i] * Math.min(1, (MARKS - age) / 5);
        if (hand.current >= i) light = Math.max(light, (1 - (0.62 * age) / MARKS) * (0.35 + 1.2 * marks[i]));
      } else if (state === "transcribing") {
        length = marks[i];
        light = Math.max(0.3, 1 - age / 22);
      } else if (state === "formatting") {
        length = i % 5 === 0 ? 0.3 : 0;
        light = Math.max(light, 1 - age / 30);
      } else if (state === "pasting") {
        length = 0.12;
        light = 1;
      }
      lengths.current[i] = ease(lengths.current[i], length, isRecording ? 40 : 9);
      lights.current[i] = ease(lights.current[i], clamp(light), 24);
      context.globalAlpha = lights.current[i];
      context.strokeStyle = WHITE;
      context.lineWidth = 0.9;
      ray(context, i, 24, 21.4 - 5 * lengths.current[i]);
    }

    isHandShown.current = ease(isHandShown.current, isOver || isReduced ? 0 : 1, 18);
    context.globalAlpha = isHandShown.current;
    context.strokeStyle = YELLOW;
    context.lineWidth = 1.6;
    ray(context, hand.current, 25, 15.5);

    isSignShown.current = ease(isSignShown.current, isOver ? 1 : 0, 18);
    context.globalAlpha = isSignShown.current;
    context.lineWidth = 1.8;
    context.lineCap = context.lineJoin = "round";
    context.beginPath();
    if (state === "notice") {
      for (const [from, to] of [
        [-6.5, 1.5],
        [6, 6.1],
      ]) {
        context.moveTo(0, from);
        context.lineTo(0, to);
      }
    } else {
      context.strokeStyle = WHITE;
      context.moveTo(-5, 0.5);
      context.lineTo(-1.5, 4);
      context.lineTo(5.5, -4);
    }
    context.stroke();
  });

  return (
    <Frame className="chronograph">
      <div className="chronograph-dial" aria-hidden="true">
        <canvas ref={dial} />
        {state !== "pasting" && state !== "notice" && (
          <Digits voice={voice} isRecording={state === "recording"} />
        )}
      </div>
      {view.state === "notice" ? (
        <Notice {...{ view, keys, act }} />
      ) : (
        <Text {...describe(view, mode)} isBrief={state === "recording" && !isIntro} />
      )}
    </Frame>
  );
}

/** With `isBrief`, a mode on its own does not show. The dial is enough. */
function Text(props: ReturnType<typeof describe> & { isBrief: boolean }) {
  const { label, hint, words, context, isBrief } = props;
  if (!words && context.length === 0 && (isBrief || !label)) return null;
  return (
    // A new key fades the text in.
    <div className="chronograph-text" key={words ? "words" : label}>
      {words ? <Words {...words} /> : label && <strong className="mode">{label}</strong>}
      {hint && <small>{hint}</small>}
      <Context lines={context} />
    </div>
  );
}

/** Stay after the recording, if there was one. */
function Digits({ voice, isRecording }: { voice: Voice; isRecording: boolean }) {
  const time = useClock(voice) ?? (isRecording ? "0:00" : "");
  return <span data-long={time.length > 5 || undefined}>{time}</span>;
}

function useIntro(starts: boolean) {
  const [isIntro, setIntro] = useState(starts);
  useEffect(() => {
    const timer = setTimeout(() => setIntro(false), INTRO_MS);
    return () => clearTimeout(timer);
  }, []);
  return isIntro;
}

/** What the hand wrote before this dial was there, back from the mark `at`. */
function rim({ levels }: Voice, at: number) {
  const marks = Array<number>(MARKS).fill(0);
  for (let back = 0; back < MARKS; back++) {
    marks[(at - back + MARKS) % MARKS] = Math.max(levels[2 * back], levels[2 * back + 1]);
  }
  return marks;
}

function ray(context: CanvasRenderingContext2D, mark: number, from: number, to: number) {
  const angle = (mark / MARKS) * 2 * Math.PI;
  const [x, y] = [Math.sin(angle), -Math.cos(angle)];
  context.beginPath();
  context.moveTo(x * from, y * from);
  context.lineTo(x * to, y * to);
  context.stroke();
}
