import { invoke } from "@tauri-apps/api/core";
import { useLayoutEffect, useRef } from "react";
import { useLive } from "../live";
import { Recording } from "./Recording";

/** Mirrors `Shown` in src-tauri/src/overlay.rs. */
type Shown = { id: number; take: number; view: View };

/** Mirrors `View` in src-tauri/src/overlay/takes.rs. */
type View = { state: "hidden" | "recording" | "transcribing" | "pasting" } | Notice;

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
      <Content take={shown.take} view={shown.view} />
    </div>
  );
}

function Content({ take, view }: { take: number; view: View }) {
  switch (view.state) {
    case "hidden":
      return null;
    case "recording":
      return <Recording key={take} />;
    case "transcribing":
      return <Busy text="Transcribing…" />;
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
            {view.canCopy && <button onClick={() => invoke("overlay_copy", { take })}>Copy</button>}
            <button onClick={() => invoke("overlay_dismiss", { take })}>Dismiss</button>
          </div>
        </div>
      );
  }
}

function Busy({ text }: { text: string }) {
  return (
    <div className="line">
      <span className="spinner" aria-hidden="true" />
      {text}
    </div>
  );
}
