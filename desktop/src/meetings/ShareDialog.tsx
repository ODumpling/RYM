import { invoke } from "@tauri-apps/api/core";
import { useLayoutEffect, useRef, useState } from "react";
import { approveShare, kinds, type Part, type Preview, previewShare, useSharing } from "../sharing";
import { computer } from "../system";

/** Asks whether to share a part of the meeting `id`. The dialog has to be on the page. */
export function useShare(id: number, tell: (news: string) => void) {
  const [preview, setPreview] = useState<Preview>();
  const close = (shared: boolean) => {
    setPreview(undefined);
    if (shared) tell("Shared. To stop, choose Stop Sharing in the menu of RYM or in Settings.");
  };
  return {
    share: (part: Part) => void previewShare(id, part).then(setPreview, tell),
    dialog: preview && <ShareDialog key={preview.draft} {...{ preview, close }} />,
  };
}

/** Shows everything that an agent would get. Only the button Share shares it. */
function ShareDialog({ preview, close }: { preview: Preview; close: (shared: boolean) => void }) {
  const { title, kind, passages } = preview;
  const sharing = useSharing();
  const [problem, setProblem] = useState<string>();
  /** It is too late to cancel. */
  const [isApproved, setIsApproved] = useState(false);
  const dialog = useRef<HTMLDialogElement>(null);
  const text = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const shown = dialog.current;
    shown?.showModal();
    // Return does nothing there, and the arrow keys scroll it.
    text.current?.focus();
    // The button that opened it has the keyboard again, if it closes before it goes away.
    return () => shown?.close();
  }, []);
  const isOff = sharing?.enabled === false;
  const canShare = sharing?.enabled && !isApproved;
  const cancel = () => {
    if (!isApproved) close(false);
  };
  const approve = () => {
    setIsApproved(true);
    approveShare(preview).then(
      () => close(true),
      (problem) => {
        setIsApproved(false);
        setProblem(problem);
      },
    );
  };
  return (
    <dialog
      ref={dialog}
      aria-labelledby="share"
      onCancel={(event) => {
        event.preventDefault();
        cancel();
      }}
    >
      <h2 id="share">Share this with agents?</h2>
      <p>An agent gets what is in this box, and nothing else of the meeting.</p>
      <div ref={text} className="shared" role="region" aria-label="What an agent gets" tabIndex={0}>
        <p>
          <strong>
            <Exact text={title} />
          </strong>
        </p>
        {passages.map(({ start, end, text }, index) => (
          <div key={index}>
            <p className="numbers">{`${kinds[kind]}, ${start} to ${end}`}</p>
            <p>
              <Exact text={text} />
            </p>
          </div>
        ))}
      </div>
      <ul>
        <li>A connected agent may send this to its own provider over the internet. What it has read, it may keep.</li>
        <li>
          {`Any program that you run on ${computer} can read it while it is shared.`}
        </li>
        <li>It is shared until you stop it, turn sharing off, delete the meeting or quit RYM.</li>
        <li>It stays as it is here, also if you change the meeting later.</li>
      </ul>
      <div role="status">
        {isOff && <p>Sharing is off. Turn it on in Settings first, under “Agents”.</p>}
        {problem && <p>{problem}</p>}
      </div>
      <div className="actions">
        {isOff && <button onClick={() => invoke("show_sharing")}>Open Settings</button>}
        <button aria-disabled={isApproved} onClick={cancel}>
          Cancel
        </button>
        <button aria-disabled={!canShare} onClick={() => canShare && approve()}>
          Share
        </button>
      </div>
    </dialog>
  );
}

/** Characters that nobody sees, but an agent reads. They can also turn the text around. */
const hidden = /([\p{Cf}\p{Co}\p{Cn}\p{Default_Ignorable_Code_Point}])/u;

function Exact({ text }: { text: string }) {
  return text.split(hidden).map((part, index) =>
    index % 2 === 0 ? (
      part
    ) : (
      <mark key={index}>{`U+${part.codePointAt(0)!.toString(16).toUpperCase().padStart(4, "0")}`}</mark>
    ),
  );
}
