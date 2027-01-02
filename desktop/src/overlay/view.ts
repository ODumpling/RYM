import { type Service, services } from "../cloud";

/** Mirrors `Shown` in src-tauri/src/overlay.rs. */
export type Shown<V = View> = {
  id: number;
  take: number | null;
  view: V;
  mode: string | null;
  keys: Key[];
  room: number;
};

/** Mirrors `Key` in src-tauri/src/overlay/keys.rs. */
export type Key = "copy" | "dismiss";

/** Mirrors `View` in src-tauri/src/overlay/takes.rs. */
export type View = { state: "hidden" } | Visible;

export type Visible = Working | NoticeView;

/** What needs no answer, so the mouse goes through it. */
export type Working =
  | { state: "recording"; context: string[]; preview: Preview }
  | { state: "transcribing"; context: string[] }
  | { state: "formatting"; service: Service | null; context: string[] }
  | { state: "pasting" };

export type NoticeView = { state: "notice"; title: string; detail: string; canCopy: boolean };

/** The words so far. The provisional ones can still change. */
export type Preview = { stable: string; provisional: string };

/** What a view says, apart from the time. */
export type Description = {
  /** The mode of a recording, if there is more than one, or else what RYM does. */
  label: string | null;
  hint?: string;
  words?: Preview;
  /** What the mode read besides the voice, or why it could not. */
  context: string[];
};

export function describe(view: Working, mode: string | null): Description {
  switch (view.state) {
    case "recording": {
      const { context, preview } = view;
      const words = preview.stable || preview.provisional ? preview : undefined;
      return { label: mode, words, context };
    }
    case "transcribing":
      return { label: "Transcribing", context: view.context };
    case "formatting": {
      const label = view.service ? `Formatting at ${services[view.service].name}` : "Formatting";
      return { label, hint: "Esc to cancel", context: view.context };
    }
    case "pasting":
      return { label: "Pasting", context: [] };
  }
}
