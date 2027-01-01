import { type ReactNode, useEffect, useRef } from "react";
import { CloudSection } from "../sections/CloudSection";
import { HistorySettings } from "../sections/HistorySection";
import { ModelsSection } from "../sections/ModelsSection";
import { PermissionsSection } from "../sections/PermissionsSection";
import { PreviewSection } from "../sections/PreviewSection";
import { SavedMeetingsSection } from "../sections/SavedMeetingsSection";
import { SharingSection } from "../sections/SharingSection";
import { ShortcutsSection } from "../sections/ShortcutsSection";
import { UpdatesSection } from "../sections/UpdatesSection";
import { Chip, Close, Cloud, Dictate, Download, Keyboard, People, Share, Shield } from "./icons";
import { NavItem } from "./NavItem";
import { type Pane, useGo } from "./place";

type Entry = { pane: Pane; name: string; icon: ReactNode; sections: ReactNode };

/** Settings from top to bottom. Each section loads and saves its own data. */
const groups: Entry[][] = [
  [
    {
      pane: "dictation",
      name: "Dictation",
      icon: <Dictate />,
      sections: (
        <>
          <PreviewSection />
          <HistorySettings />
        </>
      ),
    },
    { pane: "meetings", name: "Meetings", icon: <People />, sections: <SavedMeetingsSection /> },
    { pane: "shortcuts", name: "Shortcuts", icon: <Keyboard />, sections: <ShortcutsSection /> },
  ],
  [
    { pane: "models", name: "Models", icon: <Chip />, sections: <ModelsSection /> },
    { pane: "cloud", name: "Anthropic", icon: <Cloud />, sections: <CloudSection /> },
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
  useEffect(() => content.current?.scrollTo(0, 0), [pane]);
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
                  current={other === pane}
                  go={() => go(`settings/${other}`)}
                />
              ))}
            </ul>
          ))}
        </nav>
        <div className="content" ref={content}>
          {groups.flat().find((entry) => entry.pane === pane)?.sections}
        </div>
        <button className="close" aria-label="Close Settings" onClick={close}>
          <Close />
        </button>
      </div>
    </dialog>
  );
}
