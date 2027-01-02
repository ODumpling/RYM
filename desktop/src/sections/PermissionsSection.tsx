import { invoke } from "@tauri-apps/api/core";
import { useId } from "react";
import { useLive } from "../live";
import { isMac } from "../system";

/** These mirror src-tauri/src/permissions.rs. */
type Permission = "microphone" | "accessibility" | "inputMonitoring" | "systemAudio";
type Grant = { permission: Permission; access: "allowed" | "denied" | "notAsked" | "unknown" };

/** At Home while something is missing, and in Settings. */
export function PermissionsSection() {
  const heading = useId();
  const grants = (useLive<Grant[]>("permissions") ?? []).flatMap((grant) => {
    const about = (isMac ? onMac : onLinux)[grant.permission];
    return about ? [{ ...grant, about }] : [];
  });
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
          `Dictation and changing shortcuts need ${isMac ? "all of these but the last" : "both of these"}. You can choose a speech model now.`}
      </p>
      <div className="group">
        {grants.map((grant) => (
          <Row
            key={grant.permission}
            {...grant}
            waits={isMac && grant.permission === "inputMonitoring" && accessibilityMissing}
          />
        ))}
      </div>
    </section>
  );
}

type About = { name: string; purpose: string; denied: string };

const inSettings = (pane: string) => `Not allowed. Turn on RYM under ${pane} in System Settings.`;

const onMac: Record<Permission, About> = {
  microphone: {
    name: "Microphone",
    purpose: "To hear you while you dictate or record a meeting. The audio stays on this Mac.",
    denied: inSettings("Microphone"),
  },
  accessibility: {
    name: "Accessibility",
    purpose: "To paste the text, and to check that it goes into the field you chose.",
    denied: inSettings("Accessibility"),
  },
  inputMonitoring: {
    name: "Input Monitoring",
    purpose: "To notice the dictation key while you use other apps. RYM does not keep what you type.",
    denied: inSettings("Input Monitoring"),
  },
  systemAudio: {
    name: "System Audio",
    purpose:
      "To record what others say in a meeting. Without it, RYM records only your microphone. The audio stays on this Mac.",
    denied: inSettings("Screen & System Audio Recording"),
  },
};

/** Linux lets every program record, so the other two are missing. */
const onLinux: Partial<Record<Permission, About>> = {
  inputMonitoring: {
    name: "Keyboard",
    purpose:
      "To notice the dictation key while you use other apps, and to press the keys that paste. Linux " +
      "allows this to members of the group “input”. Every program that you run can then see what you " +
      "type, not only RYM. RYM does not keep it. If no window asks for your password, run “sudo usermod " +
      "-aG input $USER” in a terminal.",
    denied: "You are in the group now. Restart the computer, so that it counts.",
  },
  accessibility: {
    name: "Desktop",
    purpose: "To paste the text, and to check that it goes into the window you chose.",
    denied:
      "Your desktop does not let RYM do this. It works on Hyprland, Sway and others that have the " +
      "same Wayland protocols, but not on GNOME or X11.",
  },
};

/** `waits`: macOS cannot ask for this one yet. */
function Row({ permission, access, about, waits }: Grant & { about: About; waits: boolean }) {
  const { name, purpose, denied } = about;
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
        {access === "denied" && !waits && <p>{denied}</p>}
        {access === "unknown" && (
          <p>
            macOS does not say whether this is allowed. If RYM hears nothing in a meeting, look for it
            under Screen &amp; System Audio Recording in System Settings.
          </p>
        )}
      </div>
      {access === "allowed" ? (
        <span className="allowed">Allowed</span>
      ) : waits ? null : access !== "notAsked" ? (
        isMac && button("Open System Settings", "open_permission")
      ) : (
        button("Allow…", "request_permission")
      )}
    </div>
  );
}
