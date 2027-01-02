import { invoke } from "@tauri-apps/api/core";
import { useGo } from "../app/place";
import { hasModel, useModels } from "../models";
import type { Status } from "../status";

export function DictationSection({ status }: { status?: Status }) {
  return (
    <section aria-label="Dictation">
      <div className="group">
        <div className={`row status ${status?.state ?? ""}`}>
          <div role="status">
            {status && (
              <>
                <strong>{titles[status.state]}</strong>
                <Detail status={status} />
              </>
            )}
          </div>
          {status && (
            <div className="actions">
              <SpeechModel status={status} />
              <Action status={status} />
            </div>
          )}
        </div>
      </div>
    </section>
  );
}

const titles: Record<Status["state"], string> = {
  setupRequired: "Setup required",
  relaunchRequired: "Relaunch required",
  starting: "Starting…",
  ready: "Ready",
  recording: "Recording",
  processing: "Processing",
  paused: "Paused",
  error: "A dictation failed",
};

function Detail({ status }: { status: Status }) {
  switch (status.state) {
    case "setupRequired":
      return status.problems.length === 0 ? (
        <p>Allow the permissions below to start dictating.</p>
      ) : (
        <ul>
          {status.problems.map((problem) => (
            <li key={problem}>{problem}</li>
          ))}
        </ul>
      );
    case "relaunchRequired":
      return <p>A permission changed. Allow what is missing below, then quit RYM and open it again.</p>;
    case "error":
      return <p>{status.message}</p>;
    case "paused":
      return <p>RYM does not record until you resume.</p>;
    case "starting":
      return <p>Checking permissions and loading the speech model.</p>;
    default:
      return null;
  }
}

/** Without one, there is nothing else to do here. */
function SpeechModel({ status }: { status: Status }) {
  const models = useModels();
  const go = useGo();
  if (status.state !== "setupRequired" || !models || hasModel(models, "speech")) return null;
  return <button onClick={() => go("settings/library")}>Choose Speech Model…</button>;
}

function Action({ status }: { status: Status }) {
  switch (status.state) {
    case "starting":
    case "relaunchRequired":
      return null;
    case "setupRequired":
      return <button onClick={() => invoke("start_dictation")}>Check Again</button>;
    default: {
      const paused = status.state === "paused";
      return (
        <button onClick={() => invoke("set_paused", { paused: !paused })}>
          {paused ? "Resume" : "Pause"}
        </button>
      );
    }
  }
}
