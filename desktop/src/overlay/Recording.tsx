import { invoke } from "@tauri-apps/api/core";
import { type CSSProperties, useEffect, useState } from "react";
import { clock, loudness } from "../sound";

/** Mirrors `Sound` in src-tauri/src/overlay.rs. */
type Sound = { seconds: number; peak: number };

const BARS = 20;
const INTERVAL_MS = 50;

export function Recording({ mode }: { mode: string | null }) {
  const [seconds, setSeconds] = useState(0);
  /** From 0 to 1, the newest last. */
  const [levels, setLevels] = useState<number[]>(() => Array(BARS).fill(0));

  useEffect(() => {
    const timer = setInterval(async () => {
      const sound = await invoke<Sound | null>("overlay_sound");
      if (!sound) return;
      setSeconds(sound.seconds);
      setLevels((levels) => [...levels.slice(1), loudness(sound.peak)]);
    }, INTERVAL_MS);
    return () => clearInterval(timer);
  }, []);

  const recent = Math.max(...levels.slice(-6));
  return (
    <div className="line">
      <span className="sr-only">Recording</span>
      {mode && <span className="mode">{mode}</span>}
      <div className="meter" aria-hidden="true">
        {levels.map((level, bar) => (
          <i
            key={bar}
            data-lit={recent > bar / BARS || undefined}
            style={{ "--level": level } as CSSProperties}
          />
        ))}
      </div>
      <span className="time" role="timer">
        {clock(seconds)}
      </span>
    </div>
  );
}

