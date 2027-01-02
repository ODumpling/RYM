import { invoke } from "@tauri-apps/api/core";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useLive } from "../live";
import { type Look, useLook } from "../look";
import { useMedia } from "./draw";
import { Spoken } from "./Spoken";
import { themes } from "./themes";
import type { Shown, Visible } from "./view";
import { Microphone } from "./voice";

/** As long as the transition in overlay.css, and less than `FADE` in src-tauri/src/overlay.rs. */
const FADE_MS = 160;

export function Overlay() {
  const shown = useLive<Shown>("overlay");
  const look = useLook();
  /** Stays while it fades out. */
  const [last, setLast] = useState<Shown<Visible>>();
  const visible = shown && isVisible(shown) ? shown : undefined;
  useEffect(() => {
    if (visible) return setLast(visible);
    const timer = setTimeout(() => setLast(undefined), FADE_MS);
    return () => clearTimeout(timer);
  }, [visible]);

  const drawn = visible ?? last;
  if (!drawn || !look) return null;
  return <Take key={drawn.take} shown={drawn} look={look} isLeaving={!visible} />;
}

const isVisible = (shown: Shown): shown is Shown<Visible> => shown.view.state !== "hidden";

function Take(props: { shown: Shown<Visible>; look: Look; isLeaving: boolean }) {
  const { shown, look, isLeaving } = props;
  const { take, view, mode, keys, room } = shown;
  const stage = useRef<HTMLDivElement>(null);
  const [voice] = useState(() => new Microphone());
  const isReduced = useMedia("(prefers-reduced-motion: reduce)");
  const isRecording = view.state === "recording" && !isLeaving;
  useEffect(() => (isRecording ? voice.listen() : undefined), [voice, isRecording]);

  // After the theme has drawn.
  useLayoutEffect(() => {
    if (isLeaving) return;
    // The panel takes this size and only then shows the page.
    const { width, height } = stage.current!.getBoundingClientRect();
    void invoke("overlay_drawn", {
      id: shown.id,
      width: Math.ceil(width),
      height: Math.ceil(height),
    });
  }, [shown, look, isLeaving]);

  const { Theme, isWide } = themes[look.theme];
  const isNotice = view.state === "notice";
  return (
    <>
      {view.state !== "notice" && !isLeaving && <Spoken {...{ view, mode, voice }} />}
      <div
        className="stage"
        ref={stage}
        style={{ width: isWide && !isNotice ? room : undefined }}
        data-wide={isWide || undefined}
        data-notice={isNotice || undefined}
        data-leaving={isLeaving || undefined}
        aria-hidden={!isNotice || isLeaving}
        inert={isLeaving}
      >
        <Theme
          {...{ view, mode, keys, voice, look }}
          motion={isReduced ? "reduced" : "full"}
          act={(action) => void invoke(`overlay_${action}`, { take })}
        />
      </div>
    </>
  );
}
