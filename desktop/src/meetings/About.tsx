import { invoke } from "@tauri-apps/api/core";
import type { SavedMeeting } from "../archive";
import { Field } from "../Field";
import { hasBrokenModel, hasModel, useModels } from "../models";
import { clock } from "../sound";
import { dates, describe, size } from "./state";

type Props = {
  meeting: SavedMeeting;
  keepAudio: boolean;
  /** Tells the user why something did not work. */
  tell: (problem: string) => void;
};

/** What a meeting is, how it is going, and what can be done with all of it. */
export function About({ meeting, keepAudio, tell }: Props) {
  const { id, title, state, seconds, settled, missing, audio, problem, speakers, summed } = meeting;
  const models = useModels();
  const hasSpeakerModel = hasModel(models ?? [], "speakers");
  const resume = () => invoke("resume_meeting", { id });
  const hasAudio = audio > 0;
  const isDone = state === "done";
  const isFinding = speakers.heard !== null;
  // Only one job at a time works on a meeting, so these wait for the summary.
  const canWork = hasAudio && summed === null;
  return (
    <header>
      <h1>
        <Field
          key={title}
          label="Title"
          value={title}
          save={(title) => void invoke("rename_meeting", { id, title }).catch(tell)}
        />
      </h1>
      <p className="numbers">
        <time dateTime={new Date(id).toISOString()}>{dates.format(id)}</time>
        {`, ${clock(seconds)}, ${hasAudio ? `${size(audio)} of audio` : "no audio"}`}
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
      {isDone && !speakers.found && hasAudio && models && !hasSpeakerModel && (
        <p>
          {hasBrokenModel(models, "speakers")
            ? "The speaker model does not work. To find out who speaks, RYM needs one that does: see Models in Settings."
            : "To find out who speaks, RYM needs a speaker model. Download one in Settings."}
        </p>
      )}
      {state !== "recording" && (
        <div className="actions below">
          {state === "interrupted" && canWork && <button onClick={resume}>Finish Transcript</button>}
          {state === "failed" && canWork && <button onClick={resume}>Try Again</button>}
          {isDone && missing > 0 && canWork && <button onClick={resume}>Retry Missing Parts</button>}
          {isDone && !isFinding && canWork && hasSpeakerModel && (
            <button onClick={() => invoke("find_speakers", { id })}>
              {speakers.found ? "Find Speakers Again" : "Find Speakers"}
            </button>
          )}
          {isDone && canWork && (
            <button onClick={() => invoke("delete_meeting_audio", { id })}>Delete Audio…</button>
          )}
          <button onClick={() => invoke("delete_meeting", { id })}>
            {state === "interrupted" ? "Discard…" : "Delete…"}
          </button>
        </div>
      )}
    </header>
  );
}
