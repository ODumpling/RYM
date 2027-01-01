import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";

/** These mirror src-tauri/src/summaries.rs. The summary of a meeting. */
export type Summary = {
  /** There is a transcript to sum up. */
  ready: boolean;
  /** Why the last try failed. */
  problem: string | null;
  /** What the user must know about every summary. */
  caution: string;
  current: Version | null;
  /** A newer one that waits for the decision of the user. */
  next: Version | null;
};
export type Version = {
  id: number;
  /** The user changed it. */
  edited: boolean;
  /** What is wrong with all of it. */
  notices: string[];
  items: Claim[];
};
export type Kind = "overview" | "decision" | "task";
export type Claim = {
  id: number;
  kind: Kind;
  text: string;
  owner: string | null;
  due: string | null;
  /** Segments of the transcript. */
  sources: number[];
  /** Why it can be wrong. */
  doubts: string[];
  by: "model" | "both" | "user";
};

/** Mirrors `Edit` in src/summary/kept.rs. */
export type Words = { text: string; owner: string; due: string };
export type Edit =
  | { action: "change"; item: number; words: Words }
  | { action: "add"; kind: Kind; words: Words }
  | { action: "remove" | "restore"; item: number };

export type Instructions = { text: string; original: boolean };

/** The summary of a meeting, up to date, and why it cannot be read. */
export function useSummary(meeting: number) {
  const [value, setValue] = useState<{ summary?: Summary; problem?: string }>({});
  useEffect(() => {
    let newest = 0;
    const load = () => {
      const asked = ++newest;
      const set = (value: { summary?: Summary; problem?: string }) =>
        asked === newest && setValue(value);
      invoke<Summary>("summary", { id: meeting }).then(
        (summary) => set({ summary }),
        (problem) => set({ problem }),
      );
    };
    // A change of the transcript or of a name makes the summary an old one.
    const unlisten = ["summary", "speakers"].map((name) =>
      listen<number>(name, ({ payload }) => payload === meeting && load()),
    );
    Promise.all(unlisten).then(load);
    return () => {
      newest = -1;
      for (const one of unlisten) one.then((stop) => stop());
    };
  }, [meeting]);
  return value;
}
