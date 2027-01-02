import { invoke } from "@tauri-apps/api/core";
import { useLive } from "../live";
import { formatSize } from "../models";

/** Mirrors `View` in src-tauri/src/updates.rs. */
export type Updates = {
  version: string;
  /** Whether RYM can look for a new version and install it. */
  canUpdate: boolean;
  automatic: boolean;
  work:
    | { state: "none" | "checking" | "installing" }
    | { state: "downloading"; received: number; size: number | null };
  /** The version that RYM can install. */
  found: string | null;
  note: string | null;
};

export function UpdatesSection() {
  const updates = useLive<Updates>("updates");
  const busy = updates?.work.state !== "none";
  return (
    <section aria-labelledby="updates">
      <h2 id="updates">Updates</h2>
      {updates?.canUpdate === false && (
        <div className="group">
          <div className="row">
            <div>
              <strong>{`RYM ${updates.version}`}</strong>
              <p>RYM does not update itself on Linux. New versions are on github.com/ODumpling/RYM/releases.</p>
            </div>
          </div>
        </div>
      )}
      {updates?.canUpdate && (
        <div className="group">
          <div className="row">
            <div>
              <strong>{`RYM ${updates.version}`}</strong>
              <div role="status">
                <p>{describe(updates)}</p>
                {updates.note && <p>{updates.note}</p>}
              </div>
              {updates.work.state === "downloading" && <Progress {...updates.work} />}
            </div>
            <button
              aria-disabled={busy}
              onClick={() => !busy && invoke(updates.found ? "install_update" : "check_for_updates")}
            >
              {updates.found ? "Install and Relaunch" : "Check for Updates"}
            </button>
          </div>
          <div className="row">
            <div>
              <label htmlFor="check-updates">
                <strong>Check automatically</strong>
              </label>
              <p id="check-updates-use">
                RYM then asks rym.ox7.dev for the latest version when it starts and once a day. It sends
                nothing about your dictations, and installs nothing by itself.
              </p>
            </div>
            <input
              id="check-updates"
              type="checkbox"
              aria-describedby="check-updates-use"
              checked={updates.automatic}
              onChange={(event) => invoke("enable_update_checks", { enabled: event.target.checked })}
            />
          </div>
        </div>
      )}
    </section>
  );
}

function Progress({ received, size }: { received: number; size: number | null }) {
  return (
    <>
      <progress aria-label="Download" max={size ?? undefined} value={size ? received : undefined} />
      <p className="numbers">
        {size ? `${formatSize(received)} of ${formatSize(size)}` : formatSize(received)}
      </p>
    </>
  );
}

function describe({ work, found }: Updates) {
  switch (work.state) {
    case "checking":
      return "Looking for an update…";
    case "downloading":
      return `Downloading RYM ${found}…`;
    case "installing":
      return "Installing. RYM opens again by itself.";
    case "none":
      return found && `RYM ${found} is available.`;
  }
}
