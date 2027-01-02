import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";

/**
 * A value that the command `name` returns and the event `name` updates, or `undefined` until it is
 * known.
 */
export function useLive<T>(name: string) {
  const [value, setValue] = useState<T>();
  useEffect(() => {
    const unlisten = listen<T>(name, (event) => setValue(event.payload));
    // A value that arrived by event is newer than the reply.
    unlisten
      .then(() => invoke<T>(name))
      .then((reply) => setValue((current) => current ?? reply));
    return () => void unlisten.then((stop) => stop());
  }, [name]);
  return value;
}
