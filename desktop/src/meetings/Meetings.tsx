import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { type Archive, type SavedMeeting, useArchive } from "../archive";
import { clock } from "../sound";
import { Marked } from "./Marked";
import { type Handle, Review } from "./Review";
import { brief, dates } from "./state";
import { excerpt } from "./words";

/** Mirrors `Found` in src-tauri/src/review.rs. */
type Found = {
  meeting: number;
  segments: number[];
  first: { start: number; speaker: string | null; text: string } | null;
};
type Search = { query: string; found?: Found[]; problem?: string };

/** The list of meetings, and the one that the user reads. */
export function Meetings() {
  const archive = useArchive();
  const [query, setQuery] = useState("");
  const search = useSearch(query.trim(), archive);
  const [chosen, setChosen] = useState<number>();
  const review = useRef<Handle>(null);
  const field = useRef<HTMLInputElement>(null);
  const meetings = archive?.meetings ?? [];

  // One that waits for a decision, or else the newest. It stays the same when another one begins.
  const first = meetings.find(({ state }) => state === "interrupted") ?? meetings[0];
  if (chosen === undefined && first) setChosen(first.id);

  useEffect(() => {
    const find = (event: globalThis.KeyboardEvent) => {
      if (!event.metaKey || event.key !== "f") return;
      event.preventDefault();
      field.current?.select();
    };
    addEventListener("keydown", find);
    return () => removeEventListener("keydown", find);
  }, []);

  const hits = new Map(search?.found?.map((found) => [found.meeting, found]));
  const listed = search?.found ? meetings.filter(({ id }) => hits.has(id)) : meetings;
  const meeting = meetings.find(({ id }) => id === chosen);

  const next = (by: 1 | -1) => {
    // What is there still belongs to the words from before.
    if (search?.query !== query.trim()) return;
    const other =
      listed.find(({ id }) => hits.get(id)?.segments.length) ??
      // Only the title of these has the words.
      (chosen !== undefined && hits.has(chosen) ? undefined : listed[0]);
    if (chosen !== undefined && hits.get(chosen)?.segments.length) review.current?.step(by);
    else if (other) setChosen(other.id);
  };

  return (
    <>
      <nav aria-label="Meetings">
        <div className="search">
          <input
            ref={field}
            type="search"
            aria-label="Search meetings"
            placeholder="Search meetings"
            value={query}
            onChange={({ target }) => setQuery(target.value)}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing) return;
              if (event.key === "Escape") setQuery("");
              if (event.key !== "Enter") return;
              event.preventDefault();
              next(event.shiftKey ? -1 : 1);
            }}
          />
          <div role="status">
            <p>{search && (search.problem ?? count(listed.length))}</p>
          </div>
        </div>
        {archive?.problem && <p role="status">{archive.problem}</p>}
        {archive && meetings.length === 0 && (
          <p>No meetings yet. To record one, choose Start Meeting in the menu of RYM.</p>
        )}
        <List
          {...{ meetings: listed, chosen, choose: setChosen, hits }}
          query={search?.query ?? ""}
        />
      </nav>
      {archive && meeting && (
        <Review
          key={meeting.id}
          ref={review}
          {...{ archive, meeting }}
          query={search?.found ? search.query : ""}
          hits={hits.get(meeting.id)?.segments}
        />
      )}
      {archive && !meeting && chosen !== undefined && <Deleted />}
    </>
  );
}

/** The focus was on something of the meeting that is gone. */
function Deleted() {
  const text = useRef<HTMLParagraphElement>(null);
  useEffect(() => text.current?.focus(), []);
  return (
    <main className="gone">
      <p ref={text} tabIndex={-1}>
        This meeting was deleted.
      </p>
    </main>
  );
}

function List(props: {
  meetings: SavedMeeting[];
  chosen?: number;
  choose: (meeting: number) => void;
  query: string;
  hits: Map<number, Found>;
}) {
  const { meetings, chosen, choose, query, hits } = props;
  // The list is one stop for Tab, and the arrow keys go through it.
  const stop = meetings.some(({ id }) => id === chosen) ? chosen : meetings[0]?.id;
  const go = (event: KeyboardEvent<HTMLUListElement>) => {
    const by = { ArrowUp: -1, ArrowDown: 1 }[event.key];
    const buttons = [...event.currentTarget.querySelectorAll("button")];
    const next = by && buttons[buttons.indexOf(event.target as HTMLButtonElement) + by];
    if (!next) return;
    event.preventDefault();
    next.focus();
    next.click();
  };
  return (
    <ul role="list" aria-label="Meetings, newest first" onKeyDown={go}>
      {meetings.map((meeting) => {
        const { id, title, seconds } = meeting;
        const found = hits.get(id);
        return (
          <li key={id}>
            <button
              aria-current={id === chosen}
              tabIndex={id === stop ? 0 : -1}
              onClick={({ currentTarget }) => {
                choose(id);
                // WebKit does not, and then the arrow keys would do nothing.
                currentTarget.focus();
              }}
            >
              <strong>
                <Marked text={title} query={query} />{" "}
              </strong>
              <span>
                <time dateTime={new Date(id).toISOString()}>{dates.format(id)}</time>
                {`, ${clock(seconds)} `}
              </span>
              <span>{brief(meeting)} </span>
              {found?.first && (
                <span className="quote">
                  {`${matches(found.segments.length)}. ${clock(found.first.start)} `}
                  {found.first.speaker && (
                    <>
                      <Marked text={found.first.speaker} query={query} />
                      {": "}
                    </>
                  )}
                  <Marked text={excerpt(found.first.text, query)} query={query} />
                </span>
              )}
            </button>
          </li>
        );
      })}
    </ul>
  );
}

/** What the last search found. It is repeated whenever a meeting changes. */
function useSearch(query: string, archive?: Archive) {
  const [search, setSearch] = useState<Search>();
  const [changes, setChanges] = useState(0);
  useEffect(() => {
    const unlisten = listen("speakers", () => setChanges((changes) => changes + 1));
    return () => void unlisten.then((stop) => stop());
  }, []);
  useEffect(() => {
    if (!query) return setSearch(undefined);
    let current = true;
    const set = (search: Search) => current && setSearch(search);
    const timer = setTimeout(() => {
      invoke<Found[]>("search_meetings", { query }).then(
        (found) => set({ query, found }),
        (problem: string) => set({ query, problem }),
      );
    }, 100);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [query, archive, changes]);
  return query ? search : undefined;
}

function count(meetings: number) {
  if (meetings === 0) return "No meeting has these words.";
  return meetings === 1 ? "1 meeting" : `${meetings} meetings`;
}

const matches = (count: number) => (count === 1 ? "1 match" : `${count} matches`);
