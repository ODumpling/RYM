import { invoke } from "@tauri-apps/api/core";
import { type ReactNode, useId } from "react";
import { Book, Chevron, Close, Dictate, Down, Lines, People, Sliders } from "../app/icons";
import { Info } from "../app/Info";
import { useGo } from "../app/place";
import {
  formatSize,
  type Group,
  type Model,
  modelInUse,
  type Purpose,
  useModels,
} from "../models";
import { computer } from "../system";

export const purposes: Record<
  Purpose,
  /** `noun` is the title in the middle of a sentence. */
  { title: string; noun: string; type: string; icon: ReactNode; about: string }
> = {
  speech: {
    title: "Speech model",
    noun: "speech model",
    type: "Speech",
    icon: <Dictate />,
    about: "Turns your speech into text. RYM needs one.",
  },
  formatting: {
    title: "Language model",
    noun: "language model",
    type: "Language",
    icon: <Lines />,
    about: "Rewrites your dictations in a mode of your own, and writes the summaries of meetings.",
  },
  cleanup: {
    title: "Clean model",
    noun: "Clean model",
    type: "Clean",
    icon: <Sliders />,
    about: "Tidies your English dictations in the mode Clean. It works for nothing else.",
  },
  speakers: {
    title: "Speaker model",
    noun: "speaker model",
    type: "Speakers",
    icon: <People />,
    about: "Finds out who speaks when in a meeting. It never knows a name.",
  },
};

export function ModelsSection() {
  const go = useGo();
  const groups = useModels();
  const downloaded = groups
    ?.flatMap((group) => group.models)
    .filter((model) => model.removal === "delete")
    .reduce((sum, model) => sum + (model.size ?? 0), 0);
  return (
    <>
      <section aria-labelledby="models">
        <h2 id="models" tabIndex={-1}>
          Models
        </h2>
        <p>
          {`They run on ${computer}. RYM uses the internet only to download one.`}
        </p>
        <div className="group">
          <button
            className="way"
            aria-labelledby="library"
            aria-describedby="library-use"
            onClick={() => go("settings/library")}
          >
            <span className="tile">
              <Book />
            </span>
            <span>
              <strong id="library">Model library</strong>
              <small id="library-use">
                Download and choose the models that transcribe, rewrite and tell speakers apart
              </small>
            </span>
            <Chevron />
          </button>
        </div>
      </section>
      <section aria-labelledby="models-in-use">
        <h2 id="models-in-use">In use</h2>
        {groups && (
          <div className="group">
            {groups.map((group) => (
              <InUse key={group.purpose} {...group} />
            ))}
          </div>
        )}
        {!!downloaded && (
          <p className="note">
            {`The models that RYM downloaded take ${formatSize(downloaded)} of disk space.`}
          </p>
        )}
      </section>
    </>
  );
}

function InUse(group: Group) {
  const { purpose, busy, failure } = group;
  const { title, noun, about } = purposes[purpose];
  const model = modelInUse(group);
  return (
    <div className="row" role="group" aria-label={title}>
      <div>
        <div className="title">
          <h3>{title}</h3>
          <Info label={`the ${noun}`}>
            <p>{about}</p>
          </Info>
        </div>
        <div role="status">
          <p className="used">{model?.title ?? "None"}</p>
          {model && <p>{usages[model.usage](model)}</p>}
          {model?.problem && <p>{model.problem}</p>}
          {failure && <p>{failure}</p>}
        </div>
      </div>
      {model && <MemoryButton {...{ purpose, model, busy }} />}
    </div>
  );
}

export const usages: Record<Model["usage"], (model: Model) => string | false> = {
  unused: () => false,
  chosen: ({ usable }) => usable && "In use. Not loaded: RYM loads it when it is needed.",
  loading: () => "Loading…",
  loaded: ({ size }) =>
    `In use. Loaded.${size ? ` It takes at least ${formatSize(size)} of memory.` : ""}`,
};

/** Load, Unload or Cancel. It stays the same button, which keeps the keyboard focus. */
export function MemoryButton(props: { purpose: Purpose; model: Model; busy: boolean }) {
  const { purpose, model, busy } = props;
  const { usage, usable, cancellable } = model;
  if (usage === "chosen" && usable) {
    return (
      <button aria-disabled={busy} onClick={() => !busy && invoke("load_model", { purpose })}>
        Load
      </button>
    );
  }
  return (
    (usage === "loaded" || cancellable) && (
      <button onClick={() => invoke("unload_model", { purpose })}>
        {cancellable ? "Cancel" : "Unload"}
      </button>
    )
  );
}

/** What a download needs before it starts, and how far it is. */
export function Offer({ model }: { model: Model }) {
  const { download: offer, installed, usable, received, size } = model;
  const id = useId();
  if (received !== null) {
    const total = offer?.size ?? size ?? 0;
    return (
      <>
        <p id={id}>Downloading…</p>
        <progress aria-labelledby={id} max={total} value={received} />
        <p className="numbers">{`${formatSize(received)} of ${formatSize(total)}`}</p>
      </>
    );
  }
  return (
    offer && (
      <p>
        {installed && usable && "This is not the file that RYM offers. "}
        {installed && "A download replaces it. "}
        {`${formatSize(offer.size)}, from ${offer.page}`}
      </p>
    )
  );
}

export function DownloadButton({ model, round }: { model: Model; round?: boolean }) {
  const { path, received, download } = model;
  if (received === null && !download) return null;
  const [name, command, icon] =
    received === null
      ? ["Download", "download_model", <Down />]
      : ["Cancel Download", "cancel_download", <Close />];
  return (
    <button
      className={round ? "round" : undefined}
      aria-label={round ? name : undefined}
      title={round ? name : undefined}
      onClick={() => invoke(command, { path })}
    >
      {round ? icon : name}
    </button>
  );
}

/** Shown by a feature that cannot work yet, before the user turns it on: what it needs, and how to get it. */
export function RequiredModel({ purpose }: { purpose: Purpose }) {
  const go = useGo();
  // The first one is what RYM recommends.
  const first = useModels()?.find((group) => group.purpose === purpose)?.models[0];
  const model = first?.download ? first : undefined;
  const { noun } = purposes[purpose];
  return (
    <>
      <p>
        It needs a {noun}, and none is ready. Choose one in the{" "}
        <button type="button" className="link" onClick={() => go("settings/library")}>
          model library
        </button>
        {model ? `, or download ${model.title}:` : "."}
      </p>
      {model && (
        <>
          {model.problem && <p role="status">{model.problem}</p>}
          <div className="download">
            <div>
              <Offer model={model} />
            </div>
            <DownloadButton model={model} />
          </div>
        </>
      )}
    </>
  );
}
