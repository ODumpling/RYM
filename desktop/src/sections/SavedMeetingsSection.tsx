import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { type SavedMeeting, useArchive } from "../archive";
import { hasModel, useModels } from "../models";
import { clock } from "../sound";
import { SpeakerEditor } from "../SpeakerEditor";
import { RequiredModel } from "./ModelsSection";

export function SavedMeetingsSection() {
  const archive = useArchive();
  const models = useModels();
  const hasSpeakerModel = hasModel(models ?? [], "speakers");
  const rows = (isInterrupted: boolean) =>
    archive?.meetings
      .filter(({ state }) => (state === "interrupted") === isInterrupted)
      .map((meeting) => (
        <Row key={meeting.id} {...{ meeting, hasSpeakerModel }} keepAudio={archive.keepAudio} />
      ));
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
              {models && !hasSpeakerModel && <RequiredModel purpose="speakers" />}
            </div>
          </div>
          {rows(false)}
        </div>
      )}
    </section>
  );
}

function Row(props: { meeting: SavedMeeting; keepAudio: boolean; hasSpeakerModel: boolean }) {
  const { meeting, keepAudio, hasSpeakerModel } = props;
  const { id, state, seconds, settled, missing, audio, problem, speakers } = meeting;
  const [showsSpeakers, setShowsSpeakers] = useState(false);
  const started = dates.format(id);
  const resume = () => invoke("resume_meeting", { id });
  const hasAudio = audio > 0;
  const isDone = state === "done";
  const isFinding = speakers.heard !== null;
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
        {(state === "processing" || isFinding) && (
          <progress
            aria-label={isFinding ? "Heard" : "Transcribed"}
            value={speakers.heard ?? settled}
            max={Math.max(seconds, 1)}
          />
        )}
        {isDone && !isFinding && speakers.problem && (
          <p>{`RYM could not find the speakers. ${speakers.problem}.`}</p>
        )}
        {isDone && !isFinding && hasAudio && !keepAudio && (missing > 0 || speakers.problem) && (
          <p>
            {missing > 0
              ? "The audio is still there, because it is the only copy of what is missing."
              : "The audio is still there, so that you can try again."}
          </p>
        )}
        {state !== "recording" && (
          <div className="actions below">
            {state === "interrupted" && hasAudio && <button onClick={resume}>Finish Transcript</button>}
            {state === "failed" && hasAudio && <button onClick={resume}>Try Again</button>}
            {isDone && missing > 0 && hasAudio && <button onClick={resume}>Retry Missing Parts</button>}
            {isDone && speakers.found && (
              <button aria-expanded={showsSpeakers} onClick={() => setShowsSpeakers(!showsSpeakers)}>
                {showsSpeakers ? "Hide Speakers" : "Show Speakers"}
              </button>
            )}
            {isDone && !isFinding && hasAudio && hasSpeakerModel && (
              <button onClick={() => invoke("find_speakers", { id })}>
                {speakers.found ? "Find Speakers Again" : "Find Speakers"}
              </button>
            )}
            {isDone && hasAudio && (
              <button onClick={() => invoke("delete_meeting_audio", { id })}>Delete Audio…</button>
            )}
            <button onClick={() => invoke("delete_meeting", { id })}>
              {state === "interrupted" ? "Discard…" : "Delete…"}
            </button>
          </div>
        )}
        {isDone && speakers.found && showsSpeakers && <SpeakerEditor meeting={id} />}
      </div>
    </div>
  );
}

function describe({ state, ended, settled, seconds, missing, speakers }: SavedMeeting) {
  const cut = ended === "disk" ? "The recording ended early, because the disk was full. " : "";
  const lost = ended === "interrupted" ? "RYM closed during the recording. " : "";
  if (speakers.heard !== null) return `Finding the speakers: ${clock(speakers.heard)} of ${clock(seconds)}`;
  switch (state) {
    case "recording":
      return settled > 0 ? `Recording. Transcribed until ${clock(settled)}.` : "Recording";
    case "interrupted":
      return settled < seconds
        ? `${lost || cut}The transcript is not finished: ${clock(settled)} of ${clock(seconds)}.`
        : `${lost || cut}RYM closed before it was done with the meeting.`;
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
