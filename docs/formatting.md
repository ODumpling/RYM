# Formatting

Between the transcript and the paste, a language model can write a take in the style of its mode. Each mode of your own names its model: none, or the one [on this Mac](language-model.md). RYM never changes from one to another by itself.

## What the user gets

"Transcript" is what RYM heard, with the [vocabulary](../README.md#vocabulary) applied. The vocabulary works in every mode, and before a language model gets the text.

| Case | Pasted | Offered in the overlay | History, if on |
| --- | --- | --- | --- |
| Plain mode | Transcript | | Transcript |
| No language model for the mode | Transcript, and the overlay says so | | Transcript |
| Formatted | Formatted text | | Formatted text |
| Formatted, but the focus changed | Nothing | Formatted text | Formatted text |
| Formatted from only the start of the selected text | Nothing | Formatted text | Formatted text |
| Model unavailable, failed, too slow or no text | Nothing | Transcript | Transcript |
| Cancelled with Escape | Nothing | Transcript | Nothing |
| RYM quits, or loses a permission, during the formatting | Nothing | Transcript, unless RYM quits | Nothing |

- **Nothing is pasted after a failure.** You asked for a polite email, so a raw transcript in its place could go out unnoticed. Without any model there is nothing to wait for or to go wrong, so RYM pastes at once, as in plain mode.
- **What RYM heard is always there.** Copy Last Transcript in the menu has the newest one, before the vocabulary and any formatting, also after a successful paste and with the history off. It is only in memory, until the next transcript or until RYM quits. An offer in the overlay stays through later dictations until you copy or dismiss it.
- **The history keeps what RYM heard** next to the text, if they differ, and offers it as Copy Transcript. It has no copy of the step between the two, which is the transcript with the vocabulary but without formatting.
- **A take uses the vocabulary of the moment** when RYM has heard it, not of its start. A correction has no choice to keep, unlike a mode.
- **The overlay shows "Formatting… Esc to cancel".** Escape also reaches the app in front, as it does during a hands-free recording. During a recording, Escape discards only the recording. Changing a shortcut and Pause do not end the formatting.
- **The timeout is 60 s** for the model on this Mac, which it may have to load first, and 30 s for a provider that sets no other. It is a limit for something that hangs. A person who waits can press Escape.
- **A new take waits its turn.** It records at once, but is transcribed after the earlier one has ended. So the texts arrive in the order you spoke them, and a take never takes away the formatting of another.
- **The paste is as careful as without formatting.** RYM remembers the field at the start of the take and compares it just before the paste. If you typed or selected something in the same field meanwhile, the text goes there.

## Extra text

A mode can also use the selected text and the clipboard, so that you can select a paragraph and say "make this shorter". Each has its own switch in the mode, and both are off at first. For a mode without a language model, RYM reads neither, whatever the switches say.

- **Only for this dictation.** RYM reads what is on once, when the take starts, and never asks macOS for the rest. It frees the text when the take ends or is cancelled. A language model that was cancelled frees it when it stops.
- **The recording does not wait for it.** When the transcript is there, RYM waits up to 1 s more for an app that has not answered.
- **Reading a selection changes nothing.** RYM asks for it through Accessibility and never presses Copy.
- **It skips** password fields, a clipboard that its app marked as private, as password managers do, and a clipboard with a picture or files. Some apps do not say what is selected.
- **It reads at most 4,000 bytes of each**, about 650 English words. If the selected text is longer, RYM does not paste the result, because that would replace the part it did not read. The overlay offers it instead.
- **The overlay says what RYM uses**, or why it cannot, from the recording to the end of the formatting.
- **A language model can follow orders in it**, although RYM tells it not to. The [model on this Mac](language-model.md#why-this-model) often did in our tests. Read the result if you did not write the extra text yourself.
- **It is in no log and not in the history.** The history has what the language model wrote, which can repeat it.
- **It stays on this Mac**, unless you allow a remote provider to get it. That is a permission of its own, for each mode and each of the two. Turning the switch off takes it back, also for a dictation that was not sent yet. A copy of the mode does not get it. RYM has no remote provider yet, and no way to give that permission.

## For a provider

The engine (`src/format.rs`) asks for a `Provider` with the mode that was active when the take started. `desktop/src-tauri/src/formatting.rs` chooses it, once the transcript is there. The closure of a provider

- gets a `Request` with the transcript after the vocabulary, the mode, the context, `time_left()` and `is_cancelled()`,
- runs on a thread of its own and may block. The engine does not wait for one that hangs, and drops a late answer,
- returns the whole text. The engine trims it, and takes an empty one as a failure,
- returns an error that is a sentence for the user. RYM also logs it, so it must not quote the text, the prompt or a key. The engine leaves out the causes of an error and the message of a panic for the same reason.

A provider states its `Place`. The engine leaves out of the `context` of a `Remote` one everything that the user did not allow with `Access::Remote`, both when the take started and just before the closure runs, so the closure cannot send it. `formatting::mode` asks for the provider when a take starts, too, so that RYM does not even read what it would leave out. So choosing a provider must be quick.

`context.quoted()` has the text for a prompt, between tags that the text cannot close, with where it is from and whether it is cut. Use it in every provider, next to the transcript.

Each take has one paste function, which is used up by its call. So no order of events can paste a take twice.

In the tests, `RYM_FORMAT_FILE` stands in for the model on this Mac: the app waits for that file and takes its content as the answer, with the quoted context in place of `{context}`.
