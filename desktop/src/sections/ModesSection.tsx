import { invoke } from "@tauri-apps/api/core";
import { type FormEvent, type ReactNode, useEffect, useId, useRef, useState } from "react";
import { Info } from "../app/Info";
import { Plus } from "../app/icons";
import { Page } from "../app/Page";
import { useGo } from "../app/place";
import { type Service, services } from "../cloud";
import { useLive } from "../live";
import { hasModel, useModels } from "../models";
import type { Cloud } from "./CloudSection";
import { RequiredModel } from "./ModelsSection";
import { computer, isMac, tray } from "../system";

/** These mirror src/mode.rs. */
type Example = { spoken: string; written: string };
type ModelChoice = "off" | "local" | Service;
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

/** What the built-in mode Clean has in place of instructions. */
type Clean = {
  styling: "casual" | "semiCasual" | "semiFormal" | "formal";
  structure: "prose" | "lists";
  context: "general" | "email";
};

/** Mirrors `Current` in src-tauri/src/modes.rs. */
export type Modes = { selected: string; clean: Clean; custom: Mode[] };

/** The ID and the name of each mode, in the order of the menu bar. */
export const listModes = ({ custom }: Modes): { id: string; name: string }[] => [
  { id: "plain", name: "Plain" },
  { id: "clean", name: "Clean" },
  ...custom,
];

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

/** The modes, and below them `children`. */
export function DictatePage({ hidden, children }: { hidden: boolean; children: ReactNode }) {
  const modes = useLive<Modes>("modes");
  const models = useModels();
  const hasLocalModel = hasModel(models ?? [], "formatting");
  const keys = useLive<Cloud[]>("cloud")?.filter(({ hasKey }) => hasKey);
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
      hasLocalModel={hasLocalModel}
      keys={keys?.map(({ service }) => service) ?? []}
      close={() => setDraft(undefined)}
    />
  );
  return (
    <Page
      title="Dictate"
      hidden={hidden}
      action={
        <button
          ref={create}
          className="pill"
          aria-disabled={!!draft}
          onClick={() => !draft && setDraft({ ...blank, model: hasLocalModel ? "local" : "off" })}
        >
          <Plus />
          New Mode
        </button>
      }
    >
      <section aria-labelledby="modes">
        <div className="title">
          <h2 id="modes">Modes</h2>
          <Info label="the default mode">
            <p>
              {`The selected mode is the default. You can also change it in the ${tray}. A dictation keeps the mode it started with.`}
            </p>
          </Info>
        </div>
        <p>
          A mode has a language model rewrite your words before RYM pastes them, such as into an email
          or a list.
        </p>
        <div className="group">
          {draft?.id === null && form}
          <div className="row">
            <Choice id="plain" name="Plain" selected={modes.selected}>
              Your words, with your vocabulary. Needs no language model.
            </Choice>
          </div>
          <div className="row" role="group" aria-label="Clean">
            <div>
              <Choice id="clean" name="Clean" selected={modes.selected}>
                Removes filler words and fixes punctuation, with S1-mini by Superwhisper. English only.
              </Choice>
              <div className="below-choice">
                <CleanSettings clean={modes.clean} />
                {models && !hasModel(models, "cleanup") && <RequiredModel purpose="cleanup" />}
              </div>
            </div>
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
        </div>
      </section>
      {children}
    </Page>
  );
}

