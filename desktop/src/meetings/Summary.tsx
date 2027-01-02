import { invoke } from "@tauri-apps/api/core";
import { type KeyboardEvent, memo, useEffect, useMemo, useRef, useState } from "react";
import type { SavedMeeting } from "../archive";
import { hasModel, useModels } from "../models";
import { clock } from "../sound";
import type { Segment } from "../speakers";
import {
  type Claim,
  type Edit,
  type Instructions,
  type Kind,
  useSummary,
  type Version,
  type Words,
} from "../summary";
import { useShare } from "./ShareDialog";
import { computer } from "../system";

type Props = {
  meeting: SavedMeeting;
  segments: Segment[];
  /** Shows a segment of the transcript, and how to come back to `link`. */
  follow: (segment: number, link: HTMLElement) => void;
};

const groups: { kind: Kind; title: string; one: string; none: string }[] = [
  { kind: "overview", title: "Overview", one: "Point", none: "There is no overview." },
  { kind: "decision", title: "Decisions", one: "Decision", none: "RYM found no decisions." },
  { kind: "task", title: "Tasks", one: "Task", none: "RYM found no tasks." },
];

/** What the language model wrote about the meeting, with links to what was said, for the user to correct. */
export const Summary = memo(function Summary({ meeting, segments, follow }: Props) {
  const { id, summed, state, speakers } = meeting;
  const { summary, problem } = useSummary(id);
  const models = useModels();
  const [news, setNews] = useState<string>();
  /** The one that the user took out last. */
  const [removed, setRemoved] = useState<{ version: number; item: number }>();
  const [showsNext, setShowsNext] = useState(false);
  const undo = useRef<HTMLButtonElement>(null);
  useEffect(() => undo.current?.focus(), [removed]);
  /** Has the keyboard when the button that was pressed goes away. */
  const heading = useRef<HTMLHeadingElement>(null);
  const stay = () => heading.current?.focus();
  const places = useMemo(() => new Map(segments.map((segment) => [segment.id, segment])), [segments]);

  const { current = null, next = null, ready = false } = summary ?? {};
  const shown = showsNext && next ? next : current;
  const isWriting = summed !== null;
  // Only one job at a time works on a meeting.
  const isBusy = isWriting || speakers.heard !== null || state === "processing" || state === "recording";
  const canWrite = ready && !isBusy && models !== undefined && hasModel(models, "formatting");

  const write = () => {
    stay();
    setNews(undefined);
    void invoke("write_summary", { id });
  };
  const change = async (edit: Edit) => {
    await invoke("edit_summary", { id, version: current?.id, edit });
    setNews(undefined);
    setRemoved(
      edit.action === "remove" && current ? { version: current.id, item: edit.item } : undefined,
    );
  };
  const choose = (choice: "use" | "discard") => {
    stay();
    setShowsNext(false);
    setRemoved(undefined);
    void invoke("choose_summary", { id, version: next?.id, choice }).then(() => setNews(undefined), setNews);
  };
  const cancel = () => {
    stay();
    void invoke("cancel_summary", { id });
  };
  const restore = (item: number) => {
    stay();
    void change({ action: "restore", item }).catch(setNews);
  };
  const save = () =>
    void invoke<boolean>("export_summary", { id }).then(
      (saved) => setNews(saved ? "Exported" : undefined),
      setNews,
    );

  const { share, dialog } = useShare(id, setNews);

  if (!shown && !ready && !isWriting && !problem) return null;
  return (
    <>
      <section aria-labelledby="summary" className="summary">
        <h2 id="summary" ref={heading} tabIndex={-1}>
          Summary
        </h2>
        {isWriting && (
          <div className="writing">
            <p role="status">
              {summed < 1
                ? `RYM reads the transcript: ${Math.floor(summed * 100)}%`
                : "RYM writes the overview."}
            </p>
            <progress aria-label="Summed up" value={summed} max={1} />
            <button onClick={cancel}>Cancel</button>
          </div>
        )}
        {!shown && !isWriting && canWrite && (
          <p>
            The language model on {computer} can write a summary with the decisions and the tasks, and
            links to what was said. This can take some minutes.
          </p>
        )}
        {ready && !isWriting && models && !hasModel(models, "formatting") && (
          <p>To write a summary, RYM needs a language model. Choose one in Settings.</p>
        )}
        {next && current && (
          <div className="next" role="group" aria-label="New summary">
            <p role="status">
              {`RYM has written a new summary. The one that you have stays until you choose.${
                current.edited ? " It has your changes, and the new one does not." : ""
              }`}
            </p>
            <div className="actions below">
              <button onClick={() => setShowsNext(!showsNext)}>
                {showsNext ? "Show Current Summary" : "Show New Summary"}
              </button>
              <button onClick={() => choose("use")}>Use New Summary</button>
              <button onClick={() => choose("discard")}>Keep Current Summary</button>
            </div>
          </div>
        )}
        <div role="status">
          {[problem, !isWriting && summary?.problem, news].map(
            (text) => text && <p key={text}>{text}</p>,
          )}
          {removed && removed.version === current?.id && (
            <p>
              {"Removed. "}
              <button ref={undo} onClick={() => restore(removed.item)}>
                Undo
              </button>
            </p>
          )}
        </div>
        {shown && summary && (
          <>
            {shown.notices.map((notice) => (
              <p key={notice} className="notice">
                {notice}
              </p>
            ))}
            <p>{summary.caution}</p>
            {groups.map((group) => (
              <Group
                key={`${shown.id} ${group.kind}`}
                {...{ group, places, follow }}
                version={shown}
                change={shown === current ? change : undefined}
                tell={setNews}
              />
            ))}
          </>
        )}
        <div className="actions below">
          {canWrite && (
            <button onClick={write}>
              {current ? "Write New Summary" : summary?.problem ? "Try Again" : "Write Summary"}
            </button>
          )}
          {current && !showsNext && (
            <>
              <button onClick={save}>Export Summary…</button>
              <button onClick={() => share({ kind: "summary" })}>Share Summary…</button>
            </>
          )}
        </div>
        {(canWrite || isWriting) && <Instruct />}
      </section>
      {dialog}
    </>
  );
});

