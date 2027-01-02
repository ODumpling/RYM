import { type ReactNode, useEffect, useRef } from "react";
import { CloudSection } from "../sections/CloudSection";
import { HistorySettings } from "../sections/HistorySection";
import { ModelLibrary } from "../sections/ModelLibrary";
import { ModelsSection } from "../sections/ModelsSection";
import { OverlaySection } from "../sections/OverlaySection";
import { PermissionsSection } from "../sections/PermissionsSection";
import { SavedMeetingsSection } from "../sections/SavedMeetingsSection";
import { SharingSection } from "../sections/SharingSection";
import { ShortcutsSection } from "../sections/ShortcutsSection";
import { UpdatesSection } from "../sections/UpdatesSection";
import { Chip, Close, Cloud, Dictate, Download, Keyboard, People, Share, Shield } from "./icons";
import { NavItem } from "./NavItem";
import { type Pane, useGo } from "./place";

type Entry = {
  pane: Pane;
  name: string;
  icon: ReactNode;
  sections: ReactNode;
  /** Opens from the sections, and is not in the list. */
  inner?: { pane: Pane; sections: ReactNode };
};

/** Settings from top to bottom. Each section loads and saves its own data. */
const groups: Entry[][] = [
  [
    {
      pane: "dictation",
      name: "Dictation",
      icon: <Dictate />,
      sections: (
        <>
          <OverlaySection />
          <HistorySettings />
        </>
      ),
    },
    { pane: "meetings", name: "Meetings", icon: <People />, sections: <SavedMeetingsSection /> },
    { pane: "shortcuts", name: "Shortcuts", icon: <Keyboard />, sections: <ShortcutsSection /> },
  ],
  [
    {
      pane: "models",
      name: "Models",
      icon: <Chip />,
      sections: <ModelsSection />,
      inner: { pane: "library", sections: <ModelLibrary /> },
    },
    { pane: "cloud", name: "Cloud Models", icon: <Cloud />, sections: <CloudSection /> },
    { pane: "sharing", name: "Agents", icon: <Share />, sections: <SharingSection /> },
  ],
  [
    { pane: "permissions", name: "Permissions", icon: <Shield />, sections: <PermissionsSection /> },
    { pane: "updates", name: "Updates", icon: <Download />, sections: <UpdatesSection /> },
  ],
];

/** Lies over the page, which keeps its state. */
export function SettingsDialog({ pane, close }: { pane: Pane; close: () => void }) {
  const go = useGo();
  const dialog = useRef<HTMLDialogElement>(null);
  const content = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const element = dialog.current!;
    element.showModal();
    return () => element.close();
  }, []);
  useEffect(() => {
    content.current!.scrollTo(0, 0);
    // The button that led here is gone.
    if (!dialog.current!.querySelector(":focus")) content.current!.querySelector("h2")?.focus();
  }, [pane]);
  const shown = groups.flat().find((entry) => entry.pane === pane || entry.inner?.pane === pane);
  return (
    <dialog
      ref={dialog}
      className="settings"
      aria-labelledby="settings"
      onCancel={(event) => {
        event.preventDefault();
        close();
      }}
      // Only the part around it is the dialog itself.
      onMouseDown={(event) => event.target === dialog.current && close()}
    >
      <div className="panes">
        <nav aria-label="Settings">
          <h1 id="settings">Settings</h1>
          {groups.map((entries) => (
            <ul key={entries[0].pane}>
              {entries.map(({ pane: other, name, icon }) => (
                <NavItem
                  key={other}
                  {...{ name, icon }}
                  current={other === shown?.pane}
                  go={() => go(`settings/${other}`)}
                />
              ))}
            </ul>
          ))}
        </nav>
        <div className="content" ref={content}>
          {shown?.inner?.pane === pane ? shown.inner.sections : shown?.sections}
        </div>
        <button className="close" aria-label="Close Settings" onClick={close}>
          <Close />
        </button>
      </div>
    </dialog>
  );
}
