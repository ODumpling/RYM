import type { SavedMeeting } from "../archive";
import { clock } from "../sound";

export const dates = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

/** The state of a meeting in a few words. */
export function brief({ state, missing, speakers, settled, seconds, summed }: SavedMeeting) {
  if (speakers.heard !== null) return "Finding the speakers";
  if (summed !== null) return "Writing a summary";
  switch (state) {
    case "recording":
      return "Recording";
    case "interrupted":
      return "Not finished";
    case "processing":
      return `Transcribing, ${Math.floor((settled / Math.max(seconds, 1)) * 100)}%`;
    case "failed":
      return "Failed";
    case "done":
      return missing > 0 ? `Transcribed, but ${parts(missing)} could not be read` : "Transcribed";
  }
}

export function describe({ state, ended, settled, seconds, missing, speakers }: SavedMeeting) {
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
    case "done":
      return missing === 0
        ? `${lost || cut}Transcribed`
        : `${lost || cut}Transcribed, but ${parts(missing)} could not be read.`;
  }
}

const parts = (count: number) => (count === 1 ? "1 part" : `${count} parts`);

export function size(bytes: number) {
  const megabytes = bytes / 1e6;
  return megabytes < 1 ? "under 1 MB" : `${Math.round(megabytes)} MB`;
}
