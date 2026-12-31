import { invoke } from "@tauri-apps/api/core";
import { type FormEvent, useEffect, useId, useRef, useState } from "react";
import { useLive } from "../live";
import type { LanguageModel } from "./LanguageModelSection";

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
  const chosen = useLive<LanguageModel>("language_model")?.model;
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
  const form = draft && (
    <Editor
      key={draft.id}
      draft={draft}
      hasLocalModel={!!chosen}
      close={() => setDraft(undefined)}
    />
  );
  return (
    <section aria-labelledby="modes">
      <h2 id="modes">Modes</h2>
      <p>
        A mode has a language model rewrite your words before RYM pastes them, such as into an email
        or a list.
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
                mode={mode}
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
            <button
              ref={create}
              aria-disabled={!!draft}
              onClick={() => !draft && setDraft({ ...blank, model: chosen ? "local" : "off" })}
            >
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
  mode?: Mode;
  children: string;
}) {
  const { id, name, selected, mode, children } = props;
  const sources = [
    mode && mode.context.selected_text !== "off" && "selected text",
    mode && mode.context.clipboard !== "off" && "clipboard",
  ].filter(Boolean);
  let details = sources.length > 0 && `May read: ${sources.join(", ")}`;
  if (mode?.model === "off") details = "No language model, so it pastes the plain transcript";
  return (
    <label className="choice">
      <input
        type="radio"
        name="mode"
        aria-describedby={`about-${id} details-${id}`}
        checked={id === selected}
        onChange={() => invoke("select_mode", { id })}
      />
      <span>
        <strong>{name}</strong>
        <span id={`about-${id}`} aria-hidden="true">
          {children}
        </span>
        {details && (
          <small id={`details-${id}`} aria-hidden="true">
            {details}
          </small>
        )}
      </span>
    </label>
  );
}

function Editor(props: { draft: Draft; hasLocalModel: boolean; close: () => void }) {
  const { draft, hasLocalModel, close } = props;
  const [name, setName] = useState(draft.name);
  const [prompt, setPrompt] = useState(draft.prompt);
  const [examples, setExamples] = useState(draft.examples);
  const [context, setContext] = useState(draft.context);
  const [model, setModel] = useState(draft.model);
  const [problem, setProblem] = useState<string>();
  const add = useRef<HTMLButtonElement>(null);

  const save = (event: FormEvent) => {
    event.preventDefault();
    invoke("save_mode", { draft: { ...draft, name, prompt, examples, context, model } }).then(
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
        Language model
        <select
          aria-describedby="about-model"
          value={model}
          onChange={(e) => setModel(e.target.value as ModelChoice)}
        >
          <option value="off">None</option>
          <option value="local">On this Mac</option>
        </select>
      </label>
      <div id="about-model">
        {model === "off" && <p>This mode pastes the plain transcript.</p>}
        {model === "local" && (
          <p>
            Your words stay on this Mac.
            {!hasLocalModel && " Choose a file under “Language model” before you use this mode."}
          </p>
        )}
      </div>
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
          {model === "off"
            ? "RYM reads neither while this mode has no language model."
            : "RYM reads them only when you dictate in this mode, processes them on this Mac and " +
              "does not save them. It never reads password fields."}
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
