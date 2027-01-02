import { useLive } from "./live";

/** These mirror src-tauri/src/library.rs. */
export type Purpose = "speech" | "formatting" | "cleanup" | "speakers";
export type Model = {
  /** Identifies it within its purpose. */
  path: string;
  title: string;
  /** `null` for the user's own file. */
  maker: string | null;
  /** `null` if it is for more than one. */
  onlyLanguage: "en" | "zh" | null;
  /** Each is 1 to 5. */
  rating: { speed: number; accuracy: number } | null;
  /** What the user should know before the download. */
  note: string | null;
  place: string;
  size: number | null;
  source: "download" | "file";
  installed: boolean;
  usable: boolean;
  usage: "unused" | "chosen" | "loading" | "loaded";
  cancellable: boolean;
  download: { page: string; size: number } | null;
  received: number | null;
  removal: "delete" | "forget" | null;
  checked: boolean;
  problem: string | null;
};
export type Group = {
  purpose: Purpose;
  models: Model[];
  busy: boolean;
  failure: string | null;
};

export const useModels = () => useLive<Group[]>("models");

/** Whether a feature that needs a model for this has one to use. */
export const hasModel = (groups: Group[], purpose: Purpose) =>
  groups.some(
    (group) =>
      group.purpose === purpose &&
      group.models.some((model) => model.usable && model.usage !== "unused"),
  );

/** Whether the file in use for this is there, but does not work. */
export const hasBrokenModel = (groups: Group[], purpose: Purpose) =>
  groups.some(
    (group) =>
      group.purpose === purpose &&
      group.models.some((model) => model.installed && !model.usable && model.usage !== "unused"),
  );

/**
 * What RYM uses, also if it does not work, or what it loads to use it. An offer that is not on this Mac
 * is not in use.
 */
export const modelInUse = ({ models }: Group) => {
  const used = models.filter(
    ({ usage, installed, source }) => usage !== "unused" && (installed || source === "file"),
  );
  return used.find(({ usage }) => usage === "loading") ?? used[0];
};

/** Like `size` in src-tauri/src/download.rs. */
export const formatSize = (bytes: number) =>
  bytes >= 1e9 ? `${(bytes / 1e9).toFixed(2)} GB` : `${Math.round(bytes / 1e6)} MB`;
