import { invoke } from "@tauri-apps/api/core";
import { useLive } from "../live";

/** Mirrors `View` in src-tauri/src/language_model.rs. */
export type LanguageModel = {
  model: { name: string; path: string; size: number | null } | null;
  state: "unloaded" | "loading" | "loaded";
  failure: string | null;
};

export function LanguageModelSection() {
  const view = useLive<LanguageModel>("language_model");
  return (
    <section aria-labelledby="language-model">
      <h2 id="language-model">Language model</h2>
      {view && (
        <div className="group">
          <div className="row">
            <div>
              <strong>{view.model ? view.model.name : "No language model"}</strong>
              <p>
                {view.model
                  ? view.model.path
                  : "It can clean up or rewrite your dictations on this Mac, without a network. " +
                    "Choose a chat model in the GGUF format."}
              </p>
              <div role="status">
                <p>{view.failure ?? describe(view)}</p>
              </div>
            </div>
            <div className="actions">
              {view.state !== "unloaded" ? (
                <button onClick={() => invoke("unload_language_model")}>
                  {view.state === "loading" ? "Cancel" : "Unload"}
                </button>
              ) : (
                view.model && <button onClick={() => invoke("load_language_model")}>Load</button>
              )}
              <button onClick={() => invoke("choose_language_model")}>Choose File…</button>
            </div>
          </div>
        </div>
      )}
    </section>
  );
}

function describe({ model, state }: LanguageModel) {
  if (state === "loading") return "Loading…";
  if (state === "loaded") {
    const size = model?.size;
    return size ? `Loaded. It takes at least ${(size / 1e9).toFixed(1)} GB of memory.` : "Loaded.";
  }
  return model && "Not loaded. RYM loads it when it is needed.";
}
