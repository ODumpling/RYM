import { invoke } from "@tauri-apps/api/core";
import { Fragment, type MouseEvent, useEffect, useRef, useState } from "react";
import { Empty } from "../app/Page";
import { Info } from "../app/Info";
import { Copy } from "../Copy";
import { useLive } from "../live";
import { computer } from "../system";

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

/** In Settings: whether RYM saves them. */
export function HistorySettings() {
  const history = useLive<History>("history");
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
              <Info label="saved dictations">
                <p>
                  RYM saves a dictation even if the paste failed. If your vocabulary or a mode changed
                  the text, it also keeps what RYM heard.
                </p>
                <p>Saves to {history.path}</p>
              </Info>
              <p id="history-use">
                RYM keeps the text and time of each finished dictation on {computer}. It never saves the
                audio.
              </p>
              <div role="status">{history.problem && <p>{history.problem}</p>}</div>
            </div>
            <input
              id="save-history"
              type="checkbox"
              aria-describedby="history-use"
              checked={history.enabled}
              onChange={(event) => invoke("enable_history", { enabled: event.target.checked })}
            />
          </div>
        </div>
      )}
    </section>
  );
}

/** At Home: the saved ones. */
export function HistorySection() {
  const history = useLive<History>("history");
  const heading = useRef<HTMLHeadingElement>(null);
  return (
    <section aria-labelledby="dictations">
      <h2 id="dictations" ref={heading} tabIndex={-1}>
        Dictations
      </h2>
      <div role="status">{history?.problem && <p>{history.problem}</p>}</div>
      {history?.saved && (
        <Dictations history={history} focusOutside={() => heading.current?.focus()} />
      )}
      {history && !history.saved && (
        <Empty title={history.enabled ? "No dictations yet" : "RYM does not save your dictations"}>
          <p>
            {history.enabled
              ? "The next one that you finish is here to read, search and copy."
              : `If you want that, it keeps their text and time on ${computer}. It never saves the audio.`}
          </p>
          {!history.enabled && (
            <button
              onClick={() => {
                // This button goes away.
                heading.current?.focus();
                void invoke("enable_history", { enabled: true });
              }}
            >
              Save Dictations
            </button>
          )}
        </Empty>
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
  const list = useRef<HTMLDivElement>(null);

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
    const buttons = [...list.current!.querySelectorAll<HTMLButtonElement>(".delete")];
    const index = buttons.indexOf(event.currentTarget);
    const next = buttons[index + 1] ?? buttons[index - 1];
    if (next) next.focus();
    else if (query.trim()) search.current?.focus();
    else focusOutside();
    void invoke("delete_dictation", { time });
  };

  return (
    <>
      <div className="find">
        <input
          ref={search}
          type="search"
          aria-label="Search dictations"
          placeholder="Search dictations"
          value={query}
          onChange={(event) => {
            setQuery(event.target.value);
            setLimit(PAGE);
          }}
        />
        <button onClick={() => invoke("clear_history")}>Clear History…</button>
      </div>
      <div role="status">
        {problem ? (
          <p>{problem}</p>
        ) : (
          entries && query.trim() && <p>{count(entries.length, limit)}</p>
        )}
      </div>
      <div ref={list}>
        {days(entries?.slice(0, limit) ?? []).map(({ day, entries }) => (
          <Fragment key={day}>
            <h3 id={`day-${day}`}>{dayName(day)}</h3>
            <ul className="cards" aria-labelledby={`day-${day}`}>
              {entries.map((entry) => (
                <Dictation
                  key={entry.time}
                  entry={entry}
                  remove={(event) => remove(event, entry.time)}
                />
              ))}
            </ul>
          </Fragment>
        ))}
      </div>
      {entries && entries.length > limit && (
        <button onClick={() => setLimit(limit + PAGE)}>Show More</button>
      )}
    </>
  );
}

function Dictation(props: {
  entry: Entry;
  remove: (event: MouseEvent<HTMLButtonElement>) => void;
}) {
  const { entry, remove } = props;
  const { time, text, original } = entry;
  const [open, setOpen] = useState(false);
  const isLong = text.length > 240 || text.split("\n").length > 3;
  return (
    <li>
      <p id={`text-${time}`} className={isLong && !open ? "text short" : "text"}>
        {text}
      </p>
      <div className="about">
        <time id={`time-${time}`} dateTime={new Date(time).toISOString()}>
          {times.format(time)}
        </time>
        {isLong && (
          <button
            className="link"
            aria-expanded={open}
            aria-describedby={describedBy(entry)}
            onClick={() => setOpen(!open)}
          >
            {open ? "Show Less" : "Show All"}
          </button>
        )}
        <div className="actions">
          {original && (
            <Copy label="Copy Transcript" text={original} describedBy={describedBy(entry)} />
          )}
          <Copy label="Copy" text={text} describedBy={describedBy(entry)} />
          <button className="delete" aria-describedby={describedBy(entry)} onClick={remove}>
            Delete
          </button>
        </div>
      </div>
    </li>
  );
}

/** Groups what is sorted by time. A day is the time at which it began. */
function days(entries: Entry[]) {
  const days: { day: number; entries: Entry[] }[] = [];
  for (const entry of entries) {
    const day = new Date(entry.time).setHours(0, 0, 0, 0);
    const last = days.at(-1);
    if (last?.day === day) last.entries.push(entry);
    else days.push({ day, entries: [entry] });
  }
  return days;
}

function dayName(day: number) {
  const today = new Date();
  if (day === today.setHours(0, 0, 0, 0)) return "Today";
  if (day === today.setDate(today.getDate() - 1)) return "Yesterday";
  return dates.format(day);
}

const describedBy = ({ time }: Entry) => `time-${time} text-${time}`;

function count(found: number, limit: number) {
  if (found === 0) return "No dictation has these words.";
  if (found > limit) return `More than ${limit} dictations`;
  return found === 1 ? "1 dictation" : `${found} dictations`;
}

const dates = new Intl.DateTimeFormat(undefined, { dateStyle: "full" });
const times = new Intl.DateTimeFormat(undefined, { timeStyle: "short" });
