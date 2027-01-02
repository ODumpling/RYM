import { invoke } from "@tauri-apps/api/core";
import { useLayoutEffect, useRef } from "react";
import { type Service, services } from "../cloud";
import { useLive } from "../live";
import { Recording } from "./Recording";

/** Mirrors `Shown` in src-tauri/src/overlay.rs. */
type Shown = { id: number; take: number | null; view: View; mode: string | null; keys: Key[] };

/** Mirrors `Key` in src-tauri/src/overlay/keys.rs. */
type Key = "copy" | "dismiss";

/** Mirrors `View` in src-tauri/src/overlay/takes.rs. */
type View =
  | { state: "hidden" | "pasting" }
  | { state: "recording"; context: string[]; preview: Preview }
  | { state: "transcribing"; context: string[] }
  | { state: "formatting"; service: Service | null; context: string[] }
  | Notice;

type Preview = { stable: string; provisional: string };

type Notice = { state: "notice"; title: string; detail: string; canCopy: boolean };

export function Overlay() {
  const shown = useLive<Shown>("overlay");
  const box = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (!shown || !box.current) return;
    // The panel takes this size and only then shows the page.
    const { width, height } = box.current.getBoundingClientRect();
    void invoke("overlay_drawn", {
      id: shown.id,
      width: Math.ceil(width),
      height: Math.ceil(height),
    });
  }, [shown]);

  if (!shown || shown.view.state === "hidden") return null;
  return (
    <div className="box" ref={box}>
      <Content {...shown} />
    </div>
  );
}

function Content({ take, view, mode, keys }: Shown) {
  switch (view.state) {
    case "hidden":
      return null;
    case "recording":
      return (
        <>
          <Recording key={take} mode={mode} />
          <Words {...view.preview} />
          <Context lines={view.context} />
        </>
      );
    case "transcribing":
      return (
        <>
          <Busy text="Transcribing…" />
          <Context lines={view.context} />
        </>
      );
    case "formatting":
      return (
        <>
          <Busy
            text={view.service ? `Formatting at ${services[view.service].name}…` : "Formatting…"}
            hint="Esc to cancel"
          />
          <Context lines={view.context} />
        </>
      );
    case "pasting":
      return <Busy text="Pasting…" />;
    case "notice":
      return (
        <div className="notice">
          <div>
            <h1>{view.title}</h1>
            <p>{view.detail}</p>
          </div>
          <div className="actions">
            {view.canCopy && (
              <Button
                name="Copy"
                letter={keys.includes("copy") && "C"}
                press={() => invoke("overlay_copy", { take })}
              />
            )}
            <Button
              name="Dismiss"
              letter={keys.includes("dismiss") && "D"}
              press={() => invoke("overlay_dismiss", { take })}
            />
          </div>
        </div>
      );
  }
}

/** With the `letter` that presses it from any app, if that works. */
function Button({ name, letter, press }: { name: string; letter: string | false; press: () => void }) {
  return (
    <button
      aria-label={name}
      aria-keyshortcuts={letter ? `Control+Shift+Meta+${letter}` : undefined}
      onClick={press}
    >
      {name}
      {letter && <kbd>⌃⇧⌘{letter}</kbd>}
    </button>
  );
}

/** Only the last lines have room. The first words move out at the top. */
function Words({ stable, provisional }: Preview) {
  if (!stable && !provisional) return null;
  return (
    <div className="words">
      <p>
        {stable} <span>{provisional}</span>
      </p>
    </div>
  );
}

/** What the mode read besides the voice, or why it could not. */
function Context({ lines }: { lines: string[] }) {
  if (lines.length === 0) return null;
  return (
    <ul className="context">
      {lines.map((line) => (
        <li key={line}>{line}</li>
      ))}
    </ul>
  );
}

function Busy({ text, hint }: { text: string; hint?: string }) {
  return (
    <div className="line">
      <span className="spinner" aria-hidden="true" />
      {text}
      {hint && <span className="hint">{hint}</span>}
    </div>
  );
}
