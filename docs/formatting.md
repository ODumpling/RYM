# Formatting

Between the transcript and the paste, a language model can write a take in the style of its mode. RYM has no language model yet, so a mode of your own pastes the plain transcript. The step itself works, and this is how.

## What the user gets

"Transcript" is what RYM heard, with the [vocabulary](../README.md#vocabulary) applied. The vocabulary works in every mode, and before a language model gets the text.

| Case | Pasted | Offered in the overlay | History, if on |
| --- | --- | --- | --- |
| Plain mode | Transcript | | Transcript |
| No language model for the mode | Transcript, and the overlay says so | | Transcript |
| Formatted | Formatted text | | Formatted text |
| Formatted, but the focus changed | Nothing | Formatted text | Formatted text |
| Model unavailable, failed, too slow or no text | Nothing | Transcript | Transcript |
| Cancelled with Escape | Nothing | Transcript | Nothing |
| RYM quits, or loses a permission, during the formatting | Nothing | Transcript, unless RYM quits | Nothing |

- **Nothing is pasted after a failure.** You asked for a polite email, so a raw transcript in its place could go out unnoticed. Without any model there is nothing to wait for or to go wrong, so RYM pastes at once, as in plain mode.
- **What RYM heard is always there.** Copy Last Transcript in the menu has the newest one, before the vocabulary and any formatting, also after a successful paste and with the history off. It is only in memory, until the next transcript or until RYM quits. An offer in the overlay stays through later dictations until you copy or dismiss it.
- **The history keeps what RYM heard** next to the text, if they differ, and offers it as Copy Transcript. It has no copy of the step between the two, which is the transcript with the vocabulary but without formatting.
- **A take uses the vocabulary of the moment** when RYM has heard it, not of its start. A correction has no choice to keep, unlike a mode.
- **The overlay shows "Formatting… Esc to cancel".** Escape also reaches the app in front, as it does during a hands-free recording. During a recording, Escape discards only the recording. Changing a shortcut and Pause do not end the formatting.
- **The timeout is 30 s**, unless the provider sets another. It is a limit for something that hangs. A person who waits can press Escape.
- **A new take waits its turn.** It records at once, but is transcribed after the earlier one has ended. So the texts arrive in the order you spoke them, and a take never takes away the formatting of another.
- **The paste is as careful as without formatting.** RYM remembers the field at the start of the take and compares it just before the paste. If you typed or selected something in the same field meanwhile, the text goes there.

## For a provider

The engine (`src/format.rs`) asks for a `Provider` with the mode that was active when the take started. `desktop/src-tauri/src/formatting.rs` chooses it, once the transcript is there. The closure of a provider

- gets a `Request` with the transcript after the vocabulary, the mode, `time_left()` and `is_cancelled()`,
- runs on a thread of its own and may block. The engine does not wait for one that hangs, and drops a late answer,
- returns the whole text. The engine trims it, and takes an empty one as a failure,
- returns an error that is a sentence for the user. RYM also logs it, so it must not quote the text, the prompt or a key. The engine leaves out the causes of an error and the message of a panic for the same reason.

Each take has one paste function, which is used up by its call. So no order of events can paste a take twice.

In the tests, `RYM_FORMAT_FILE` stands in for a provider: the app waits for that file and takes its content as the answer.
