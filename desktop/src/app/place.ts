import { createContext, useContext } from "react";

export type PageName = "home" | "dictate" | "meetings" | "vocabulary";
export type Pane =
  | "dictation"
  | "meetings"
  | "shortcuts"
  | "models"
  | "library"
  | "cloud"
  | "sharing"
  | "permissions"
  | "updates";

/** What the window can show. src-tauri/src/place.rs opens it at some of these. */
export type Place = PageName | "settings" | `settings/${Pane}`;

/** Takes the window to a place. */
export const Go = createContext<(place: Place) => void>(() => {});
export const useGo = () => useContext(Go);
