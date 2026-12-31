import { invoke } from "@tauri-apps/api/core";
import { useLive } from "../live";

/** Mirrors `View` in src-tauri/src/model.rs. */
type Model = {
  inUse: { name: string; path: string } | null;
  activity:
    | { kind: "idle" }
    | { kind: "downloading"; received: number }
    | { kind: "loading"; name: string };
  failure: { message: string; ofDefault: boolean } | null;
  default: {
    name: string;
    folder: string;
    source: string;
    size: number;
    state: "missing" | "installed" | "chosen";
  };
};

export function ModelSection() {
  const model = useLive<Model>("model");
  return (
    <section aria-labelledby="model">
      <h2 id="model">Speech model</h2>
      {model && (
        <div className="group">
          <CurrentModel {...model} />
          {model.default.state !== "chosen" && <DefaultModel {...model} />}
        </div>
      )}
    </section>
  );
}

function CurrentModel({ inUse, activity, failure }: Model) {
  return (
    <div className="row">
      <div role="status">
        <strong>{inUse ? inUse.name : "No speech model"}</strong>
        <p>{inUse ? inUse.path : "RYM needs one to turn your speech into text on this Mac."}</p>
        {activity.kind === "loading" && <p>Loading {activity.name}…</p>}
        {failure && !failure.ofDefault && <p>{failure.message}</p>}
      </div>
      <IdleButton activity={activity} command="choose_model">
        Choose File…
      </IdleButton>
    </div>
  );
}

function DefaultModel({ activity, failure, default: model }: Model) {
  const size = megabytes(model.size);
  if (activity.kind === "downloading") {
    const received = megabytes(activity.received);
    return (
      <div className="row">
        <div>
          <strong id="download">Downloading the default model</strong>
          <progress aria-labelledby="download" max={model.size} value={activity.received} />
          <p className="numbers">
            {received} of {size} MB
          </p>
        </div>
        <button onClick={() => invoke("cancel_download")}>Cancel</button>
      </div>
    );
  }
  const missing = model.state === "missing";
  return (
    <div className="row">
      <div>
        <strong>Default model</strong>
        {missing ? (
          <>
            <p>
              {model.name}, {size} MB, from {model.source}
            </p>
            <p>Saves to {model.folder}</p>
          </>
        ) : (
          <p>{model.name}</p>
        )}
        <div role="status">{failure?.ofDefault && <p>{failure.message}</p>}</div>
      </div>
      <IdleButton activity={activity} command={missing ? "download_model" : "use_default_model"}>
        {missing ? "Download" : "Use Default"}
      </IdleButton>
    </div>
  );
}

/** Starts one of the commands that cannot run at the same time. */
function IdleButton(props: { activity: Model["activity"]; command: string; children: string }) {
  const idle = props.activity.kind === "idle";
  return (
    <button aria-disabled={!idle} onClick={() => idle && invoke(props.command)}>
      {props.children}
    </button>
  );
}

const megabytes = (bytes: number) => Math.round(bytes / 1e6);
