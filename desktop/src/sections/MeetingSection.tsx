import { invoke } from "@tauri-apps/api/core";
import { saved, useArchive } from "../archive";
import { Empty, Page } from "../app/Page";
import { useGo } from "../app/place";
import { Sliders } from "../app/icons";
import { type Meeting, useMeeting } from "../meeting";
import { computer } from "../system";

/** Recording one, and the way to the saved ones, which have a window of their own. */
export function MeetingsPage({ hidden }: { hidden: boolean }) {
  const go = useGo();
  const meeting = useMeeting();
  const archive = useArchive();
  return (
    <Page
      title="Meetings"
      hidden={hidden}
      action={
        <button className="round" aria-label="Meeting settings" onClick={() => go("settings/meetings")}>
          <Sliders />
        </button>
      }
    >
      {meeting && (
        <div className="group">
          <div className="row">
            <div>
              <strong>{titles[meeting.stage]}</strong>
              <p>
                Records your microphone and what you hear on {computer}. A small window shows it until you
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
      {archive?.meetings.length === 0 && (
        <Empty title="No meetings yet">
          <p>The ones that you record are here to read, search, play and export.</p>
        </Empty>
      )}
      {archive && archive.meetings.length > 0 && (
        <section aria-labelledby="saved-meetings">
          <h2 id="saved-meetings">Saved Meetings</h2>
          <div className="group">
            <div className="row">
              <div>
                <strong>{count(archive.meetings.length)}</strong>
                <p>Read, search, play and export them, or delete them.</p>
              </div>
              <button onClick={() => invoke("show_meetings")}>Show Meetings</button>
            </div>
          </div>
        </section>
      )}
    </Page>
  );
}

const count = (meetings: number) => (meetings === 1 ? "1 meeting" : `${meetings} meetings`);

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
