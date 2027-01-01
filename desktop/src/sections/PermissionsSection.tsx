import { invoke } from "@tauri-apps/api/core";
import { useId } from "react";
import { useLive } from "../live";

/** These mirror src-tauri/src/permissions.rs. */
type Permission = "microphone" | "accessibility" | "inputMonitoring" | "systemAudio";
type Grant = { permission: Permission; access: "allowed" | "denied" | "notAsked" | "unknown" };

/** At Home while something is missing, and in Settings. */
export function PermissionsSection() {
  const heading = useId();
  const grants = useLive<Grant[]>("permissions") ?? [];
  // Meetings go on without the system audio.
  const missing = grants.filter(
    ({ permission, access }) => permission !== "systemAudio" && access !== "allowed",
  );
  const accessibilityMissing = missing.some(({ permission }) => permission === "accessibility");
  return (
    <section aria-labelledby={heading}>
      <h2 id={heading}>Permissions</h2>
      <p role="status">
        {missing.length > 0 &&
          "Dictation and changing shortcuts need all of these but the last. You can choose a speech model now."}
      </p>
      <div className="group">
        {grants.map((grant) => (
          <Row
            key={grant.permission}
            {...grant}
            waits={grant.permission === "inputMonitoring" && accessibilityMissing}
          />
        ))}
      </div>
    </section>
  );
}

const about: Record<Permission, { name: string; purpose: string; pane?: string }> = {
  microphone: {
    name: "Microphone",
    purpose: "To hear you while you dictate or record a meeting. The audio stays on this Mac.",
  },
  accessibility: {
    name: "Accessibility",
    purpose: "To paste the text, and to check that it goes into the field you chose.",
  },
  inputMonitoring: {
    name: "Input Monitoring",
    purpose: "To notice the dictation key while you use other apps. RYM does not keep what you type.",
  },
  systemAudio: {
    name: "System Audio",
    purpose:
      "To record what others say in a meeting. Without it, RYM records only your microphone. The audio stays on this Mac.",
    pane: "Screen & System Audio Recording",
  },
};

/** `waits`: macOS cannot ask for this one yet. */
function Row({ permission, access, waits }: Grant & { waits: boolean }) {
  const { name, purpose, pane } = about[permission];
  const button = (label: string, command: string) => (
    <button aria-label={`${label} (${name})`} onClick={() => invoke(command, { permission })}>
      {label}
    </button>
  );
  return (
    <div className="row">
      <div>
        <strong>{name}</strong>
        <p>{purpose}</p>
        {access !== "allowed" && waits && (
          <p>Allow Accessibility first. macOS then usually allows this too.</p>
        )}
        {access === "denied" && !waits && (
          <p>Not allowed. Turn on RYM under {pane ?? name} in System Settings.</p>
        )}
        {access === "unknown" && (
          <p>
            macOS does not say whether this is allowed. If RYM hears nothing in a meeting, look for it
            under {pane ?? name} in System Settings.
          </p>
        )}
      </div>
      {access === "allowed" ? (
        <span className="allowed">Allowed</span>
      ) : waits ? null : access !== "notAsked" ? (
        button("Open System Settings", "open_permission")
      ) : (
        button("Allow…", "request_permission")
      )}
    </div>
  );
}
