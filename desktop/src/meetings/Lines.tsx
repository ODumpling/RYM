import { type KeyboardEvent, memo, type MouseEvent, useMemo } from "react";
import { Doubts, SpeakerPicker } from "../SpeakerEditor";
import { clock } from "../sound";
import type { Edit, Person, Segment, Speakers } from "../speakers";
import { Marked } from "./Marked";

type Props = {
  speakers: Speakers;
  query: string;
  hits: number[];
  canPlay: boolean;
  /** The segment that the keyboard is at. */
  current?: number;
  /** The ends of the selection, if there is one. */
  first?: number;
  last?: number;
  playing?: number;
  change: (edit: Edit) => void;
  /** Selects from one segment to another, or only goes to that one. */
  select: (from: number | undefined, to: number) => void;
  playFrom: (segment: number) => void;
  copy: (part: number[]) => void;
};

const prefix = "segment-";
export const row = (segment: number) => document.getElementById(`${prefix}${segment}`);
const segmentOf = (node: EventTarget | Node | null) => {
  const element = node instanceof Element ? node : (node as Node | null)?.parentElement;
  const line = element?.closest(`[id^=${prefix}]`);
  return line ? Number(line.id.slice(prefix.length)) : undefined;
};

/**
 * The transcript with what it lacks. All of it is in the page, so that VoiceOver can read it.
 *
 * It is one stop for Tab, and the arrow keys go through the lines. With Shift, they select. A
 * selection has whole lines, and a part of one line is selected as any other text.
 */
export const Lines = memo(function Lines(props: Props) {
  const { speakers, query, hits, canPlay, current, first, last, playing } = props;
  const { change, select, playFrom, copy } = props;
  const { segments, notes, people } = speakers;
  const found = useMemo(() => new Set(hits), [hits]);
  const lines = useMemo(() => {
    const all = [
      // A note goes before what is said at the same time.
      ...notes.map((note) => ({ start: note.start, note })),
      ...segments.map((segment) => ({ start: segment.start, segment })),
    ];
    return all.sort((a, b) => a.start - b.start);
  }, [segments, notes]);
  if (segments.length === 0 && notes.length === 0) return null;
  const stop = segments.some(({ id }) => id === current) ? current : segments[0]?.id;

  const go = (event: KeyboardEvent<HTMLOListElement>) => {
    if (!(event.target instanceof HTMLButtonElement)) return;
    const at = segments.findIndex(({ id }) => id === segmentOf(event.target));
    const id = segments[at]?.id;
    if (id === undefined) return;
    // The other end stays where it is.
    const from = first === undefined ? id : id === first ? last : first;
    if (event.metaKey && event.key === "a") {
      select(segments[0]!.id, segments.at(-1)!.id);
    } else if (event.metaKey && event.key === "c") {
      if (!getSelection()?.isCollapsed) return;
      copy(first === undefined ? [id, id] : [first, last!]);
    } else if (event.key === "Escape") {
      select(undefined, id);
    } else {
      const next = {
        ArrowUp: segments[at - 1],
        ArrowDown: segments[at + 1],
        Home: segments[0],
        End: segments.at(-1),
      }[event.key];
      if (!next || event.metaKey) return;
      select(event.shiftKey ? from : undefined, next.id);
      row(next.id)?.querySelector("button")?.focus();
    }
    event.preventDefault();
  };

  const click = (event: MouseEvent<HTMLOListElement>) => {
    const button = (event.target as Element).closest("button");
    const id = segmentOf(button);
    if (!button || id === undefined) return;
    // WebKit does neither, and then Command-C would copy what was selected before.
    button.focus({ preventScroll: true });
    getSelection()?.removeAllRanges();
    if (event.shiftKey) return select(first === undefined ? (current ?? id) : id === first ? last : first, id);
    select(undefined, id);
    playFrom(id);
  };

  /** Text of several lines makes a selection of these lines. */
  const drag = () => {
    const selection = getSelection();
    if (!selection || selection.isCollapsed) return;
    const range = selection.getRangeAt(0);
    const [from, to] = [segmentOf(range.startContainer), segmentOf(range.endContainer)];
    if (from === to) return;
    const inside = segments.filter(({ id }) => range.intersectsNode(row(id)!));
    if (inside.length === 0) return;
    selection.removeAllRanges();
    select(inside[0]!.id, inside.at(-1)!.id);
    // So that the keyboard can copy or change the selection.
    row(inside.at(-1)!.id)?.querySelector("button")?.focus({ preventScroll: true });
  };

  let isSelected = false;
  return (
    // WebKit takes a list without bullets for a group, unless its role says otherwise.
    <ol
      role="list"
      aria-label="Transcript"
      className="lines"
      onKeyDown={go}
      onClick={click}
      onMouseUp={drag}
    >
      {lines.map((line) => {
        if ("note" in line) {
          return (
            <li key={`${line.note.start} ${line.note.text}`} className="gap">
              <time>{clock(line.start)}</time>
              <p>{line.note.text}</p>
            </li>
          );
        }
        const { segment } = line;
        if (segment.id === first) isSelected = true;
        const isInside = isSelected;
        if (segment.id === last) isSelected = false;
        return (
          <Line
            key={segment.id}
            {...{ segment, people, change, canPlay }}
            query={found.has(segment.id) ? query : ""}
            isHit={found.has(segment.id)}
            isStop={segment.id === stop}
            isCurrent={segment.id === current}
            isSelected={isInside}
            isPlaying={segment.id === playing}
          />
        );
      })}
    </ol>
  );
});

type LineProps = {
  segment: Segment;
  people: Person[];
  change: (edit: Edit) => void;
  canPlay: boolean;
  query: string;
  isHit: boolean;
  isStop: boolean;
  isCurrent: boolean;
  isSelected: boolean;
  isPlaying: boolean;
};

const Line = memo(
  function Line(props: LineProps) {
    const { segment, people, change, canPlay, query, isHit, isStop, isCurrent, isSelected, isPlaying } = props;
    const { id, start, text, echo, unclear } = segment;
    const tabIndex = isStop ? 0 : -1;
    const time = clock(start);
    const classes = Object.entries({
      hit: isHit,
      current: isCurrent,
      selected: isSelected,
      playing: isPlaying,
      doubtful: echo || unclear,
    });
    return (
      <li
        id={`${prefix}${id}`}
        className={classes.flatMap(([name, is]) => (is ? name : [])).join(" ")}
        aria-current={isPlaying ? "true" : undefined}
      >
        <button className="time" tabIndex={tabIndex} aria-label={canPlay ? `Play from ${time}` : time}>
          <time>{time}</time>
        </button>
        <SpeakerPicker {...{ segment, people, change, tabIndex }} />
        <div>
          <p>
            <Marked text={text} query={query} />
          </p>
          <Doubts segment={segment} people={people} />
        </div>
      </li>
    );
  },
  // Each change of a meeting brings all segments again, and most of them are the same.
  (before, after) =>
    Object.keys(after).every((name) => {
      const [a, b] = [before[name as keyof LineProps], after[name as keyof LineProps]];
      return a === b || (typeof a === "object" && JSON.stringify(a) === JSON.stringify(b));
    }),
);
