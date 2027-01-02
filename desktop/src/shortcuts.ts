import { useLive } from "./live";

export type Slot = "hold" | "toggle";

/** Mirrors `View` in src-tauri/src/shortcuts.rs. */
export type Shortcuts = {
  hold: string;
  toggle: string | null;
  picking: Slot | null;
  problem: { slot: Slot; message: string } | null;
};

export const useShortcuts = () => useLive<Shortcuts>("shortcuts");
