import { invoke } from "@tauri-apps/api/core";
import { type MouseEvent, useRef } from "react";
import { Copy } from "../Copy";
import { useLive } from "../live";
import { clock } from "../sound";

/** Mirrors `View` in src-tauri/src/sharing.rs. */
type Sharing = {
  enabled: boolean;
  problem: string | null;
  shares: Share[];
  add: string;
  remove: string;
};

/** Mirrors `Share` in src-tauri/src/sharing.rs. */
type Share = {
  id: string;
  title: string;
  /** When the meeting began, in milliseconds since 1970. */
  meeting: number;
  kind: "summary" | "transcript";
  start: number;
  end: number;
};

export function SharingSection() {
  const sharing = useLive<Sharing>("sharing");
  const toggle = useRef<HTMLInputElement>(null);
  return (
    <section aria-labelledby="sharing">
      <h2 id="sharing">Sharing with an Agent</h2>
      {sharing && (
        <div className="group">
          <div className="row">
            <div>
              <label htmlFor="share-meetings">
                <strong>Let agents read what you share</strong>
              </label>
              <div id="sharing-use">
                <p>
                  An agent on this Mac, such as Claude Code, can then read the parts of a meeting that you
                  approve, with their times. It gets nothing else: no audio and no other meeting.
                </p>
                <p>
                  A connected agent may send the text to its own provider over the internet. It may keep the
                  text after you stop sharing.
                </p>
                <p>
                  Any program that you run on this Mac can ask RYM for what is shared, not only your agent.
                  Share little, and stop when you are done.
                </p>
                <p>Quitting RYM ends all sharing and turns this off.</p>
              </div>
              <div role="status">
                {sharing.problem && <p>{sharing.problem}</p>}
                {sharing.enabled && <p>{summary(sharing.shares.length)}</p>}
              </div>
            </div>
            <input
              ref={toggle}
              id="share-meetings"
              type="checkbox"
              aria-describedby="sharing-use"
              checked={sharing.enabled}
              onChange={(event) => invoke("enable_sharing", { enabled: event.target.checked })}
            />
          </div>
          {sharing.shares.length > 0 && (
            <Shares shares={sharing.shares} focusOutside={() => toggle.current?.focus()} />
          )}
          <div className="row">
            <div>
              <strong>Connect Claude Code</strong>
              <p id="add-agent">Run this in Terminal once. In Claude Code, /mcp then shows “rym”.</p>
              <div className="command">
                <code>{sharing.add}</code>
                <Copy label="Copy" text={sharing.add} describedBy="add-agent" />
              </div>
              <p id="remove-agent">To disconnect it, or before you move or delete RYM, run this.</p>
              <div className="command">
                <code>{sharing.remove}</code>
                <Copy label="Copy" text={sharing.remove} describedBy="remove-agent" />
              </div>
            </div>
          </div>
        </div>
      )}
    </section>
  );
}

function Shares({ shares, focusOutside }: { shares: Share[]; focusOutside: () => void }) {
  const stop = (event: MouseEvent<HTMLButtonElement>, id: string) => {
    // This button goes away.
    const row = event.currentTarget.closest("li")!;
    const neighbor = row.nextElementSibling ?? row.previousElementSibling;
    const next = neighbor?.querySelector("button");
    if (next) next.focus();
    else focusOutside();
    void invoke("stop_share", { id });
  };
  return (
    <>
      <ul className="entries" aria-label="Shared now, oldest first">
        {shares.map(({ id, title, meeting, kind, start, end }) => (
          <li key={id} className="row">
            <div id={`share-${id}`}>
              <strong>{title}</strong>
              <p className="numbers">
                {kind === "summary" ? "Summary" : "Transcript"}, {clock(start)} to {clock(end)}, from the
                meeting of {dates.format(meeting)}
              </p>
            </div>
            <button aria-describedby={`share-${id}`} onClick={(event) => stop(event, id)}>
              Stop Sharing
            </button>
          </li>
        ))}
      </ul>
      {shares.length > 1 && (
        <div className="row">
          <div className="actions">
            <button
              onClick={() => {
                focusOutside();
                void invoke("stop_all_shares");
              }}
            >
              Stop Sharing All
            </button>
          </div>
        </div>
      )}
    </>
  );
}

function summary(shares: number) {
  if (shares === 0) return "Nothing is shared.";
  return shares === 1 ? "Agents can read 1 item now." : `Agents can read ${shares} items now.`;
}

const dates = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
