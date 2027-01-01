import { invoke } from "@tauri-apps/api/core";
import { useRef } from "react";
import { Info } from "../app/Info";
import { useLive } from "../live";
import type { Modes } from "./ModesSection";

/** Mirrors `Rule` in src-tauri/src/apps.rs. */
type Rule = { app: string; name: string; mode: string; enabled: boolean };

export function AppsSection() {
  const rules = useLive<Rule[]>("apps");
  const modes = useLive<Modes>("modes");
  const add = useRef<HTMLButtonElement>(null);
  return (
    <section aria-labelledby="apps">
      <div className="title">
        <h2 id="apps">Modes for apps</h2>
        <Info label="modes for apps">
          <p>
            The menu bar shows the mode for the app in front. There you can also choose another one
            for the next dictation only. RYM looks at which app it is, not at what is in its windows.
          </p>
        </Info>
      </div>
      <p>RYM uses these modes in these apps, and the default mode everywhere else.</p>
      {rules && modes && (
        <div className="group">
          {rules.map((rule) => (
            <App
              key={rule.app}
              rule={rule}
              modes={modes}
              remove={() => {
                // This button goes away.
                add.current?.focus();
                void invoke("remove_app", { id: rule.app });
              }}
            />
          ))}
          <div className="row">
            <button ref={add} onClick={() => invoke("add_app")}>
              Add App…
            </button>
          </div>
        </div>
      )}
    </section>
  );
}

function App({ rule, modes, remove }: { rule: Rule; modes: Modes; remove: () => void }) {
  const known = rule.mode === "plain" || modes.custom.some((mode) => mode.id === rule.mode);
  return (
    <div className="row" role="group" aria-label={rule.name}>
      <label className="choice">
        <input
          type="checkbox"
          aria-describedby={`about-${rule.app}`}
          checked={rule.enabled}
          onChange={(event) => invoke("enable_app", { id: rule.app, enabled: event.target.checked })}
        />
        <span>
          <strong>{rule.name}</strong>
          <span id={`about-${rule.app}`} aria-hidden="true">
            {known ? rule.app : "You deleted its mode, so RYM uses the default."}
          </span>
        </span>
      </label>
      <div className="actions">
        <select
          aria-label={`Mode for ${rule.name}`}
          value={rule.mode}
          onChange={(event) => invoke("set_app_mode", { id: rule.app, mode: event.target.value })}
        >
          {!known && (
            <option value={rule.mode} disabled>
              Deleted mode
            </option>
          )}
          <option value="plain">Plain</option>
          {modes.custom.map((mode) => (
            <option key={mode.id} value={mode.id}>
              {mode.name}
            </option>
          ))}
        </select>
        <button onClick={remove}>Remove</button>
      </div>
    </div>
  );
}
