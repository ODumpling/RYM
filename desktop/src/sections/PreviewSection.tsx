import { invoke } from "@tauri-apps/api/core";
import { useLive } from "../live";
import { computer } from "../system";

/** Mirrors `View` in src-tauri/src/preview.rs. */
type Preview = { enabled: boolean; tooSlow: boolean | null };

export function PreviewSection() {
  const preview = useLive<Preview>("preview");
  return (
    <section aria-labelledby="preview">
      <h2 id="preview">Preview</h2>
      {preview && (
        <div className="group">
          <div className="row">
            <div>
              <label htmlFor="show-preview">
                <strong>Show words while you speak</strong>
              </label>
              <p id="preview-use">
                The overlay shows what RYM hears so far. Gray words can still change. RYM pastes only
                the final text. This uses more power and memory while you dictate.
              </p>
              <div role="status">
                {preview.enabled && preview.tooSlow && (
                  <p>
                    {`The speech model is too slow for this on ${computer}. Dictation works as before.`}
                  </p>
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
        </div>
      )}
    </section>
  );
}
