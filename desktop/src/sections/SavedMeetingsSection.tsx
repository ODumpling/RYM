import { invoke } from "@tauri-apps/api/core";
import { type SavedMeeting, useArchive } from "../archive";
import { clock } from "../sound";

export function SavedMeetingsSection() {
  const archive = useArchive();
  const rows = (isInterrupted: boolean) =>
    archive?.meetings
      .filter(({ state }) => (state === "interrupted") === isInterrupted)
      .map((meeting) => <Row key={meeting.id} meeting={meeting} keepAudio={archive.keepAudio} />);
  return (
    <section aria-labelledby="saved-meetings">
      <h2 id="saved-meetings">Saved Meetings</h2>
      {archive && (
        <div className="group">
          {/* Settings opens for these, so they must be in sight. */}
          {rows(true)}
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
                  With the audio, you can check a doubtful text. If this is off, RYM deletes the audio once
                  all of it is transcribed. If a part fails, the audio stays until you retry or delete it.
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
          {rows(false)}
        </div>
      )}
    </section>
  );
}

function Row({ meeting, keepAudio }: { meeting: SavedMeeting; keepAudio: boolean }) {
  const { id, state, seconds, settled, missing, audio, problem } = meeting;
  const started = dates.format(id);
  const resume = () => invoke("resume_meeting", { id });
  const hasAudio = audio > 0;
  return (
    <div className="row" role="group" aria-label={`Meeting of ${started}`}>
      <div>
        <strong>
          <time dateTime={new Date(id).toISOString()}>{started}</time>
        </strong>
        <p className="numbers">
          {clock(seconds)}, {hasAudio ? `${size(audio)} of audio` : "no audio"}
        </p>
        <div role="status">
          <p>{describe(meeting)}</p>
        </div>
        {problem && <p>{problem}</p>}
        {state === "processing" && (
          <progress aria-label="Transcribed" value={settled} max={Math.max(seconds, 1)} />
        )}
        {state === "done" && missing > 0 && hasAudio && !keepAudio && (
          <p>The audio is still there, because it is the only copy of what is missing.</p>
        )}
        {state !== "recording" && (
          <div className="actions below">
            {state === "interrupted" && hasAudio && <button onClick={resume}>Finish Transcript</button>}
            {state === "failed" && hasAudio && <button onClick={resume}>Try Again</button>}
            {state === "done" && missing > 0 && hasAudio && <button onClick={resume}>Retry Missing Parts</button>}
            {state === "done" && hasAudio && (
              <button onClick={() => invoke("delete_meeting_audio", { id })}>Delete Audio…</button>
            )}
            <button onClick={() => invoke("delete_meeting", { id })}>
              {state === "interrupted" ? "Discard…" : "Delete…"}
            </button>
          </div>
        )}
      </div>
    </div>
  );
}

function describe({ state, ended, settled, seconds, missing }: SavedMeeting) {
  const cut = ended === "disk" ? "The recording ended early, because the disk was full. " : "";
  const lost = ended === "interrupted" ? "RYM closed during the recording. " : "";
  switch (state) {
    case "recording":
      return settled > 0 ? `Recording. Transcribed until ${clock(settled)}.` : "Recording";
    case "interrupted":
      return `${lost || cut}The transcript is not finished: ${clock(settled)} of ${clock(seconds)}.`;
    case "processing":
      return `Transcribing: ${clock(settled)} of ${clock(seconds)}`;
    case "failed":
      return "RYM could not finish the transcript.";
    case "done": {
      if (missing === 0) return `${lost || cut}Transcribed`;
      const parts = missing === 1 ? "1 part" : `${missing} parts`;
      return `${lost || cut}Transcribed, but ${parts} could not be read.`;
    }
  }
}

function size(bytes: number) {
  const megabytes = bytes / 1e6;
  return megabytes < 1 ? "under 1 MB" : `${Math.round(megabytes)} MB`;
}

const dates = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
