import { invoke } from "@tauri-apps/api/core";
import { type ReactNode, useState } from "react";
import { useLive } from "../live";
import { type Colors, type Look, type ThemeId, useLook } from "../look";
import { themes } from "../overlay/themes";
import type { Visible } from "../overlay/view";
import type { Voice } from "../overlay/voice";
import { computer } from "../system";

/** Mirrors `View` in src-tauri/src/preview.rs. */
type Preview = { enabled: boolean; tooSlow: boolean | null };

/** The colors that the wells show for ink, which has none of its own. */
const INK: Colors = { middle: "#15151c", edges: "#a5a5ad" };

const PAIRS: { name: string; colors: Colors | null }[] = [
  { name: "Ink", colors: null },
  { name: "Lagoon", colors: { middle: "#0b5fff", edges: "#2fd0e8" } },
  { name: "Moss", colors: { middle: "#0d7a53", edges: "#b4dd62" } },
  { name: "Ember", colors: { middle: "#d8371b", edges: "#ffb13d" } },
  { name: "Berry", colors: { middle: "#b0134f", edges: "#ff93b4" } },
  { name: "Dusk", colors: { middle: "#4a2fa8", edges: "#f2906a" } },
];

export function OverlaySection() {
  const saved = useLook();
  /** What the user picked here, which is newer. A color well would jump back while it waits. */
  const [picked, setPicked] = useState<Look>();
  const look = picked ?? saved;
  const save = (look: Look) => {
    setPicked(look);
    void invoke("save_look", { look });
  };
  return (
    <section aria-labelledby="overlay">
      <h2 id="overlay">Overlay</h2>
      {look && (
        <fieldset className="themes" aria-label="Theme">
          {(Object.keys(themes) as ThemeId[]).map((theme) => (
            <Card
              key={theme}
              theme={theme}
              look={look}
              pick={() => save({ ...look, theme })}
            />
          ))}
        </fieldset>
      )}
      <div className="group">
        {look?.theme === "horizon" && (
          <>
            <ColorsRow colors={look.colors} pick={(colors) => save({ ...look, colors })} />
            <div className="row">
              <label htmlFor="show-ear">
                <strong>Show the ear</strong>
              </label>
              <input
                id="show-ear"
                type="checkbox"
                checked={look.ear}
                onChange={(event) => save({ ...look, ear: event.target.checked })}
              />
            </div>
          </>
        )}
        <PreviewRow />
      </div>
    </section>
  );
}

/** What each card shows: the middle of a dictation. */
const VIEW: Visible = { state: "recording", context: [], preview: { stable: "", provisional: "" } };

/** The level of every 50 ms, from 0 to 9, the newest first. */
const LEVELS = "3400000000007784597467850233005754467302220244542023310334200000".padEnd(160, "0");

const VOICE: Voice = {
  levels: [...LEVELS].map((level) => Number(level) / 9),
  seconds: 3.2,
  subscribe: () => () => {},
};

/** The theme itself, drawn once. */
function Card({ theme, look, pick }: { theme: ThemeId; look: Look; pick: () => void }) {
  const { name, Theme, isWide } = themes[theme];
  return (
    <label className="theme">
      <input type="radio" name="theme" checked={look.theme === theme} onChange={pick} />
      <span className="desktop" aria-hidden="true">
        <span className="scene" data-theme={theme} data-wide={isWide || undefined}>
          <Theme view={VIEW} mode="Clean" keys={[]} voice={VOICE} look={look} motion="still" act={() => {}} />
        </span>
      </span>
      {name}
    </label>
  );
}

function ColorsRow(props: { colors: Colors | null; pick: (colors: Colors | null) => void }) {
  const { colors, pick } = props;
  const shown = colors ?? INK;
  const well = (part: keyof Colors, name: ReactNode) => (
    <label className="well">
      {name}
      <input
        type="color"
        value={shown[part]}
        onChange={(event) => pick({ ...shown, [part]: event.target.value })}
      />
    </label>
  );
  return (
    <div className="row colors" role="group" aria-labelledby="colors" aria-describedby="colors-use">
      <div>
        <strong id="colors">Colors</strong>
        <p id="colors-use">One for the middle, one for the edges.</p>
      </div>
      <div className="pairs">
        {PAIRS.map(({ name, colors: pair }) => {
          const { middle, edges } = pair ?? INK;
          const isPicked = pair?.middle === colors?.middle && pair?.edges === colors?.edges;
          return (
            <button
              key={name}
              className="pair"
              aria-label={name}
              title={name}
              aria-pressed={isPicked}
              onClick={() => pick(pair)}
              style={{ background: `linear-gradient(135deg, ${middle} 50%, ${edges} 50%)` }}
            />
          );
        })}
      </div>
      <div className="wells">
        {well("middle", "Middle")}
        {well("edges", "Edges")}
      </div>
    </div>
  );
}

function PreviewRow() {
  const preview = useLive<Preview>("preview");
  if (!preview) return null;
  return (
    <div className="row">
      <div>
        <label htmlFor="show-preview">
          <strong>Show words while you speak</strong>
        </label>
        <p id="preview-use">
          The overlay shows what RYM hears so far. Gray words can still change. RYM pastes only the
          final text. This uses more power and memory while you dictate.
        </p>
        <div role="status">
          {preview.enabled && preview.tooSlow && (
            <p>{`The speech model is too slow for this on ${computer}. Dictation works as before.`}</p>
          )}
        </div>
      </div>
      <input
        id="show-preview"
        type="checkbox"
        aria-describedby="preview-use"
        checked={preview.enabled}
        onChange={(event) => invoke("enable_preview", { enabled: event.target.checked })}
      />
    </div>
  );
}