function Group(props: {
  group: (typeof groups)[number];
  version: Version;
  places: Map<number, Segment>;
  follow: Props["follow"];
  /** Not for a summary that the user has not accepted. */
  change?: (edit: Edit) => Promise<void>;
  tell: (problem: string) => void;
}) {
  const { group, version, places, follow, change, tell } = props;
  const { kind, title, one, none } = group;
  /** The item that the user edits, or a new one. */
  const [edited, setEdited] = useState<number | "new">();
  const buttons = useRef(new Map<number | "new", HTMLButtonElement | null>());
  const button = (id: number | "new") => (button: HTMLButtonElement | null) =>
    void buttons.current.set(id, button);
  /** The keyboard goes back to where it was. */
  const last = useRef<number | "new">(undefined);
  useEffect(() => {
    if (edited === undefined && last.current !== undefined) buttons.current.get(last.current)?.focus();
    last.current = edited;
  }, [edited]);

  const items = version.items.filter((item) => item.kind === kind);
  const form = (item?: Claim) => (
    <Form
      {...{ kind, one, item }}
      close={() => setEdited(undefined)}
      save={async (words) => {
        await change?.(
          item ? { action: "change", item: item.id, words } : { action: "add", kind, words },
        );
        setEdited(undefined);
      }}
    />
  );
  return (
    <>
      <h3>{title}</h3>
      {items.length === 0 && edited !== "new" && <p>{none}</p>}
      <ul role="list" aria-label={title} className="claims">
        {items.map((item) => (
          <li key={item.id}>
            {edited === item.id ? (
              form(item)
            ) : (
              <>
                <div>
                  <p className="claim">{item.text}</p>
                  {kind === "task" && (
                    <p>{`Owner: ${item.owner ?? "not specified"}. Due: ${item.due ?? "not specified"}.`}</p>
                  )}
                  <Sources sources={item.sources} {...{ places, follow }} />
                  {item.doubts.length > 0 && <p className="doubt">{item.doubts.join(" ")}</p>}
                  {item.by !== "model" && (
                    <p>{item.by === "user" ? "You added this." : "You changed this."}</p>
                  )}
                </div>
                {change && (
                  <div className="actions">
                    <button
                      ref={button(item.id)}
                      aria-label={`Edit: ${item.text}`}
                      onClick={() => setEdited(item.id)}
                    >
                      Edit
                    </button>
                    <button
                      aria-label={`Remove: ${item.text}`}
                      onClick={() => void change({ action: "remove", item: item.id }).catch(tell)}
                    >
                      Remove
                    </button>
                  </div>
                )}
              </>
            )}
          </li>
        ))}
        {edited === "new" && <li>{form()}</li>}
      </ul>
      {change && edited !== "new" && (
        <button ref={button("new")} className="add" onClick={() => setEdited("new")}>
          {`Add ${one}`}
        </button>
      )}
    </>
  );
}

