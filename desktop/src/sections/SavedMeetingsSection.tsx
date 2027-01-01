import { invoke } from "@tauri-apps/api/core";
import { useArchive } from "../archive";
import { hasModel, useModels } from "../models";
import { RequiredModel } from "./ModelsSection";

/** What becomes of a meeting. The meetings themselves have a window of their own. */
export function SavedMeetingsSection() {
  const archive = useArchive();
  const models = useModels();
  return (
    <section aria-labelledby="saved-meetings">
      <h2 id="saved-meetings">Saved Meetings</h2>
      {archive && (
        <div className="group">
          <div className="row">
            <div>
              <strong>{count(archive.meetings.length)}</strong>
              <p>Read, search, play and export them, or delete them.</p>
              <div className="actions below">
                <button onClick={() => invoke("show_meetings")}>Show Meetings</button>
              </div>
            </div>
          </div>
          <div className="row">
            <div>
              <label htmlFor="keep-audio">
                <strong>Keep the audio after transcription</strong>
              </label>
              <div id="keep-audio-use">
                <p>
                  RYM saves the audio of a meeting while it records, about 230 MB for an hour, and
                  transcribes it on this Mac. Nothing is sent anywhere.
                </p>
                <p>
                  With the audio, you can check a doubtful text, or find the speakers later. If this is off,
                  RYM deletes the audio once all of it is transcribed and the speakers are found. If
                  something fails, the audio stays until you retry or delete it.
                </p>
                <p>Saves to {archive.path}</p>
              </div>
              <div role="status">{archive.problem && <p>{archive.problem}</p>}</div>
            </div>
            <input
              id="keep-audio"
              type="checkbox"
              aria-describedby="keep-audio-use"
              checked={archive.keepAudio}
              onChange={(event) => invoke("keep_meeting_audio", { keep: event.target.checked })}
            />
          </div>
          <div className="row">
            <div>
              <strong>Find the speakers</strong>
              <p>
                After a meeting, RYM finds out on this Mac which parts are from the same person. Only you can
                give them names.
              </p>
              {models && !hasModel(models, "speakers") && <RequiredModel purpose="speakers" />}
            </div>
          </div>
        </div>
      )}
    </section>
  );
}

function count(meetings: number) {
  if (meetings === 0) return "No meetings yet";
  return meetings === 1 ? "1 meeting" : `${meetings} meetings`;
}
