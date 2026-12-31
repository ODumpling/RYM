import { invoke } from "@tauri-apps/api/core";
import { type FormEvent, useEffect, useId, useRef, useState } from "react";
import { useLive } from "../live";

/** These mirror src/mode.rs. */
type Example = { spoken: string; written: string };
type ModelChoice = "off" | "local" | "cloud";
type Mode = {
  id: string;
  name: string;
  prompt: string;
  examples: Example[];
  context: Context;
  model: ModelChoice;
};

/** These mirror src/context.rs. Turning a source off also takes back "remote". */
type Access = "off" | "local" | "remote";
type Context = { selected_text: Access; clipboard: Access };

/** Mirrors `Current` in src-tauri/src/modes.rs. */
export type Modes = { selected: string; custom: Mode[] };

/** Mirrors `Draft` in src-tauri/src/modes.rs. */
type Draft = Omit<Mode, "id"> & { id: string | null };

const blank: Draft = {
  id: null,
  name: "",
  prompt: "",
  examples: [],
  context: { selected_text: "off", clipboard: "off" },
  model: "off",
};

export function ModesSection() {
  const modes = useLive<Modes>("modes");
  const [draft, setDraft] = useState<Draft>();
  const create = useRef<HTMLButtonElement>(null);

  // Saving, cancelling and deleting take away the button that had the focus.
  const count = modes?.custom.length ?? 0;
  const before = useRef({ editing: false, count });
  useEffect(() => {
    const closed = before.current.editing && !draft;
    const deleted = count < before.current.count;
    before.current = { editing: !!draft, count };
    if ((closed || deleted) && document.activeElement === document.body) {
      create.current?.focus({ preventScroll: true });
    }
  }, [draft, count]);

  if (!modes) return null;
  const form = draft && <Editor key={draft.id} draft={draft} close={() => setDraft(undefined)} />;
  return (
    <section aria-labelledby="modes">
      <h2 id="modes">Modes</h2>
      <p>
        For now, every mode pastes the plain transcript. RYM keeps your instructions and examples,
        but cannot apply them yet.
      </p>
      <div className="group">
        <div className="row">
          <Choice id="plain" name="Plain" selected={modes.selected}>
            Your words, with your vocabulary. Needs no language model.
          </Choice>
        </div>
        {modes.custom.map((mode) =>
          mode.id === draft?.id ? (
            form
          ) : (
            <div key={mode.id} className="row" role="group" aria-label={mode.name}>
              <Choice
                id={mode.id}
                name={mode.name}
                selected={modes.selected}
                context={mode.context}
              >
                {mode.prompt.trim() || "No instructions"}
              </Choice>
              <div className="actions">
                <button aria-disabled={!!draft} onClick={() => !draft && setDraft(mode)}>
                  Edit
                </button>
                <button onClick={() => invoke("duplicate_mode", { id: mode.id })}>Duplicate</button>
                <button onClick={() => invoke("delete_mode", { id: mode.id })}>Delete…</button>
              </div>
            </div>
          ),
        )}
        {draft?.id === null ? (
          form
        ) : (
          <div className="row">
            <button ref={create} aria-disabled={!!draft} onClick={() => !draft && setDraft(blank)}>
              New Mode
            </button>
          </div>
        )}
      </div>
      <p className="note">
        The selected mode is the default. You can also change it in the menu bar. A dictation keeps
        the mode it started with.
      </p>
    </section>
  );
}

function Choice(props: {
  id: string;
  name: string;
  selected: string;
  context?: Context;
  children: string;
}) {
  const { id, name, selected, context, children } = props;
  const sources = [
    context && context.selected_text !== "off" && "selected text",
    context && context.clipboard !== "off" && "clipboard",
  ].filter(Boolean);
  return (
    <label className="choice">
      <input
        type="radio"
        name="mode"
        aria-describedby={`about-${id} reads-${id}`}
        checked={id === selected}
        onChange={() => invoke("select_mode", { id })}
      />
      <span>
        <strong>{name}</strong>
        <span id={`about-${id}`} aria-hidden="true">
          {children}
        </span>
        {sources.length > 0 && (
          <small id={`reads-${id}`} aria-hidden="true">
            May read: {sources.join(", ")}
          </small>
        )}
      </span>
    </label>
  );
}

