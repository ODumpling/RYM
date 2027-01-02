import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { type ReactNode, useCallback, useEffect, useState } from "react";
import { useLive } from "../live";
import { AppsSection } from "../sections/AppsSection";
import { MeetingsPage } from "../sections/MeetingSection";
import { DictatePage } from "../sections/ModesSection";
import type { Updates } from "../sections/UpdatesSection";
import { VocabularyPage } from "../sections/VocabularySection";
import { HomePage } from "./HomePage";
import { Book, Dictate, Sliders, Home, People } from "./icons";
import { NavItem } from "./NavItem";
import { Go, type PageName, type Pane, type Place } from "./place";
import { SettingsDialog } from "./SettingsDialog";
import { isMac } from "../system";

const items: { page: PageName; name: string; icon: ReactNode; color: "orange" | "blue" }[] = [
  { page: "home", name: "Home", icon: <Home />, color: "orange" },
  { page: "dictate", name: "Dictate", icon: <Dictate />, color: "blue" },
  { page: "meetings", name: "Meetings", icon: <People />, color: "blue" },
  { page: "vocabulary", name: "Vocabulary", icon: <Book />, color: "blue" },
];

export function App() {
  const [page, setPage] = useState<PageName>("home");
  const [pane, setPane] = useState<Pane>();
  const updates = useLive<Updates>("updates");

  const go = useCallback((place: Place) => {
    if (place === "settings") return setPane((pane) => pane ?? "dictation");
    if (place.startsWith("settings/")) return setPane(place.slice("settings/".length) as Pane);
    setPane(undefined);
    setPage(place as PageName);
  }, []);

  // The menu bar and the meetings can ask for a place, also before this window is there.
  useEffect(() => {
    const take = () => invoke<Place | null>("place").then((place) => place && go(place));
    const unlisten = listen("place", take);
    void unlisten.then(take);
    return () => void unlisten.then((stop) => stop());
  }, [go]);

  // As in other apps, since the menu bar item has this shortcut only while its menu is open.
  useEffect(() => {
    const open = (event: KeyboardEvent) => {
      if (!(isMac ? event.metaKey : event.ctrlKey) || event.key !== ",") return;
      event.preventDefault();
      go("settings");
    };
    addEventListener("keydown", open);
    return () => removeEventListener("keydown", open);
  }, [go]);

  return (
    <Go value={go}>
      <nav className="sidebar" aria-label="RYM" data-tauri-drag-region>
        <ul>
          {items.map(({ page: other, ...item }) => (
            <NavItem key={other} {...item} current={other === page} go={() => go(other)} />
          ))}
        </ul>
        <ul>
          <NavItem name="Settings" icon={<Sliders />} go={() => go("settings")} />
        </ul>
        {updates && (
          <button className="version" onClick={() => go("settings/updates")}>
            {updates.found ? `Update to RYM ${updates.found}` : `RYM ${updates.version}`}
          </button>
        )}
      </nav>
      <HomePage hidden={page !== "home"} />
      <DictatePage hidden={page !== "dictate"}>
        <AppsSection />
      </DictatePage>
      <MeetingsPage hidden={page !== "meetings"} />
      <VocabularyPage hidden={page !== "vocabulary"} />
      {pane && <SettingsDialog pane={pane} close={() => setPane(undefined)} />}
    </Go>
  );
}
