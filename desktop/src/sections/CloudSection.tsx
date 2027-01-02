import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef } from "react";
import { useLive } from "../live";
import { isMac } from "../system";

/** Mirrors `View` in src-tauri/src/cloud.rs. It never has the key. */
export type Cloud = { hasKey: boolean; model: string; checking: boolean; note: string | null };

export function CloudSection() {
  const cloud = useLive<Cloud>("cloud");
  const enter = useRef<HTMLButtonElement>(null);

  // Removing the key takes away the button that had the focus.
  const hasKey = cloud?.hasKey;
  useEffect(() => {
    if (hasKey === false && document.activeElement === document.body) {
      enter.current?.focus({ preventScroll: true });
    }
  }, [hasKey]);

  return (
    <section aria-labelledby="cloud">
      <h2 id="cloud">Anthropic</h2>
      {cloud && (
        <div className="group">
          <div className="row">
            <div>
              <strong>{cloud.model}</strong>
              <p>
                Optional. It can write the text of your modes over the internet, with your own API
                key. Anthropic bills your account for it. RYM uses it only for a mode where you
                choose Anthropic, and never sends your voice.
              </p>
              <div role="status">
                <p>{describe(cloud)}</p>
              </div>
              <div className="actions below">
                <button ref={enter} onClick={() => invoke("enter_cloud_key")}>
                  {cloud.hasKey ? "Replace Key…" : "Add Key…"}
                </button>
                {cloud.hasKey && (
                  <>
                    <button
                      aria-disabled={cloud.checking}
                      onClick={() => !cloud.checking && invoke("check_cloud_key")}
                    >
                      Test Key
                    </button>
                    <button onClick={() => invoke("remove_cloud_key")}>Remove Key…</button>
                  </>
                )}
              </div>
            </div>
          </div>
        </div>
      )}
    </section>
  );
}

function describe({ hasKey, checking, note }: Cloud) {
  if (checking) return "Asking Anthropic whether the API key works…";
  const key = hasKey ? `Your API key is in the ${isMac ? "keychain of this Mac" : "keyring of this computer"}.` : "RYM has no API key.";
  return note ? `${note} ${key}` : key;
}
