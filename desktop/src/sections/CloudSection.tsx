import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef } from "react";
import { type Service, services } from "../cloud";
import { useLive } from "../live";
import { isMac } from "../system";

/** Mirrors `View` in src-tauri/src/cloud.rs. It never has the key. */
export type Cloud = {
  service: Service;
  hasKey: boolean;
  model: string;
  checking: boolean;
  note: string | null;
};

export function CloudSection() {
  const cloud = useLive<Cloud[]>("cloud");
  return (
    <section aria-labelledby="cloud">
      <h2 id="cloud">Cloud Models</h2>
      <p>
        Optional. Each of these can write the text of your modes over the internet, with your own API
        key, and bills your account for it. RYM uses one only for a mode where you choose it, and
        never sends your voice.
      </p>
      {cloud && (
        <div className="group">
          {cloud.map((account) => (
            <Account key={account.service} {...account} />
          ))}
        </div>
      )}
    </section>
  );
}

function Account(account: Cloud) {
  const { service, hasKey, model, checking } = account;
  const { name, note } = services[service];
  const enter = useRef<HTMLButtonElement>(null);

  // Removing the key takes away the button that had the focus.
  const hadKey = useRef(hasKey);
  useEffect(() => {
    if (hadKey.current && !hasKey && document.activeElement === document.body) {
      enter.current?.focus({ preventScroll: true });
    }
    hadKey.current = hasKey;
  }, [hasKey]);

  const label = (text: string) => `${text} (${name})`;
  const enterLabel = hasKey ? "Replace Key…" : "Add Key…";
  return (
    <div className="row" role="group" aria-label={name}>
      <div>
        <strong>{name}</strong>
        <p>{model}</p>
        {note && <p>{note}</p>}
        <div role="status">
          <p>{describe(account)}</p>
        </div>
        <div className="actions below">
          <button
            ref={enter}
            aria-label={label(enterLabel)}
            onClick={() => invoke("enter_cloud_key", { service })}
          >
            {enterLabel}
          </button>
          {hasKey && (
            <>
              <button
                aria-label={label("Test Key")}
                aria-disabled={checking}
                onClick={() => !checking && invoke("check_cloud_key", { service })}
              >
                Test Key
              </button>
              <button
                aria-label={label("Remove Key…")}
                onClick={() => invoke("remove_cloud_key", { service })}
              >
                Remove Key…
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}

function describe({ service, hasKey, checking, note }: Cloud) {
  const { name } = services[service];
  if (checking) return `Asking ${name} about the API key…`;
  const key = hasKey
    ? `Your API key for ${name} is in the ${isMac ? "keychain of this Mac" : "keyring of this computer"}.`
    : `RYM has no API key for ${name}.`;
  return note ? `${note} ${key}` : key;
}
