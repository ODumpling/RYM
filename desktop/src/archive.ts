import { useLive } from "./live";
import { computer } from "./system";

/** Mirrors `View` in src-tauri/src/archive.rs. */
export type Archive = {
  path: string;
  keepAudio: boolean;
  problem: string | null;
  meetings: SavedMeeting[];
};

/** Mirrors `Row` in src-tauri/src/archive.rs. */
export type SavedMeeting = {
  /** When it began, in milliseconds since 1970. */
  id: number;
  title: string;
  state: "recording" | "interrupted" | "processing" | "done" | "failed";
  problem: string | null;
  ended: "stopped" | "disk" | "interrupted" | null;
  seconds: number;
  settled: number;
  missing: number;
  audio: number;
  speakers: {
    found: boolean;
    /** Why the last try failed. */
    problem: string | null;
    /** How many seconds the try that runs now has heard. */
    heard: number | null;
  };
  /** Which share of the transcript is read for the summary that RYM writes now. */
  summed: number | null;
};

export const useArchive = () => useLive<Archive>("archive");

/** What becomes of a meeting that records now. */
export const saved = ({ keepAudio }: Archive) =>
  keepAudio
    ? `RYM saves the audio and the transcript on ${computer}.`
    : `RYM saves the transcript on ${computer}, and deletes the audio once all of it is transcribed.`;
