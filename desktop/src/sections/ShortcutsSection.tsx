import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef } from "react";
import { Info } from "../app/Info";
import { type Shortcuts, type Slot, useShortcuts } from "../shortcuts";
import { isMac } from "../system";

export function ShortcutsSection() {
  const shortcuts = useShortcuts();
  return (
    <section aria-labelledby="shortcuts">
      <div className="title">
        <h2 id="shortcuts">Shortcuts</h2>
        <Info label="the keys">
          <p>
            Choose a modifier key, such as {isMac ? "Left Option" : "Left Alt"}, or one of F13 to F20. The app in front gets
            the key too. A modifier key does nothing there on its own, but F13 to F20 might.
          </p>
          {isMac && <p>Two quick presses of a Command key open Type to Siri, if it is on.</p>}
        </Info>
      </div>
      {shortcuts && (
        <div className="group">
          <Shortcut
            slot="hold"
            title="Push to talk"
            use="Hold the key while you speak. Any other key cancels."
            reset={shortcuts.hold === (isMac ? "Right Option" : "Right Control") ? null : "Reset"}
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
  // The window gets the Escape that ended the pick too, and would close Settings with it.
  const ended = useRef(-Infinity);
  useEffect(() => {
    if (picking) return () => void (ended.current = performance.now());
  }, [picking]);
  const problem = shortcuts.problem?.slot === slot ? shortcuts.problem.message : null;
  return (
    <div className="row" role="group" aria-label={title}>
      <div>
        <strong>{title}</strong>
        <div role="status" className="shortcut">
          <p>{problem ?? (picking ? "Escape cancels." : props.use)}</p>
          <span className={shortcuts[slot] && !picking ? "key" : "key none"}>
            {picking ? "Press a key…" : (shortcuts[slot] ?? "Off")}
          </span>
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
          onKeyDown={(event) => {
            if (event.key !== "Escape") return;
            if (picking || performance.now() - ended.current < 500) event.preventDefault();
          }}
          onBlur={() => picking && void invoke("cancel_pick")}
        >
          {picking ? "Cancel" : "Change"}
        </button>
      </div>
    </div>
  );
}
