import { useLive } from "./live";

/** These mirror src-tauri/src/look.rs. */
export type ThemeId = "horizon" | "chronograph" | "cove" | "dots";

/** Each is "#rrggbb". */
export type Colors = { middle: string; edges: string };

/** What only Horizon has. Without colors, it is ink, which adapts to light and dark. */
export type HorizonLook = { colors: Colors | null; ear: boolean };

export type Look = HorizonLook & { theme: ThemeId };

export const useLook = () => useLive<Look>("look");
