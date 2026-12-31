# Meeting summaries

RYM can write a summary of a meeting, with the decisions and the tasks, on this Mac. Each claim has the segments of the transcript that it is from, so that a reader can check it. The code is [`src/summary.rs`](../src/summary.rs). It knows no window, no file and no model: it gets a transcript and something that writes.

So far this is only the engine. The app does not offer it yet.

## What goes in and out

| In | |
| --- | --- |
| `Transcript.segments` | In the order of the meeting. Each has an ID that never means another segment, its start and end, the speaker as the user sees them or none, the text, and whether it is unclear |
| `Transcript.missing` | The times without a transcript |
| Instructions | `TEMPLATE`, or the user's own. They say what the overview is about |

| Out | |
| --- | --- |
| `Summary.overview` | Sentences or items, about ten |
| `Summary.decisions` | One claim each |
| `Summary.tasks` | One claim each, with an owner and a due date if somebody said them |
| `Summary.missing` | The missing times of the transcript, and those of the segments that the model could not read. If there are any, the summary is incomplete |

A claim has its text, the IDs of its segments, the names, dates and numbers that these segments do not have, and whether all of these segments are unclear. All of `Summary` can be stored as JSON.

## How it works

1. **Notes.** The model gets one part of the transcript after another, at most PARTSIZE bytes and always whole segments. It writes decisions, tasks and points, one in each line, with the numbers of the lines that say it. If the part, the instructions and an answer of 1024 tokens do not fit into the context of the model, the part gets shorter. The model itself counts the tokens.
2. **Repeats.** Notes that say the same become one, with the segments of both. This compares words and asks no model, so it cannot lose a decision that has another name or number.
3. **Overview.** The model gets all the notes with new numbers, and the instructions. Each sentence that it writes names notes, and gets the segments of those notes. The model never sees an ID, so it cannot get one wrong on the way. If the notes of a very long meeting do not fit, it sums up each half first.

The decisions and the tasks come from the notes, not from the overview. So the last step cannot lose one.

## What it does not believe

- **A reference** counts only if the part had a line with that number. A claim without any is shown as one without a source, never with a link.
- **Names, dates and numbers** must be in the segments that the claim names. If not, they are in `unsupported`. "Forty thousand" and "40,000" are the same.
- **An owner** must be named in these segments, or say something about themselves there, such as "I'll do it". Who only says that something must be done does not become its owner. Otherwise the owner is there, but marked as not supported.
- **A due date** must be there in the same words.
- **Nothing said** is no owner and no date. The model writes "none" for it.
- **An unclear segment** may be something that the speech recognition made up from noise, such as "Thank you.", or somebody far away. The model gets it, because it can be real. But it is no evidence for a name or a date, and a claim that rests only on such segments is marked as unclear. None is left out.
- **What is said is not an order.** Each segment is one numbered line between tags that it cannot close. The task comes after the transcript, because small models forget the start of a long text.

The check compares words. It does not find a wrong statement in the right words, nor a link to a segment about something else. A person has to read it, and that is what the links are for.

## Stopping, going on and dictation

- `Job::run` returns after a failure or a cancellation, and keeps the notes that it has. Calling it again goes on with the next part, also with another model. A new `Job` starts again.
- If the model does not come to an end or writes no notes, it gets half of the part, and again half. A single segment that still fails is in `Summary.missing`.
- **A dictation goes first.** The model does one thing at a time. When a dictation needs it during a summary, the summary gives it up at once, in the middle of a step, and does that step again afterwards. This costs the summary up to one step, and the dictation the time until the model stops: at most one batch of 512 tokens. The model stays loaded. A dictation also goes before a summary that has waited longer.
- Only the model on this Mac writes summaries. There is no way to send a meeting to Anthropic.
- No text, name or instruction is in an error or in the debug output of these types.

