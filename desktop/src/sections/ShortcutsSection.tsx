import { invoke } from "@tauri-apps/api/core";
import { useRef } from "react";
import { type Shortcuts, type Slot, useShortcuts } from "../shortcuts";

export function ShortcutsSection() {
  const shortcuts = useShortcuts();
  return (
    <section aria-labelledby="shortcuts">
      <h2 id="shortcuts">Shortcuts</h2>
      {shortcuts && (
        <div className="group">
          <Shortcut
            slot="hold"
            title="Push to talk"
            use="Hold the key while you speak. Any other key cancels."
            reset={shortcuts.hold === "Right Option" ? null : "Reset"}
            shortcuts={shortcuts}
          />
          <Shortcut
            slot="toggle"
            title="Hands-free"
            use="Press the key to start, and again to finish. Escape cancels."
            reset={shortcuts.toggle ? "Turn Off" : null}
            shortcuts={shortcuts}
          />
        </div>
      )}
      <p className="note">
        Choose a modifier key, such as Left Option, or one of F13 to F20. The app in front gets the
        key too. A modifier key does nothing there on its own, but F13 to F20 might. Two quick
        presses of a Command key open Type to Siri, if it is on.
      </p>
    </section>
  );
}

function Shortcut(props: {
  slot: Slot;
  title: string;
  use: string;
  /** The label of the button that restores the default, or `null` at the default. */
  reset: string | null;
  shortcuts: Shortcuts;
}) {
  const { slot, title, shortcuts } = props;
  const change = useRef<HTMLButtonElement>(null);
  const picking = shortcuts.picking === slot;
  const problem = shortcuts.problem?.slot === slot ? shortcuts.problem.message : null;
  return (
    <div className="row" role="group" aria-label={title}>
      <div>
        <strong>{title}</strong>
        <div role="status">
          <span className="key">{picking ? "Press a key…" : (shortcuts[slot] ?? "Off")}</span>
          <p>{problem ?? (picking ? "Escape cancels." : props.use)}</p>
        </div>
      </div>
      <div className="actions">
        {props.reset && !picking && (
          <button
            onClick={() => {
              // This button goes away.
              change.current?.focus();
              void invoke("reset_shortcut", { slot });
            }}
          >
            {props.reset}
          </button>
        )}
        <button
          ref={change}
          // WebKit takes the focus away on a click, and leaving the button ends the pick.
          onMouseDown={(event) => event.preventDefault()}
          onClick={(event) => {
            event.currentTarget.focus();
            void (picking ? invoke("cancel_pick") : invoke("pick_shortcut", { slot }));
          }}
          onBlur={() => picking && void invoke("cancel_pick")}
        >
          {picking ? "Cancel" : "Change"}
        </button>
      </div>
    </div>
  );
}
