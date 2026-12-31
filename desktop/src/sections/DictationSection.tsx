import { invoke } from "@tauri-apps/api/core";
import { type Status, useStatus } from "../status";

export function DictationSection() {
  const status = useStatus();
  return (
    <section aria-labelledby="dictation">
      <h2 id="dictation">Dictation</h2>
      <div className="group">
        <div className="row">
          <div role="status">
            {status && (
              <>
                <strong>{titles[status.state]}</strong>
                <Detail status={status} />
              </>
            )}
          </div>
          {status && <Action status={status} />}
        </div>
      </div>
    </section>
  );
}

const titles: Record<Status["state"], string> = {
  setupRequired: "Setup required",
  starting: "Starting…",
  ready: "Ready",
  recording: "Recording",
  processing: "Processing",
  paused: "Paused",
  error: "The last dictation failed",
};

function Detail({ status }: { status: Status }) {
  switch (status.state) {
    case "setupRequired":
      return (
        <ul>
          {status.problems.map((problem) => (
            <li key={problem}>{problem}</li>
          ))}
        </ul>
      );
    case "error":
      return <p>{status.message}</p>;
    case "paused":
      return <p>RYM does not record until you resume.</p>;
    case "starting":
      return <p>Checking permissions and loading the speech model.</p>;
    default:
      return <p>Hold Right Option, speak, then release.</p>;
  }
}

function Action({ status }: { status: Status }) {
  switch (status.state) {
    case "starting":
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
