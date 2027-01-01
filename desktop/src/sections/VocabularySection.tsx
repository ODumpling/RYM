import { invoke } from "@tauri-apps/api/core";
import { type MouseEvent, type RefObject, useEffect, useRef, useState } from "react";
import { Info } from "../app/Info";
import { Arrow } from "../app/icons";
import { Empty, Page } from "../app/Page";
import { useLive } from "../live";

/** Mirrors `Entry` in src-tauri/src/vocabulary.rs. */
type Word = { id: number; spoken: string | null; written: string; enabled: boolean };

export function VocabularyPage({ hidden }: { hidden: boolean }) {
  const words = useLive<Word[]>("vocabulary");
  const add = useRef<HTMLInputElement>(null);
  const [problem, setProblem] = useState<string>();
  const change = (command: string, args: Record<string, unknown>) =>
    invoke(command, args).then(() => setProblem(undefined), setProblem);

  const remove = (event: MouseEvent<HTMLButtonElement>, id: number) => {
    // This button goes away.
    const row = event.currentTarget.closest("li")!;
    const neighbor = row.nextElementSibling ?? row.previousElementSibling;
    (neighbor?.querySelector<HTMLButtonElement>(".delete") ?? add.current)?.focus();
    void change("delete_word", { id });
  };

  return (
    <Page
      title="Vocabulary"
      hidden={hidden}
      info={
        <Info label="the vocabulary">
          <p>
            For a name or term, leave “When RYM hears” empty. RYM then corrects only its capitals and
            hyphens. If RYM writes another word instead, enter that word there.
          </p>
        </Info>
      }
    >
      <div className="group">
        <Form first={add} />
        <div role="status">{problem && <p className="note">{problem}</p>}</div>
      </div>
      {words?.length === 0 && (
        <Empty title="No words yet">
          <p>Add a name, a term or an abbreviation, and RYM writes it your way.</p>
        </Empty>
      )}
      {words && words.length > 0 && (
        <div className="group">
          <ul className="entries" aria-label="Vocabulary, newest first">
            {words.map((word) => (
              <Entry
                key={word.id}
                word={word}
                enable={(enabled) => change("enable_word", { id: word.id, enabled })}
                remove={(event) => remove(event, word.id)}
              />
            ))}
          </ul>
          <Preview words={words} />
        </div>
      )}
    </Page>
  );
}

function Entry(props: {
  word: Word;
  enable: (enabled: boolean) => void;
  remove: (event: MouseEvent<HTMLButtonElement>) => void;
}) {
  const { word, enable, remove } = props;
  const [editing, setEditing] = useState(false);
  const first = useRef<HTMLInputElement>(null);
  const edit = useRef<HTMLButtonElement>(null);
  const edited = useRef(false);
  useEffect(() => {
    if (editing) first.current?.select();
    else if (edited.current) edit.current?.focus();
    edited.current = editing;
  }, [editing]);

  if (editing) {
    return (
      <li>
        <Form first={first} word={word} close={() => setEditing(false)} />
      </li>
    );
  }
  return (
    <li className="row">
      <label className="word">
        <input
          type="checkbox"
          checked={word.enabled}
          onChange={(event) => enable(event.target.checked)}
        />
        <span>
          {word.spoken !== null && (
            <span className="heard">
              <span className="spoken">When RYM hears </span>
              {word.spoken}
              <Arrow />
            </span>
          )}
          <strong id={`word-${word.id}`}>{word.written}</strong>
          {word.spoken === null && <p>{effect(word.written) ?? "Name or term"}</p>}
        </span>
      </label>
      <div className="actions">
        <button ref={edit} aria-describedby={`word-${word.id}`} onClick={() => setEditing(true)}>
          Edit
        </button>
        <button className="delete" aria-describedby={`word-${word.id}`} onClick={remove}>
          Delete
        </button>
      </div>
    </li>
  );
}

/** What a term does, so that you see it before “IT” changes every “it”. */
function effect(term: string) {
  const plain = term.toLowerCase();
  return plain === term ? null : `Changes every “${plain}” to “${term}”`;
}

/** Adds a word, or changes `word` and closes. */
function Form(props: { first: RefObject<HTMLInputElement | null>; word?: Word; close?: () => void }) {
  const { first, word, close } = props;
  const [written, setWritten] = useState(word?.written ?? "");
  const [spoken, setSpoken] = useState(word?.spoken ?? "");
  const [problem, setProblem] = useState<string>();
  const name = word ? `word-${word.id}` : "new-word";
  const warning = spoken.trim() ? null : effect(written.trim());

  const save = () =>
    invoke("save_word", { id: word?.id ?? null, spoken, written }).then(() => {
      if (close) return close();
      setWritten("");
      setSpoken("");
      setProblem(undefined);
      first.current?.focus();
    }, setProblem);

  return (
    <form
      aria-label={word ? `Edit ${word.written}` : "Add to the vocabulary"}
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
      onKeyDown={(event) => event.key === "Escape" && close?.()}
    >
      <div className="row">
        <div>
          <label htmlFor={`${name}-written`}>Write</label>
          <input
            ref={first}
            id={`${name}-written`}
            type="text"
            aria-describedby={`${name}-effect`}
            spellCheck={false}
            value={written}
            onChange={(event) => setWritten(event.target.value)}
          />
        </div>
        <div>
          <label htmlFor={`${name}-spoken`}>When RYM hears</label>
          <input
            id={`${name}-spoken`}
            type="text"
            placeholder="Optional"
            spellCheck={false}
            value={spoken}
            onChange={(event) => setSpoken(event.target.value)}
          />
        </div>
        <div className="actions">
          {close && (
            <button type="button" onClick={close}>
              Cancel
            </button>
          )}
          <button type="submit">{word ? "Save" : "Add"}</button>
        </div>
      </div>
      <div id={`${name}-effect`}>{warning && <p className="note">{warning}</p>}</div>
      <div role="status">{problem && <p className="note">{problem}</p>}</div>
    </form>
  );
}

/** Each change of the vocabulary gives new `words`, and with them a new result. */
function Preview({ words }: { words: Word[] }) {
  const [text, setText] = useState("");
  const [result, setResult] = useState("");
  useEffect(() => {
    let current = true;
    void invoke<string>("preview_vocabulary", { text }).then((written) => current && setResult(written));
    return () => void (current = false);
  }, [words, text]);
  return (
    <div className="row">
      <div>
        <label htmlFor="try-vocabulary">Try a sentence</label>
        <input
          id="try-vocabulary"
          type="text"
          spellCheck={false}
          value={text}
          onChange={(event) => setText(event.target.value)}
        />
        <div role="status">{text.trim() && <p>RYM writes: {result}</p>}</div>
      </div>
    </div>
  );
}
