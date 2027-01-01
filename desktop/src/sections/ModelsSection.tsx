import { invoke } from "@tauri-apps/api/core";
import { useId, useState } from "react";
import { useGo } from "../app/place";
import {
  formatSize,
  type Group,
  type Model,
  type Purpose,
  useModels,
} from "../models";

const purposes: Record<Purpose, { title: string; about: string }> = {
  speech: {
    title: "Speech model",
    about: "Turns your speech into text. RYM needs one.",
  },
  formatting: {
    title: "Language model",
    about: "Cleans up or rewrites your dictations, in a mode that uses it.",
  },
  speakers: {
    title: "Speaker model",
    about: "Finds out who speaks when in a meeting. It never knows a name.",
  },
};

export function ModelsSection() {
  const groups = useModels();
  const downloaded = groups
    ?.flatMap((group) => group.models)
    .filter((model) => model.removal === "delete")
    .reduce((sum, model) => sum + (model.size ?? 0), 0);
  return (
    <section aria-labelledby="models">
      <h2 id="models">Models</h2>
      <p>They run on this Mac. RYM uses the internet only to download one.</p>
      {groups?.map((group) => (
        <ModelGroup key={group.purpose} {...group} />
      ))}
      {!!downloaded && (
        <p className="note">
          {`The models that RYM downloaded take ${formatSize(downloaded)} of disk space.`}
        </p>
      )}
    </section>
  );
}

function ModelGroup({ purpose, models, busy, failure }: Group) {
  const heading = useId();
  const { title, about } = purposes[purpose];
  const [refusal, setRefusal] = useState<string>();
  const problem = refusal ?? failure;
  return (
    <div className="group models" role="group" aria-labelledby={heading}>
      <div className="row">
        <div>
          <h3 id={heading}>{title}</h3>
          <p>{about}</p>
          <div role="status">{problem && <p>{problem}</p>}</div>
        </div>
        <button
          aria-disabled={busy}
          onClick={() => {
            setRefusal(undefined);
            if (!busy) invoke("choose_model", { purpose });
          }}
        >
          Choose File…
        </button>
      </div>
      {models.map((model) => (
        <ModelRow
          key={model.path}
          {...{ purpose, model, busy }}
          remove={() =>
            invoke("remove_model", { purpose, path: model.path }).then(
              () => setRefusal(undefined),
              setRefusal,
            )
          }
        />
      ))}
    </div>
  );
}

function ModelRow(props: { purpose: Purpose; model: Model; busy: boolean; remove: () => void }) {
  const { purpose, model, busy, remove } = props;
  const { path, usage, removal } = model;
  const act = (command: string, args?: object) => () => {
    if (!busy) invoke(command, { purpose, ...args });
  };
  return (
    <div className="row" role="group" aria-label={model.title}>
      <div>
        <strong>{model.title}</strong>
        {model.installed && <p>{facts(model).join(" · ")}</p>}
        {(model.installed || !model.download) && <p>{model.place}</p>}
        <div role="status">
          {model.problem && <p>{model.problem}</p>}
          <p>{usages[usage](model)}</p>
        </div>
        <Offer model={model} />
      </div>
      <div className="actions">
        <DownloadButton model={model} />
        {model.usable && usage === "unused" && (
          <button aria-disabled={busy} onClick={act("use_model", { path })}>
            Use
          </button>
        )}
        {model.usable && usage === "chosen" && (
          <button aria-disabled={busy} onClick={act("load_model")}>
            Load
          </button>
        )}
        {usage === "loaded" && <button onClick={act("unload_model")}>Unload</button>}
        {model.cancellable && (
          <button onClick={() => invoke("unload_model", { purpose })}>Cancel</button>
        )}
        {removal && usage !== "loading" && (
          <button aria-disabled={busy} onClick={() => !busy && remove()}>
            Remove…
          </button>
        )}
      </div>
    </div>
  );
}

function facts({ size, source, checked, usable }: Model) {
  return [
    size !== null && formatSize(size),
    source === "download" ? "downloaded by RYM" : "your own file",
    checked ? (usable ? "works with RYM" : "does not work with RYM") : "checking…",
  ].filter((fact) => fact !== false);
}

const usages: Record<Model["usage"], (model: Model) => string | false> = {
  unused: () => false,
  chosen: ({ usable }) => usable && "In use. Not loaded: RYM loads it when it is needed.",
  loading: () => "Loading…",
  loaded: ({ size }) =>
    `In use. Loaded.${size ? ` It takes at least ${formatSize(size)} of memory.` : ""}`,
};

/** What a download needs before it starts, and how far it is. */
function Offer({ model }: { model: Model }) {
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

function DownloadButton({ model }: { model: Model }) {
  const { path, received, download } = model;
  if (received !== null) {
    return <button onClick={() => invoke("cancel_download", { path })}>Cancel Download</button>;
  }
  return download && <button onClick={() => invoke("download_model", { path })}>Download</button>;
}

/** Shown by a feature that cannot work yet, before the user turns it on: what it needs, and how to get it. */
export function RequiredModel({ purpose }: { purpose: Purpose }) {
  const go = useGo();
  const model = useModels()
    ?.find((group) => group.purpose === purpose)
    ?.models.find((model) => model.download);
  const { title } = purposes[purpose];
  return (
    <>
      <p>
        It needs a {title.toLowerCase()}, and none is ready. Choose one under{" "}
        <button type="button" className="link" onClick={() => go("settings/models")}>
          Models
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
