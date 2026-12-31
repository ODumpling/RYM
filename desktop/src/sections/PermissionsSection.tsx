import { invoke } from "@tauri-apps/api/core";
import { useLive } from "../live";

/** These mirror src-tauri/src/permissions.rs. */
type Permission = "microphone" | "accessibility" | "inputMonitoring";
type Grant = { permission: Permission; access: "allowed" | "denied" | "notAsked" };

export function PermissionsSection() {
  const grants = useLive<Grant[]>("permissions") ?? [];
  const missing = grants.filter(({ access }) => access !== "allowed");
  const accessibilityMissing = missing.some(({ permission }) => permission === "accessibility");
  return (
    <section aria-labelledby="permissions">
      <h2 id="permissions">Permissions</h2>
      <p role="status">
        {missing.length > 0 &&
          "Dictation stays off until macOS allows all of these. You can change every other setting now."}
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

const about: Record<Permission, { name: string; purpose: string }> = {
  microphone: {
    name: "Microphone",
    purpose: "To hear you while you dictate. The audio stays on this Mac.",
  },
  accessibility: {
    name: "Accessibility",
    purpose: "To paste the text, and to check that it goes into the field you chose.",
  },
  inputMonitoring: {
    name: "Input Monitoring",
    purpose: "To notice the dictation key while you use other apps. RYM does not keep what you type.",
  },
};

/** `waits`: macOS cannot ask for this one yet. */
function Row({ permission, access, waits }: Grant & { waits: boolean }) {
  const { name, purpose } = about[permission];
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
          <p>Not allowed. Turn on RYM under {name} in System Settings.</p>
        )}
      </div>
      {access === "allowed" ? (
        <span className="allowed">Allowed</span>
      ) : waits ? null : access === "denied" ? (
        button("Open System Settings", "open_permission")
      ) : (
        button("Allow…", "request_permission")
      )}
    </div>
  );
}
