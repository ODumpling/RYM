import { invoke } from "@tauri-apps/api/core";
import { saved, useArchive } from "../archive";
import { type Meeting, useMeeting } from "../meeting";

export function MeetingSection() {
  const meeting = useMeeting();
  const archive = useArchive();
  return (
    <section aria-labelledby="meetings">
      <h2 id="meetings">Meetings</h2>
      {meeting && (
        <div className="group">
          <div className="row">
            <div>
              <strong>{titles[meeting.stage]}</strong>
              <p>
                Records your microphone and what you hear on this Mac. A small window shows it until you
                stop. RYM never pastes anything from a meeting. Ask the others before you record them.
              </p>
              {archive && <p>{saved(archive)}</p>}
              <div role="status">
                <p>{meeting.problem ?? meeting.warning}</p>
              </div>
              <Actions meeting={meeting} />
            </div>
          </div>
          {meeting.sources?.map(({ name, detail }) => (
            <div className="row" key={name}>
              <div>
                <strong>{name}</strong>
                <p>{detail}</p>
              </div>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

const titles: Record<Meeting["stage"], string> = {
  idle: "Not recording",
  starting: "Starting…",
  recording: "Recording a meeting",
  paused: "Paused",
};

function Actions({ meeting: { stage, muted } }: { meeting: Meeting }) {
  if (stage === "starting") return null;
  if (stage === "idle") {
    return (
      <div className="actions below">
        <button onClick={() => invoke("start_meeting")}>Start Meeting</button>
      </div>
    );
  }
  const paused = stage === "paused";
  return (
    <div className="actions below">
      <button onClick={() => invoke("pause_meeting", { paused: !paused })}>
        {paused ? "Resume" : "Pause"}
      </button>
      <button onClick={() => invoke("mute_meeting", { muted: !muted })}>{muted ? "Unmute Me" : "Mute Me"}</button>
      <button onClick={() => invoke("stop_meeting")}>Stop Meeting</button>
    </div>
  );
}
