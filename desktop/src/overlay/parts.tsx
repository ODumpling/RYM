import { type ReactNode, useLayoutEffect, useRef } from "react";
import type { HorizonLook } from "../look";
import type { Motion } from "./draw";
import "./parts.css";
import type { NoticeView, Preview, Visible } from "./view";
import { useClock, type Voice } from "./voice";

/** A theme only draws. It asks nothing of RYM, because Settings shows it too. */
export type ThemeProps = {
  view: Visible;
  mode: string | null;
  voice: Voice;
  look: HorizonLook;
  motion: Motion;
  act: (action: "copy" | "dismiss") => void;
};

/** Only the last lines have room. The first words move out at the top. */
export function Words({ stable, provisional }: Preview) {
  return (
    <div className="words">
      <p>
        {stable} <span>{provisional}</span>
      </p>
    </div>
  );
}

export function Context({ lines }: { lines: string[] }) {
  if (lines.length === 0) return null;
  return (
    <ul className="context">
      {lines.map((line) => (
        <li key={line}>{line}</li>
      ))}
    </ul>
  );
}

export function Clock({ voice }: { voice: Voice }) {
  return <span className="clock">{useClock(voice) ?? "0:00"}</span>;
}

/** The only view with something to click, and the only one that a screen reader gets from a theme. */
export function Notice({ view, act }: { view: NoticeView; act: ThemeProps["act"] }) {
  return (
    <div className="notice">
      <div>
        <h1>{view.title}</h1>
        <p>{view.detail}</p>
      </div>
      <div className="actions">
        {view.canCopy && (
          <button className="copy" onClick={() => act("copy")}>
            Copy
          </button>
        )}
        <button onClick={() => act("dismiss")}>Dismiss</button>
      </div>
    </div>
  );
}

/** Grows and shrinks to the size of what is in it. The space around it has the new size at once. */
export function Frame({ className, children }: { className: string; children: ReactNode }) {
  const space = useRef<HTMLDivElement>(null);
  const fit = () => {
    const frame = space.current!.firstElementChild as HTMLElement;
    const inside = frame.firstElementChild as HTMLElement;
    for (const { style } of [space.current!, frame]) {
      style.width = `${inside.offsetWidth}px`;
      style.height = `${inside.offsetHeight}px`;
    }
  };
  useLayoutEffect(fit);
  // The clock changes without a new view.
  useLayoutEffect(() => {
    const observer = new ResizeObserver(fit);
    observer.observe(space.current!.firstElementChild!.firstElementChild!);
    return () => observer.disconnect();
  }, []);
  return (
    <div className="space" ref={space}>
      <div className={`frame ${className}`}>
        <div className="inside">{children}</div>
      </div>
    </div>
  );
}
