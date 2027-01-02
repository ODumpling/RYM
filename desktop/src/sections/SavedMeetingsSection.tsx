import { invoke } from "@tauri-apps/api/core";
import { Info } from "../app/Info";
import { saved, useArchive } from "../archive";
import { hasModel, useModels } from "../models";
import { RequiredModel } from "./ModelsSection";
import { computer } from "../system";

/** What becomes of a meeting. */
export function SavedMeetingsSection() {
  const archive = useArchive();
  const models = useModels();
  return (
    <section aria-labelledby="meeting-settings">
      <h2 id="meeting-settings">Meetings</h2>
      {archive && (
        <div className="group">
          <div className="row">
            <div>
              <label htmlFor="keep-audio">
                <strong>Keep the audio after transcription</strong>
              </label>
              <Info label="the audio">
                <p>
                  RYM saves the audio of a meeting while it records, about 230 MB for an hour, and
                  transcribes it on {computer}. Nothing is sent anywhere.
                </p>
                <p>
                  With the audio, you can check a doubtful text, or find the speakers later. If this is off,
                  RYM deletes the audio once all of it is transcribed and the speakers are found. If
                  something fails, the audio stays until you retry or delete it.
                </p>
                <p>Saves to {archive.path}</p>
              </Info>
              <p id="keep-audio-use">{saved(archive)}</p>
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
                After a meeting, RYM finds out on {computer} which parts are from the same person. Only you can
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
