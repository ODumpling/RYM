import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";

/** These mirror src-tauri/src/speakers.rs. The transcript of a meeting with its speakers. */
export type Speakers = {
  people: Person[];
  segments: Segment[];
  notes: Note[];
};
/** What the transcript lacks. */
export type Note = {
  start: number;
  end: number;
  text: string;
  /** Neither track has sound. */
  paused: boolean;
};
export type Person = {
  id: number;
  /** The name, or "Speaker 1". */
  title: string;
  name: string | null;
  /** At this Mac, or in what it plays. `null` if only the user knows them. */
  place: Place | null;
  /** Who else is this person, each with the title of their own. */
  merged: [id: number, title: string][];
};
export type Place = "here" | "there";
export type Segment = {
  id: number;
  start: number;
  end: number;
  place: Place;
  text: string;
  /** The text may be made up from noise. */
  unclear: boolean;
  speaker: number | null;
  /** Otherwise the speaker is a guess. */
  sure: boolean;
  /** Who else speaks in it. */
  others: number[];
  /** The microphone only heard the loudspeakers. */
  echo: boolean;
  byUser: boolean;
};

/** Mirrors `Edit` in src/speakers/meeting.rs. */
export type Edit =
  | { action: "rename"; speaker: number; name: string }
  | { action: "merge"; speaker: number; into: number }
  | { action: "separate"; speaker: number }
  /** `null` is somebody whom RYM did not find. */
  | { action: "assign"; segment: number; speaker: number | null }
  | { action: "release"; segment: number };

/** Saves a correction. Rejects with what to tell the user. */
export const editSpeakers = (meeting: number, edit: Edit) =>
  invoke("edit_speakers", { id: meeting, edit });

/** The speakers of a meeting, up to date, and why they cannot be read. */
export function useSpeakers(meeting: number) {
  const [value, setValue] = useState<{ speakers?: Speakers; problem?: string }>({});
  useEffect(() => {
    let newest = 0;
    const load = () => {
      const asked = ++newest;
      const set = (value: { speakers?: Speakers; problem?: string }) =>
        asked === newest && setValue(value);
      invoke<Speakers>("speakers", { id: meeting }).then(
        (speakers) => set({ speakers }),
        (problem) => set({ problem }),
      );
    };
    const unlisten = listen<number>("speakers", ({ payload }) => payload === meeting && load());
    unlisten.then(load);
    return () => {
      newest = -1;
      unlisten.then((stop) => stop());
    };
  }, [meeting]);
  return value;
}