function Editor({ draft, close }: { draft: Draft; close: () => void }) {
  const [name, setName] = useState(draft.name);
  const [prompt, setPrompt] = useState(draft.prompt);
  const [examples, setExamples] = useState(draft.examples);
  const [context, setContext] = useState(draft.context);
  const [problem, setProblem] = useState<string>();
  const add = useRef<HTMLButtonElement>(null);

  const save = (event: FormEvent) => {
    event.preventDefault();
    invoke("save_mode", { draft: { ...draft, name, prompt, examples, context } }).then(
      close,
      setProblem,
    );
  };
  const change = (index: number, part: Partial<Example>) =>
    setExamples(examples.map((example, i) => (i === index ? { ...example, ...part } : example)));

  return (
    <form
      className="row editor"
      aria-label={draft.id ? `Edit ${draft.name}` : "New mode"}
      onSubmit={save}
    >
      <label>
        Name
        <input type="text" autoFocus value={name} onChange={(e) => setName(e.target.value)} />
      </label>
      <label>
        Instructions
        <textarea
          rows={4}
          placeholder="Write a short, friendly email."
          value={prompt}
          onChange={(e) => setPrompt(e.target.value)}
        />
      </label>
      {examples.map((example, index) => (
        <fieldset key={index}>
          <legend>Example {index + 1}</legend>
          <label>
            You say
            <textarea
              rows={2}
              value={example.spoken}
              onChange={(e) => change(index, { spoken: e.target.value })}
            />
          </label>
          <label>
            RYM writes
            <textarea
              rows={2}
              value={example.written}
              onChange={(e) => change(index, { written: e.target.value })}
            />
          </label>
          <button
            type="button"
            aria-label={`Remove example ${index + 1}`}
            onClick={() => {
              // This button goes away.
              add.current?.focus();
              setExamples(examples.filter((_, i) => i !== index));
            }}
          >
            Remove
          </button>
        </fieldset>
      ))}
      <button
        ref={add}
        type="button"
        onClick={() => setExamples([...examples, { spoken: "", written: "" }])}
      >
        Add Example
      </button>
      <fieldset aria-describedby="about-context">
        <legend>Extra text this mode may read</legend>
        <Source
          name="Selected text"
          access={context.selected_text}
          change={(selected_text) => setContext({ ...context, selected_text })}
        >
          What is selected when you start to speak, so that you can say “make this shorter”.
        </Source>
        <Source
          name="Clipboard"
          access={context.clipboard}
          change={(clipboard) => setContext({ ...context, clipboard })}
        >
          The text that you copied last.
        </Source>
        <p id="about-context">
          For now RYM reads neither, because it cannot apply modes yet. Later it will read them only
          when you dictate in this mode, process them on this Mac and not save them. RYM never reads
          password fields.
        </p>
      </fieldset>
      <p role="status">{problem}</p>
      <div className="actions">
        <button type="button" onClick={close}>
          Cancel
        </button>
        <button type="submit">Save</button>
      </div>
    </form>
  );
}

function Source(props: {
  name: string;
  access: Access;
  change: (access: Access) => void;
  children: string;
}) {
  const about = useId();
  return (
    <label className="choice">
      <input
        type="checkbox"
        aria-label={props.name}
        aria-describedby={about}
        checked={props.access !== "off"}
        onChange={(e) => props.change(e.target.checked ? "local" : "off")}
      />
      <span>
        <strong>{props.name}</strong>
        <span id={about}>{props.children}</span>
      </span>
    </label>
  );
}