function CleanSettings({ clean }: { clean: Clean }) {
  const save = (part: Partial<Clean>) => invoke("save_clean", { clean: { ...clean, ...part } });
  return (
    <div className="actions below">
      <label>
        Styling{" "}
        <select
          value={clean.styling}
          onChange={(e) => save({ styling: e.target.value as Clean["styling"] })}
        >
          <option value="casual">Casual</option>
          <option value="semiCasual">Semi-casual</option>
          <option value="semiFormal">Semi-formal</option>
          <option value="formal">Formal</option>
        </select>
      </label>
      <label>
        Structure{" "}
        <select
          value={clean.structure}
          onChange={(e) => save({ structure: e.target.value as Clean["structure"] })}
        >
          <option value="prose">Prose</option>
          <option value="lists">Lists</option>
        </select>
      </label>
      <label>
        Context{" "}
        <select
          value={clean.context}
          onChange={(e) => save({ context: e.target.value as Clean["context"] })}
        >
          <option value="general">General</option>
          <option value="email">Email</option>
        </select>
      </label>
    </div>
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
  const details = mode && describe(mode);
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

/** What the mode uses, and where it goes. */
function describe({ model, context }: Mode) {
  const allowed = (access: Access) => mayUse(model, access);
  const sources = [
    allowed(context.selected_text) && "selected text",
    allowed(context.clipboard) && "clipboard",
  ].filter(Boolean);
  switch (model) {
    case "off":
      return "No language model, so it pastes the plain transcript";
    case "local":
      return sources.length > 0 && `May read: ${sources.join(", ")}`;
    default:
      return `Sends to ${services[model].name}: ${["your words", "instructions", ...sources].join(", ")}`;
  }
}

const serviceOf = (model: ModelChoice) =>
  model === "off" || model === "local" ? undefined : services[model];

/** Reading a text on this Mac does not allow sending it. */
const mayUse = (model: ModelChoice, access: Access) =>
  serviceOf(model) ? access === "remote" : access !== "off";

/** Takes back the permission to send a text. */
const local = (access: Access) => (access === "remote" ? "local" : access);

/** What happens with the extra text. Linux does not tell what is selected. */
function describeContext(model: ModelChoice) {
  const [them, passwords] = isMac ? ["them", " It never reads password fields."] : ["it", ""];
  if (model === "off") return `RYM reads ${isMac ? "neither" : "nothing"} while this mode has no language model.`;
  const service = serviceOf(model);
  const use = service ? `sends ${them} to ${service.name} with your words` : `processes ${them} on ${computer}`;
  return `RYM reads ${them} only when you dictate in this mode, ${use} and does not save ${them}.${passwords}`;
}

function Editor(props: {
  draft: Draft;
  hasLocalModel: boolean;
  /** The services that have one. */
  keys: Service[];
  close: () => void;
}) {
  const { draft, hasLocalModel, keys, close } = props;
  const [name, setName] = useState(draft.name);
  const [prompt, setPrompt] = useState(draft.prompt);
  const [examples, setExamples] = useState(draft.examples);
  const [context, setContext] = useState(draft.context);
  const [model, setModel] = useState(draft.model);
  const [problem, setProblem] = useState<string>();
  const add = useRef<HTMLButtonElement>(null);
  const go = useGo();
  const service = serviceOf(model);

  const choose = (model: ModelChoice) => {
    setModel(model);
    // A permission is only for the service for which the user gave it.
    setContext({
      selected_text: local(context.selected_text),
      clipboard: local(context.clipboard),
    });
  };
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
          onChange={(e) => choose(e.target.value as ModelChoice)}
        >
          <option value="off">None</option>
          <option value="local">{`On ${computer}`}</option>
          {Object.entries(services).map(([id, { name }]) => (
            <option key={id} value={id}>
              {name}
            </option>
          ))}
        </select>
      </label>
      <div id="about-model">
        {model === "off" && <p>This mode pastes the plain transcript.</p>}
        {model === "local" && (
          <>
            <p>
              {`Your words stay on ${computer}.`}
            </p>
            {!hasLocalModel && <RequiredModel purpose="formatting" />}
          </>
        )}
        {service && (
          <>
            <p>
              {"For each dictation in this mode, RYM sends your words, the instructions, the examples " +
                `and the extra text that you allow below to ${service.name}, at ${service.host}. ` +
                "It never sends your voice."}
            </p>
            {service.note && <p>{service.note}</p>}
            {!keys.some((id) => id === model) && (
              <p>
                {`Add an API key for ${service.name} under `}
                <button type="button" className="link" onClick={() => go("settings/cloud")}>
                  Cloud Models
                </button>{" "}
                before you use this mode.
              </p>
            )}
          </>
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
        <legend>
          {service
            ? `Extra text this mode may send to ${service.name}`
            : "Extra text this mode may read"}
        </legend>
        {isMac && (
          <Source
            name="Selected text"
            model={model}
            access={context.selected_text}
            change={(selected_text) => setContext({ ...context, selected_text })}
          >
            What is selected when you start to speak, so that you can say “make this shorter”.
          </Source>
        )}
        <Source
          name="Clipboard"
          model={model}
          access={context.clipboard}
          change={(clipboard) => setContext({ ...context, clipboard })}
        >
          The text that you copied last.
        </Source>
        <div id="about-context">
          <p>{describeContext(model)}</p>
          {model !== "off" && (
            <p>
              {`Text that you ${isMac ? "select or " : ""}copy can change the result. Check the result if you did not write that text yourself.`}
            </p>
          )}
        </div>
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
  model: ModelChoice;
  access: Access;
  change: (access: Access) => void;
  children: string;
}) {
  const about = useId();
  const allowed = serviceOf(props.model) ? "remote" : "local";
  return (
    <label className="choice">
      <input
        type="checkbox"
        aria-label={props.name}
        aria-describedby={about}
        checked={mayUse(props.model, props.access)}
        onChange={(e) => props.change(e.target.checked ? allowed : "off")}
      />
      <span>
        <strong>{props.name}</strong>
        <span id={about}>{props.children}</span>
      </span>
    </label>
  );
}
