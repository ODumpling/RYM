import { useLive } from "./live";

/** Mirrors `Status` in src-tauri/src/status.rs. */
export type Status =
  | { state: "setupRequired"; problems: string[] }
  | {
      state:
        | "relaunchRequired"
        | "starting"
        | "ready"
        | "recording"
        | "processing"
        | "paused";
    }
  | { state: "error"; message: string };

export const useStatus = () => useLive<Status>("status");
