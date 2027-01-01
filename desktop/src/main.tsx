import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { AppsSection } from "./sections/AppsSection";
import { CloudSection } from "./sections/CloudSection";
import { DictationSection } from "./sections/DictationSection";
import { HistorySection } from "./sections/HistorySection";
import { MeetingSection } from "./sections/MeetingSection";
import { ModelsSection } from "./sections/ModelsSection";
import { ModesSection } from "./sections/ModesSection";
import { PermissionsSection } from "./sections/PermissionsSection";
import { PreviewSection } from "./sections/PreviewSection";
import { SavedMeetingsSection } from "./sections/SavedMeetingsSection";
import { SharingSection } from "./sections/SharingSection";
import { ShortcutsSection } from "./sections/ShortcutsSection";
import { UpdatesSection } from "./sections/UpdatesSection";
import { VocabularySection } from "./sections/VocabularySection";
import "./settings.css";

/** Settings from top to bottom. Each section loads and saves its own data. */
const sections = [
  DictationSection,
  UpdatesSection,
  MeetingSection,
  SavedMeetingsSection,
  SharingSection,
  PermissionsSection,
  ModelsSection,
  CloudSection,
  ShortcutsSection,
  PreviewSection,
  ModesSection,
  AppsSection,
  VocabularySection,
  HistorySection,
];

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <h1>RYM Settings</h1>
    {sections.map((Section) => (
      <Section key={Section.name} />
    ))}
  </StrictMode>,
);
