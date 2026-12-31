import { invoke } from "@tauri-apps/api/core";
import { type MouseEvent, useEffect, useRef, useState } from "react";
import { useLive } from "../live";

/** Mirrors `View` in src-tauri/src/history.rs. */
type History = {
  enabled: boolean;
  path: string;
  saved: boolean;
  problem: string | null;
};

/** Mirrors `Entry` in src-tauri/src/history/database.rs. */
type Entry = { time: number; text: string; original: string | null };

const PAGE = 50;

export function HistorySection() {
  const history = useLive<History>("history");
  const toggle = useRef<HTMLInputElement>(null);
  return (
    <section aria-labelledby="history">
      <h2 id="history">History</h2>
      {history && (
        <div className="group">
          <div className="row">
            <div>
              <label htmlFor="save-history">
                <strong>Save dictations</strong>
              </label>
              <div id="history-use">
                <p>
                  RYM keeps the text and time of each finished dictation on this Mac, even if the
                  paste failed. If your vocabulary or a mode changed the text, it also keeps what RYM
                  heard. It never saves the audio.
                </p>
                <p>Saves to {history.path}</p>
              </div>
              <div role="status">{history.problem && <p>{history.problem}</p>}</div>
            </div>
            <input
              ref={toggle}
              id="save-history"
              type="checkbox"
              aria-describedby="history-use"
              checked={history.enabled}
              onChange={(event) => invoke("enable_history", { enabled: event.target.checked })}
            />
          </div>
          {history.saved && (
            <Dictations history={history} focusOutside={() => toggle.current?.focus()} />
          )}
        </div>
      )}
    </section>
  );
}

/** Each change of the history gives a new `history`, and with it a new search. */
function Dictations(props: { history: History; focusOutside: () => void }) {
  const { history, focusOutside } = props;
  const [query, setQuery] = useState("");
  const [limit, setLimit] = useState(PAGE);
  const [entries, setEntries] = useState<Entry[]>();
  const [problem, setProblem] = useState<string>();
  const search = useRef<HTMLInputElement>(null);

  useEffect(() => {
    let current = true;
    // One more shows whether there are more.
    invoke<Entry[]>("search_history", { query, limit: limit + 1 }).then(
      (found) => {
        if (!current) return;
        setEntries(found);
        setProblem(undefined);
      },
      (error: string) => {
        if (!current) return;
        setEntries([]);
        setProblem(error);
      },
    );
    return () => void (current = false);
  }, [history, query, limit]);

  const remove = (event: MouseEvent<HTMLButtonElement>, time: number) => {
    // This button goes away.
    const row = event.currentTarget.closest("li")!;
    const neighbor = row.nextElementSibling ?? row.previousElementSibling;
    const next = neighbor?.querySelector<HTMLButtonElement>(".delete");
    if (next) next.focus();
    else if (query.trim()) search.current?.focus();
    else focusOutside();
    void invoke("delete_dictation", { time });
  };

  return (
    <>
      <div className="row">
        <div>
          <label htmlFor="search-history">Search dictations</label>
          <input
            ref={search}
            id="search-history"
            type="search"
            value={query}
            onChange={(event) => {
              setQuery(event.target.value);
              setLimit(PAGE);
            }}
          />
          <div role="status">
            {problem ? (
              <p>{problem}</p>
            ) : (
              entries && query.trim() && <p>{count(entries.length, limit)}</p>
            )}
          </div>
        </div>
        <button className="beside-field" onClick={() => invoke("clear_history")}>
          Clear History…
        </button>
      </div>
      {entries && entries.length > 0 && (
        <ul className="entries" aria-label="Dictations, newest first">
          {entries.slice(0, limit).map((entry) => (
            <li key={entry.time} className="row">
              <div>
                <time id={`time-${entry.time}`} dateTime={new Date(entry.time).toISOString()}>
                  {dates.format(entry.time)}
                </time>
                <p id={`text-${entry.time}`}>{entry.text}</p>
              </div>
              <div className="actions">
                <Copy label="Copy" text={entry.text} time={entry.time} />
                <button
                  className="delete"
                  aria-describedby={`time-${entry.time} text-${entry.time}`}
                  onClick={(event) => remove(event, entry.time)}
                >
                  Delete
                </button>
                {entry.original && (
                  <Copy label="Copy Transcript" text={entry.original} time={entry.time} />
                )}
              </div>
            </li>
          ))}
        </ul>
      )}
      {entries && entries.length > limit && (
        <div className="row">
          <button onClick={() => setLimit(limit + PAGE)}>Show More</button>
        </div>
      )}
    </>
  );
}

function Copy({ label, text, time }: { label: string; text: string; time: number }) {
  const [result, setResult] = useState<"Copied" | "Not copied">();
  useEffect(() => {
    if (!result) return;
    const timer = setTimeout(() => setResult(undefined), 2000);
    return () => clearTimeout(timer);
  }, [result]);
  return (
    <>
      <span role="status" className="spoken">
        {result}
      </span>
      <button
        className="copy"
        aria-describedby={`time-${time} text-${time}`}
        onClick={() =>
          navigator.clipboard.writeText(text).then(
            () => setResult("Copied"),
            () => setResult("Not copied"),
          )
        }
      >
        {result ?? label}
      </button>
    </>
  );
}

function count(found: number, limit: number) {
  if (found === 0) return "No dictation has these words.";
  if (found > limit) return `More than ${limit} dictations`;
  return found === 1 ? "1 dictation" : `${found} dictations`;
}

const dates = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
