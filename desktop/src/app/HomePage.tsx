import { useLive } from "../live";
import { useModels } from "../models";
import { DictationSection } from "../sections/DictationSection";
import { HistorySection } from "../sections/HistorySection";
import { listModes, type Modes } from "../sections/ModesSection";
import { PermissionsSection } from "../sections/PermissionsSection";
import { useShortcuts } from "../shortcuts";
import { useStatus } from "../status";
import { Page } from "./Page";
import { useGo } from "./place";

/** What a dictation uses now, whether one can start, and the saved ones. */
export function HomePage({ hidden }: { hidden: boolean }) {
  const status = useStatus();
  const needsSetup = status?.state === "setupRequired" || status?.state === "relaunchRequired";
  return (
    <Page title="Home" hidden={hidden}>
      <Summary />
      <DictationSection status={status} />
      {needsSetup && <PermissionsSection />}
      <HistorySection />
    </Page>
  );
}

function Summary() {
  const go = useGo();
  const shortcuts = useShortcuts();
  const modes = useLive<Modes>("modes");
  const models = useModels();
  const speech = models
    ?.find(({ purpose }) => purpose === "speech")
    ?.models.find(({ usable, usage }) => usable && usage !== "unused");
  const mode = modes && listModes(modes).find(({ id }) => id === modes.selected)?.name;
  return (
    <div className="group summary">
      <button onClick={() => go("settings/shortcuts")}>
        <span>Shortcut </span>
        {shortcuts && (
          <strong>
            Hold <kbd>{shortcuts.hold}</kbd> to talk
          </strong>
        )}
      </button>
      <button onClick={() => go("dictate")}>
        <span>Default mode </span>
        {modes && <strong>{mode}</strong>}
      </button>
      <button onClick={() => go("settings/library")}>
        <span>Speech model </span>
        {models && <strong>{speech?.title ?? "None"}</strong>}
      </button>
    </div>
  );
}
