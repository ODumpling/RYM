import { invoke } from "@tauri-apps/api/core";
import { type Ref, useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState } from "react";
import type { Archive, SavedMeeting } from "../archive";
import { useMeeting } from "../meeting";
import { type Preview, previewShare } from "../sharing";
import { clock } from "../sound";
import { People } from "../SpeakerEditor";
import { type Edit, editSpeakers, useSpeakers } from "../speakers";
import { About } from "./About";
import { Lines, row } from "./Lines";
import { ShareDialog } from "./ShareDialog";
import { Summary } from "./Summary";
import { usePlayer } from "./usePlayer";

export type Handle = {
  /** Goes to the next or the last match of the search. */
  step: (by: 1 | -1) => void;
};

type Props = {
  archive: Archive;
  meeting: SavedMeeting;
  /** What `hits` are for, or nothing without a search. */
  query: string;
  /** The segments that the search found, in the order of the transcript. */
  hits?: number[];
  ref: Ref<Handle>;
};

const none: number[] = [];

/** One meeting: about it, its speakers, and its transcript. */
export function Review({ archive, meeting, query, hits = none, ref }: Props) {
  const { id, seconds, audio, state } = meeting;
  const { speakers, problem } = useSpeakers(id);
  const segments = speakers?.segments ?? none;
  const order = useMemo(
    () => new Map(speakers?.segments.map(({ id }, index) => [id, index])),
    [speakers],
  );
  const [news, setNews] = useState<string>();
  /** The segment that the keyboard is at, and the other end of the selection, if there is one. */
  const [current, setCurrent] = useState<number>();
  const [anchor, setAnchor] = useState<number>();
  const [times, setTimes] = useState(true);
  const [names, setNames] = useState(true);

  const change = useCallback(
    (edit: Edit) => void editSpeakers(id, edit).then(() => setNews(undefined), setNews),
    [id],
  );

  /** Shows a segment of the transcript. Whatever refers to one can use this. */
  const jump = useCallback((segment: number) => {
    setCurrent(segment);
    setAnchor(undefined);
    row(segment)?.scrollIntoView({ block: "center" });
  }, []);

  /** The link in the summary that the user came from. */
  const [link, setLink] = useState<HTMLElement>();
  const follow = useCallback(
    (segment: number, link: HTMLElement) => {
      jump(segment);
      setLink(link);
      row(segment)?.querySelector("button")?.focus({ preventScroll: true });
    },
    [jump],
  );
  const goBack = () => {
    link?.scrollIntoView({ block: "center" });
    link?.focus({ preventScroll: true });
    setLink(undefined);
  };

  // MARK: Search

  const place = (segment?: number) => (segment === undefined ? -1 : (order.get(segment) ?? -1));
  const step = (by: 1 | -1) => {
    const at = place(current);
    const next =
      by > 0
        ? (hits.find((hit) => place(hit) > at) ?? hits[0])
        : (hits.findLast((hit) => place(hit) < at) ?? hits.at(-1));
    if (next !== undefined) jump(next);
  };
  useImperativeHandle(ref, () => ({ step }));

  // Only once for each search, and not again when the transcript or the names change.
  const shown = useRef("");
  useEffect(() => {
    if (!query) shown.current = "";
    if (!query || !speakers || shown.current === query) return;
    shown.current = query;
    if (hits[0] !== undefined && !hits.includes(current ?? -1)) jump(hits[0]);
  }, [query, hits, speakers, current, jump]);

  // MARK: Playback

  // The meeting that records now would have the sound of this one in it.
  const live = useMeeting();
  const records =
    live?.stage !== "idle" || archive.meetings.some(({ state }) => state === "recording");
  const canPlay = audio > 0 && !records;
  const pauses = useMemo(() => speakers?.notes.filter(({ paused }) => paused) ?? [], [speakers]);
  const player = usePlayer({ id, length: seconds, pauses, canPlay, tell: setNews });
  const playing = player.isPlaying
    ? speakers?.segments.findLast(({ start }) => start <= player.position)?.id
    : undefined;
  const follows = useRef<number>(undefined);
  useEffect(() => {
    const last = follows.current;
    follows.current = playing;
    // Who scrolled away wants to read something else.
    if (playing !== undefined && (last === undefined || isInSight(last)))
      row(playing)?.scrollIntoView({ block: "nearest" });
  }, [playing]);
  const { play } = player;
  const playFrom = useCallback(
    (segment: number) => {
      const start = speakers?.segments.find(({ id }) => id === segment)?.start;
      if (canPlay && start !== undefined) play(start);
    },
    [speakers, canPlay, play],
  );

  // MARK: Copy and export

  const ends = anchor === undefined || current === undefined ? undefined : [anchor, current];
  ends?.sort((a, b) => place(a) - place(b));
  const [first, last] = ends ?? [];
  const selected = ends ? place(last) - place(first) + 1 : 0;
  const style = (format: "plain" | "markdown") => ({ format, times, speakers: names });
  const copy = (part: number[] | null) =>
    void invoke("copy_meeting", { id, part, style: style("plain") }).then(
      () => setNews("Copied"),
      setNews,
    );
  const save = (format: "plain" | "markdown") =>
    void invoke<boolean>("export_meeting", { id, style: style(format) }).then(
      (saved) => setNews(saved ? "Exported" : undefined),
      setNews,
    );
  const [preview, setPreview] = useState<Preview>();
  const share = () =>
    ends
      ? void previewShare(id, ends, names).then(setPreview, setNews)
      : setNews("Select the lines to share first. Click the time of one, then Shift-click the time of another.");
  const select = useCallback((from: number | undefined, to: number) => {
    setAnchor(from);
    setCurrent(to);
  }, []);

  const at = hits.indexOf(current ?? -1);
  const isEmpty = speakers && segments.length === 0;
  return (
    <main>
      <About {...{ meeting, keepAudio: archive.keepAudio, tell: setNews }} />
      {speakers && speakers.people.length > 0 && (
        <details>
          <summary>
            {`Speakers: ${new Intl.ListFormat("en").format(speakers.people.map(({ title }) => title))}`}
          </summary>
          <People people={speakers.people} change={change} />
        </details>
      )}
      {speakers && <Summary {...{ meeting, segments: speakers.segments, follow }} />}
      <section aria-labelledby="transcript">
        <h2 id="transcript">Transcript</h2>
        <div className="tools">
          {link?.isConnected && (
            <div>
              <button onClick={goBack}>Back to Summary</button>
            </div>
          )}
          {canPlay && (
            <div>
              <button onClick={() => (player.isPlaying ? player.stop() : player.play())}>
                {player.isPlaying ? "Pause" : "Play"}
              </button>
              <input
                type="range"
                aria-label="Position"
                aria-valuetext={clock(player.position)}
                max={seconds}
                step={1}
                value={player.position}
                onChange={({ target }) => {
                  const position = Number(target.value);
                  player.seek(position);
                  const there = speakers?.segments.findLast(({ start }) => start <= position);
                  if (there) jump(there.id);
                }}
                onPointerUp={player.seeked}
                onKeyUp={player.seeked}
              />
              <span className="numbers">{`${clock(player.position)} of ${clock(seconds)}`}</span>
            </div>
          )}
          {live && records && audio > 0 && state !== "recording" && (
            <p>RYM plays nothing while a meeting records, because the recording would have it too.</p>
          )}
          {query && (
            <div>
              <p role="status">
                {hits.length === 0
                  ? "No match in this transcript"
                  : `${at < 0 ? "" : `${at + 1} of `}${hits.length} ${hits.length === 1 ? "match" : "matches"}`}
              </p>
              <button aria-disabled={hits.length === 0} onClick={() => step(-1)}>
                Previous
              </button>
              <button aria-disabled={hits.length === 0} onClick={() => step(1)}>
                Next
              </button>
            </div>
          )}
          {speakers && segments.length + speakers.notes.length > 0 && (
            <div>
              <button onClick={() => copy(ends ?? null)}>
                {selected === 0 ? "Copy Transcript" : selected === 1 ? "Copy 1 Line" : `Copy ${selected} Lines`}
              </button>
              <button aria-disabled={!ends} onClick={share}>
                Share…
              </button>
              <button onClick={() => save("plain")}>Export Text…</button>
              <button onClick={() => save("markdown")}>Export Markdown…</button>
              <label>
                <input type="checkbox" checked={times} onChange={() => setTimes(!times)} />
                With times
              </label>
              <label>
                <input type="checkbox" checked={names} onChange={() => setNames(!names)} />
                With speakers
              </label>
            </div>
          )}
          <div role="status">{(news ?? problem) && <p>{news ?? problem}</p>}</div>
        </div>
        {isEmpty && (
          <p>
            {state === "done"
              ? "RYM heard no words in this meeting."
              : state === "recording" || state === "processing"
                ? "No text yet. It appears here while RYM transcribes."
                : "There is no text yet."}
          </p>
        )}
        {speakers && (
          <Lines
            {...{ speakers, query, hits, canPlay, current, first, last, playing }}
            {...{ change, select, playFrom, copy }}
          />
        )}
      </section>
      {preview && (
        <ShareDialog
          key={preview.draft}
          preview={preview}
          close={(shared) => {
            setPreview(undefined);
            if (shared) setNews("Shared. To stop, choose Stop Sharing in the menu of RYM or in Settings.");
          }}
        />
      )}
    </main>
  );
}

function isInSight(segment: number) {
  const place = row(segment)?.getBoundingClientRect();
  return place !== undefined && place.bottom > 0 && place.top < innerHeight;
}
