import { useLive } from "./live";

/** Mirrors `View` in src-tauri/src/meeting.rs. */
export type Meeting = {
  stage: "idle" | "starting" | "recording" | "paused";
  muted: boolean;
  problem: string | null;
  sources: [microphone: Source, system: Source] | null;
};

/** Mirrors `Source` in src-tauri/src/meeting/sources.rs. */
export type Source = {
  name: string;
  state: "starting" | "recording" | "silent" | "off" | "missing";
  detail: string;
  checkPermission: boolean;
};

export const useMeeting = () => useLive<Meeting>("meeting");

/** What happens to the sound. Issue #23 changes this. */
export const NOT_SAVED = "RYM does not save or transcribe meetings yet. It discards the sound.";
