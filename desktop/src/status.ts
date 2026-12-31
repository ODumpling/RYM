import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";

/** Mirrors `Status` in src-tauri/src/status.rs. */
export type Status =
  | { state: "setupRequired"; problems: string[] }
  | { state: "starting" | "ready" | "recording" | "processing" | "paused" }
  | { state: "error"; message: string };

/** The current status, or `undefined` until it is known. */
export function useStatus() {
  const [status, setStatus] = useState<Status>();
  useEffect(() => {
    const unlisten = listen<Status>("status", (event) => setStatus(event.payload));
    // A status that arrived by event is newer than the reply.
    unlisten
      .then(() => invoke<Status>("status"))
      .then((reply) => setStatus((current) => current ?? reply));
    return () => void unlisten.then((stop) => stop());
  }, []);
  return status;
}
