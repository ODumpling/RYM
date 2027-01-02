import { invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import { clock, loudness } from "../sound";

/** Mirrors `Sound` in src-tauri/src/overlay.rs. */
type Sound = { seconds: number; peak: number };

const INTERVAL_MS = 50;
/** As many levels as any theme shows, which is 8 s. */
const LEVELS = 160;

/** How loud a take is. It changes too often for the state of React, so a theme reads it as it draws. */
export type Voice = {
  /** From 0 to 1, one for every 50 ms, the newest first. */
  readonly levels: readonly number[];
  /** How long the recording is, or was. `null` if nobody listened. */
  readonly seconds: number | null;
  subscribe(changed: () => void): () => void;
};

/** What RYM hears during one take. */
export class Microphone implements Voice {
  readonly levels: number[] = Array(LEVELS).fill(0);
  private heard: { seconds: number; at: number } | null = null;
  private listening = false;
  private readonly listeners = new Set<() => void>();

  /** Goes on between two answers, so that a hand can move with it. */
  get seconds() {
    if (!this.heard) return null;
    const { seconds, at } = this.heard;
    return this.listening ? seconds + (performance.now() - at) / 1000 : seconds;
  }

  subscribe = (changed: () => void) => {
    this.listeners.add(changed);
    return () => void this.listeners.delete(changed);
  };

  /** Returns what ends it. */
  listen() {
    this.listening = true;
    const timer = setInterval(async () => {
      const sound = await invoke<Sound | null>("overlay_sound");
      if (!sound || !this.listening) return;
      this.heard = { seconds: sound.seconds, at: performance.now() };
      this.levels.unshift(loudness(sound.peak));
      this.levels.pop();
      for (const changed of this.listeners) changed();
    }, INTERVAL_MS);
    return () => {
      this.listening = false;
      clearInterval(timer);
    };
  }
}

/** The loudest of the last moments, so that what it lights up does not flicker. */
export const recent = ({ levels }: Voice) => Math.max(...levels.slice(0, 6));

/** The time as text, or `null` if it is not known. */
export function useClock(voice: Voice) {
  return useSyncExternalStore(voice.subscribe, () => {
    const { seconds } = voice;
    return seconds === null ? null : clock(seconds);
  });
}