/** The times of what a claim is from. */
function Sources(props: {
  sources: number[];
  places: Map<number, Segment>;
  follow: Props["follow"];
}) {
  const found = props.sources.flatMap((id) => props.places.get(id) ?? []);
  if (found.length === 0) return null;
  return (
    <ul role="list" aria-label="Said at" className="sources">
      {found.map(({ id, start, text }) => (
        <li key={id}>
          <button
            title={text}
            aria-label={`Go to ${clock(start)} in the transcript`}
            onClick={({ currentTarget }) => props.follow(id, currentTarget)}
          >
            {clock(start)}
          </button>
        </li>
      ))}
    </ul>
  );
}

function Form(props: {
  kind: Kind;
  one: string;
  item?: Claim;
  /** Rejects with what to tell the user. */
  save: (words: Words) => Promise<void>;
  close: () => void;
}) {
  const { kind, one, item, save, close } = props;
  const [words, setWords] = useState<Words>({
    text: item?.text ?? "",
    owner: item?.owner ?? "",
    due: item?.due ?? "",
  });
  const [problem, setProblem] = useState<string>();
  const field = (name: keyof Words) => ({
    value: words[name],
    onChange: ({ target }: { target: { value: string } }) =>
      setWords({ ...words, [name]: target.value }),
  });
  const keys = (event: KeyboardEvent) => {
    if (event.key === "Escape" && !event.nativeEvent.isComposing) close();
  };
  return (
    <form
      onKeyDown={keys}
      onSubmit={(event) => {
        event.preventDefault();
        void save(words).catch(setProblem);
      }}
    >
      <label>
        {one}
        <textarea autoFocus rows={3} maxLength={2000} {...field("text")} />
      </label>
      {kind === "task" && (
        <div className="details">
          <label>
            Owner
            <input type="text" maxLength={200} placeholder="Not specified" {...field("owner")} />
          </label>
          <label>
            Due
            <input type="text" maxLength={200} placeholder="Not specified" {...field("due")} />
          </label>
        </div>
      )}
      <p role="status">{problem}</p>
      <div className="actions">
        <button type="submit" aria-disabled={!words.text.trim()}>
          Save
        </button>
        <button type="button" onClick={close}>
          Cancel
        </button>
      </div>
    </form>
  );
}

/** What the user wants to read in every summary. */
function Instruct() {
  const [saved, setSaved] = useState<Instructions>();
  const [text, setText] = useState("");
  const [news, setNews] = useState<string>();
  const show = (instructions: Instructions) => {
    setSaved(instructions);
    setText(instructions.text);
  };
  useEffect(() => void invoke<Instructions>("summary_instructions").then(show), []);
  const save = (text: string) =>
    void invoke<Instructions>("save_summary_instructions", { text }).then((instructions) => {
      show(instructions);
      setNews("Saved. The next summary uses them.");
    }, setNews);
  return (
    <details>
      <summary>Instructions</summary>
      <label>
        What the overview is about, in every meeting
        <textarea
          rows={4}
          maxLength={2000}
          value={text}
          onChange={({ target }) => {
            setText(target.value);
            setNews(undefined);
          }}
        />
      </label>
      <p>
        RYM always lists the decisions and the tasks too. If you ask for one thing only, such as the
        risks, the overview can still have other points.
      </p>
      <div className="actions below">
        <button aria-disabled={text.trim() === saved?.text} onClick={() => save(text)}>
          Save Instructions
        </button>
        {saved && !saved.original && <button onClick={() => save("")}>Use Instructions of RYM</button>}
      </div>
      <p role="status">{news}</p>
    </details>
  );
}
