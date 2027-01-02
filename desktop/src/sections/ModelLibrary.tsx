import { invoke } from "@tauri-apps/api/core";
import { type CSSProperties, useEffect, useId, useRef, useState } from "react";
import { Check, Chevron, File, Trash } from "../app/icons";
import { putBelow } from "../app/Info";
import { useGo } from "../app/place";
import { formatSize, type Group, type Model, type Purpose, useModels } from "../models";
import { DownloadButton, MemoryButton, Offer, purposes, usages } from "./ModelsSection";

const types = Object.entries(purposes) as [Purpose, (typeof purposes)[Purpose]][];

/** Every model that RYM offers or that the user added, to get, use and remove it. */
export function ModelLibrary() {
  const go = useGo();
  const groups = useModels();
  const [query, setQuery] = useState("");
  const [type, setType] = useState<Purpose | "all">("all");
  const words = query.toLowerCase().split(/\s+/);
  const shown = groups
    ?.filter(({ purpose }) => type === "all" || type === purpose)
    .flatMap(({ purpose, busy, models }) => models.map((model) => ({ purpose, busy, model })))
    .filter(({ purpose, model: { title, maker } }) => {
      const text = `${title} ${maker ?? ""} ${purposes[purpose].type}`.toLowerCase();
      return words.every((word) => text.includes(word));
    });
  return (
    <section className="library" aria-labelledby="library">
      <div className="bar">
        <button
          className="round back"
          aria-label="Back to Models"
          onClick={() => go("settings/models")}
        >
          <Chevron />
        </button>
        <h2 id="library" tabIndex={-1}>
          Model library
        </h2>
        <input
          type="search"
          aria-label="Search models"
          placeholder="Search"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
        <select
          aria-label="Type"
          value={type}
          onChange={(event) => setType(event.target.value as Purpose | "all")}
        >
          <option value="all">All</option>
          {types.map(([purpose, { type }]) => (
            <option key={purpose} value={purpose}>
              {type}
            </option>
          ))}
        </select>
        {groups && <AddFile groups={groups} />}
      </div>
      <div role="status">
        {groups?.map(({ purpose, failure }) => failure && <p key={purpose}>{failure}</p>)}
      </div>
      {/* Each row says what its parts are. */}
      <div className="line columns" aria-hidden="true">
        <span>Model name</span>
        <span>Type</span>
        <span>Speed / Accuracy</span>
        <span>Size</span>
      </div>
      {shown?.map((row) => <ModelRow key={`${row.purpose} ${row.model.path}`} {...row} />)}
      <div role="status">{shown?.length === 0 && <p>No model has these words.</p>}</div>
    </section>
  );
}

/** A file does not say what it is for, so this asks. */
function AddFile({ groups }: { groups: Group[] }) {
  const id = useId();
  const button = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button ref={button} popoverTarget={id}>
        Add File…
      </button>
      <div
        id={id}
        popover="auto"
        className="more menu"
        role="group"
        aria-label="What the model is for"
        onToggle={({ currentTarget, newState }) =>
          newState === "open" && putBelow(button.current!, currentTarget)
        }
      >
        {groups.map(({ purpose, busy }) => (
          <button
            key={purpose}
            className="item"
            aria-disabled={busy}
            popoverTarget={id}
            popoverTargetAction="hide"
            onClick={() => !busy && invoke("choose_model", { purpose })}
          >
            {purposes[purpose].icon}
            {purposes[purpose].type}
          </button>
        ))}
      </div>
    </>
  );
}

function ModelRow({ purpose, model, busy }: { purpose: Purpose; model: Model; busy: boolean }) {
  const { path, title, maker, onlyLanguage, usable, usage, rating, size, received, removal } =
    model;
  const { title: kind, type, icon } = purposes[purpose];
  const [open, setOpen] = useState(false);
  const [refusal, setRefusal] = useState<string>();
  // It can be out of date now.
  useEffect(() => setRefusal(undefined), [usage]);

  const use = usages[usage](model);
  const isUsed = usage === "chosen" || usage === "loaded";
  const problem = refusal ?? model.problem;
  const canDownload = received !== null || model.download !== null;
  // A download replaces a file that is there, which nobody may miss.
  const offers = received !== null || (model.installed && model.download !== null);
  const canRemove = removal !== null && usage !== "loading";
  const remove = () => {
    if (busy) return;
    setRefusal(undefined);
    invoke("remove_model", { purpose, path }).catch(setRefusal);
  };
  return (
    <div className="model" role="group" aria-label={title}>
      <div className="line">
        {usable && (
          <button
            className="use"
            aria-label={`Use ${title}`}
            aria-pressed={isUsed}
            aria-disabled={busy}
            onClick={() => !busy && !isUsed && invoke("use_model", { purpose, path })}
          >
            <span>{isUsed && <Check />}</span>
          </button>
        )}
        <div className="name">
          <span
            className="tile"
            aria-hidden="true"
            style={maker ? ({ "--hue": hue(maker) } as CSSProperties) : undefined}
          >
            {maker ? maker[0] : <File />}
          </span>
          <button className="open" aria-expanded={open} onClick={() => setOpen(!open)}>
            <span>{title}</span>
            <Chevron />
          </button>
          {onlyLanguage && <span className="badge">{onlyLanguage.toUpperCase()}</span>}
          <span role="status">
            {use && <span className="badge">{usage === "loading" ? use : "In use"}</span>}
          </span>
        </div>
        <span className="type" role="img" aria-label={type}>
          {icon}
        </span>
        {rating && (
          <span
            className="rating"
            role="img"
            aria-label={`Speed ${rating.speed} of 5, accuracy ${rating.accuracy} of 5`}
          >
            {[rating.speed, rating.accuracy].map((value, index) => (
              <span key={index} style={{ "--value": value } as CSSProperties} />
            ))}
          </span>
        )}
        <span className="size">{size !== null && formatSize(size)}</span>
        {canDownload ? (
          <DownloadButton model={model} round />
        ) : (
          canRemove && (
            <button
              className="round"
              aria-label="Remove…"
              title="Remove…"
              aria-disabled={busy}
              onClick={remove}
            >
              <Trash />
            </button>
          )
        )}
      </div>
      <div role="status">{problem && <p>{problem}</p>}</div>
      {offers && (
        <div className="running">
          <Offer model={model} />
        </div>
      )}
      {open && (
        <div className="details">
          <div>
            <p>{list(maker, kind, onlyLanguage && `${languages[onlyLanguage]} only`)}</p>
            {model.note && <p>{model.note}</p>}
            {model.installed && <p>{facts(model)}</p>}
            {(model.installed || !model.download) && <p>{model.place}</p>}
            {use && <p>{use}</p>}
            {!offers && <Offer model={model} />}
          </div>
          <div className="actions">
            <MemoryButton {...{ purpose, model, busy }} />
            {canDownload && canRemove && (
              <button aria-disabled={busy} onClick={remove}>
                Remove…
              </button>
            )}
          </div>
        </div>
      )}
    </div>
  );
}

const languages = { en: "English", zh: "Chinese" };

const list = (...parts: (string | false | null)[]) => parts.filter(Boolean).join(" · ");

const facts = ({ size, source, checked, usable }: Model) =>
  list(
    size !== null && formatSize(size),
    source === "download" ? "downloaded by RYM" : "your own file",
    checked ? (usable ? "works with RYM" : "does not work with RYM") : "checking…",
  );

/** The color of a maker, so that a new one needs no entry here. */
const hue = (maker: string) =>
  [...maker].reduce((sum, letter) => sum + letter.charCodeAt(0) * 7, 0) % 360;
