import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { AppsSection } from "./sections/AppsSection";
import { CloudSection } from "./sections/CloudSection";
import { DictationSection } from "./sections/DictationSection";
import { HistorySection } from "./sections/HistorySection";
import { LanguageModelSection } from "./sections/LanguageModelSection";
import { ModelSection } from "./sections/ModelSection";
import { ModesSection } from "./sections/ModesSection";
import { PermissionsSection } from "./sections/PermissionsSection";
import { ShortcutsSection } from "./sections/ShortcutsSection";
import { VocabularySection } from "./sections/VocabularySection";
import "./settings.css";

/** Settings from top to bottom. Each section loads and saves its own data. */
const sections = [
  DictationSection,
  PermissionsSection,
  ModelSection,
  CloudSection,
  ShortcutsSection,
  LanguageModelSection,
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
