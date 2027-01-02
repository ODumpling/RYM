import { invoke } from "@tauri-apps/api/core";
import { type CSSProperties, type PointerEvent, useEffect, useLayoutEffect, useRef, useState } from "react";
import { saved, useArchive } from "../archive";
import { type Source, useMeeting } from "../meeting";
import { clock, loudness } from "../sound";
import { isMac } from "../system";

/** Mirrors `Sound` in src-tauri/src/meeting.rs. */
type Sound = { seconds: number; microphone: number; system: number };

const INTERVAL_MS = 100;

/** The controls of a meeting, for as long as it runs. */
export function Meeting() {
  const meeting = useMeeting();
  const archive = useArchive();
  const box = useRef<HTMLDivElement>(null);
  const [sound, setSound] = useState<Sound>({ seconds: 0, microphone: 0, system: 0 });
  const sources = meeting?.sources;
  const runs = sources != null;

  useEffect(() => {
    if (!runs) return;
    const timer = setInterval(async () => {
      const sound = await invoke<Sound | null>("meeting_sound");
      if (sound) setSound(sound);
    }, INTERVAL_MS);
    return () => clearInterval(timer);
  }, [runs]);

  useLayoutEffect(() => {
    if (!box.current) return;
    // The window takes this size and only then shows the page.
    const { width, height } = box.current.getBoundingClientRect();
    void invoke("meeting_drawn", { width: Math.ceil(width), height: Math.ceil(height) });
  }, [meeting, archive]);

  if (!sources) return null;
  const { muted } = meeting!;
  const paused = meeting!.stage === "paused";
  const [microphone, system] = sources;
  return (
    <div className="box meeting" ref={box} onPointerDown={hold} onPointerMove={drag} onPointerUp={drop}>
      <header>
        <span className="dot" data-on={!paused || undefined} aria-hidden="true" />
        <h1 role="status">{paused ? "Meeting paused" : "Recording a meeting"}</h1>
        <span className="time" role="timer">
          {clock(sound.seconds)}
        </span>
      </header>
      <ul>
        <Row source={microphone} peak={sound.microphone} />
        <Row source={system} peak={sound.system} />
      </ul>
      {archive && <p>{saved(archive)}</p>}
      <p className="warning" role="status">
        {meeting!.warning}
      </p>
      <div className="actions">
        <button onClick={() => invoke("pause_meeting", { paused: !paused })}>
          {paused ? "Resume" : "Pause"}
        </button>
        <button onClick={() => invoke("mute_meeting", { muted: !muted })}>
          {muted ? "Unmute Me" : "Mute Me"}
        </button>
        <button onClick={() => invoke("stop_meeting")}>Stop</button>
      </div>
    </div>
  );
}

function Row({ source, peak }: { source: Source; peak: number }) {
  const { name, state, detail, checkPermission } = source;
  return (
    <li data-state={state}>
      <div>
        <strong>{name}</strong>
        <span className="detail">{detail}</span>
        {checkPermission && (
          <button onClick={() => invoke("open_permission", { permission: "systemAudio" })}>
            Open System Settings
          </button>
        )}
      </div>
      {(state === "recording" || state === "silent") && (
        <span className="level" aria-hidden="true" style={{ "--level": loudness(peak) } as CSSProperties} />
      )}
    </li>
  );
}

/** Where on the window the mouse took it. */
const grip = { x: 0, y: 0 };

function hold(event: PointerEvent<HTMLDivElement>) {
  if (!(event.target as Element).closest("button")) {
    event.currentTarget.setPointerCapture(event.pointerId);
    grip.x = event.clientX;
    grip.y = event.clientY;
  }
}

/** Moves the window with the mouse, because it has no title bar. */
function drag(event: PointerEvent<HTMLDivElement>) {
  if (isMac && event.currentTarget.hasPointerCapture(event.pointerId)) {
    void invoke("meeting_shifted", { right: event.movementX, down: event.movementY });
  }
}

/** While a window moves, Wayland desktops disagree on where the mouse is on it. So there it moves at the end. */
function drop(event: PointerEvent<HTMLDivElement>) {
  if (!isMac && event.currentTarget.hasPointerCapture(event.pointerId)) {
    void invoke("meeting_shifted", { right: event.clientX - grip.x, down: event.clientY - grip.y });
  }
}
