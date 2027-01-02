import type { ComponentType } from "react";
import type { ThemeId } from "../../look";
import type { ThemeProps } from "../parts";
import { Chronograph } from "./Chronograph";
import { Cove } from "./Cove";
import { Dots } from "./Dots";
import { Horizon } from "./Horizon";

type Entry = {
  name: string;
  Theme: ComponentType<ThemeProps>;
  /** Uses the full width of the screen and its edge, except in a notice, which takes clicks. */
  isWide?: boolean;
};

/** In the order of Settings. */
export const themes: Record<ThemeId, Entry> = {
  horizon: { name: "Horizon", Theme: Horizon, isWide: true },
  chronograph: { name: "Chronograph", Theme: Chronograph },
  cove: { name: "Cove", Theme: Cove },
  dots: { name: "Dot display", Theme: Dots },
};
