import { invoke } from "@tauri-apps/api/core";
import { useLive } from "./live";

/** These mirror src-tauri/src/sharing.rs. */
export type Sharing = {
  enabled: boolean;
  problem: string | null;
  shares: Share[];
  /** The commands that connect Claude Code, and disconnect it. */
  add: string;
  remove: string;
};
export type Share = {
  id: string;
  title: string;
  /** When the meeting began, in milliseconds since 1970. */
  meeting: number;
  kind: Kind;
  start: number;
  end: number;
};
export type Kind = "summary" | "transcript";
/** Everything that an agent would get. */
export type Preview = {
  /** What `approveShare` needs. */
  draft: number;
  title: string;
  kind: Kind;
  passages: { start: number; end: number; text: string }[];
};

export const kinds: Record<Kind, string> = { summary: "Summary", transcript: "Transcript" };

export const useSharing = () => useLive<Sharing>("sharing");

/** What the user wants to share of a meeting. */
export type Part =
  | { kind: "summary" }
  | { kind: "transcript"; first: number; last: number; speakers: boolean };

/** Shares nothing yet. Rejects with what to tell the user. */
export const previewShare = (id: number, part: Part) => invoke<Preview>("preview_share", { id, part });

/** Shares what this preview shows. Rejects with what to tell the user. */
export const approveShare = ({ draft }: Preview) => invoke<void>("approve_share", { draft });
