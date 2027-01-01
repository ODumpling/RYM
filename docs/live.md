# Text while you speak

Whisper reads a whole clip at once. For text while the audio still comes, [`src/live.rs`](../src/live.rs) gives it windows of the newest audio. The overlay uses that for the preview of a dictation. It can also follow a meeting of any length, one instance for each source of sound.

## How it works

- The window grows. Whoever wants the newest text has all of the window read again. That text is **provisional**: the next reading replaces it.
- The window ends at a pause of 0.7 s. From 10 s on, a pause of 0.24 s is enough. At 15 s it ends at the quietest place of the last 5 s. Its last reading is **stable** and never changes.
- The next window starts where the last one ended. No audio is in two windows, so no word comes twice. Somebody who speaks for 15 s without any gap can have one word cut in half there. It did not happen in the clips below.
- Each segment has a start and an end on the clock of the caller. A gap in the audio ends the window.
- At most 16 s of audio is in memory, however long the recording is.
- A slow model gives fewer updates. Nothing waits in a queue: the next reading has all the audio since the last one.

In a dictation, both kinds of text are only for the overlay. What RYM pastes is a reading of the complete recording, as without a preview. The preview gives up as soon as the key goes up. Whisper can only stop between two passes, so that can take as long as one pass. If the shortest pass takes more than half a second, there is no preview: the text would lag behind the voice.

All results below are from a macOS 26.6 VM on an Apple M3 Pro, without a GPU for Whisper, and mostly with the small model `base.en`. **The times are those of the VM, not of your Mac.** They only show how the ways compare. [Times on a Mac](timings.md).

## Why these windows

Wrong words of each way to divide the audio, with `base.en`, from the prototype:

| Fixture | Words | Complete clip | 10 s windows with 3 s in common, joined by their words | Stable once two readings agree | Windows that end at a pause |
| --- | --- | --- | --- | --- | --- |
| `meeting`, one sentence | 15 | 2 | 2 | 2 | 2 |
| `short`, 1.3 s | 5 | 0 | 0 | 0 | 0 |
| `pauses`, 0.9 to 4 s between sentences | 54 | 0 | 0 | 0 | 0 |
| `repeats`, "the red box, the red box" | 80 | 0 | 87 | 0 | 0 |
| `silent`, 12 and 25 s of silence | 14 | 0 | 0 | 0 | 0 |
| `nopause`, 30 s without a pause | 128 | 1 | 1 | 0 | 1 |
| `long`, 76 s | 261 | 2 | not measured | not measured | 2 |

- Joining overlaps by their words fails when the speaker repeats a phrase.
- Waiting until two readings agree makes as few errors, but needs every window again and again, also when nobody looks at the provisional text, as in a meeting. It read `nopause` for 38 s, longer than the audio lasts. Windows that end at a pause need one reading each.
- The last column is the code that RYM has.

## Why the final text comes from the complete recording

The windows have as few wrong words as the complete clip, and their last reading is done sooner. But a window ends without knowing the next sentence, so commas and capitals are worse: "The library, last spring, the city asked us" for "the library. Last spring, the city asked us". The complete clip stays the source of what is pasted.

One run of `scripts/live.sh`, with a reading every 0.5 s at most:

| Fixture | Audio | First text | Complete clip read | Last window read |
| --- | --- | --- | --- | --- |
| `short` | 1.3 s | 0.8 s | 0.8 s | 0.5 s |
| `meeting` | 4.8 s | 0.7 s | 1.1 s | 0.7 s |
| `pauses` | 25 s | 0.7 s | 3.3 s | 0.4 s |
| `repeats` | 26 s | 1.5 s | 4.4 s | 1.9 s |
| `nopause` | 31 s | 1.4 s | 6.0 s | 1.1 s |
| `silent` | 40 s | 0.8 s after the first word | 1.6 s | 0.6 s |
| `long` | 76 s | 0.8 s | 14.0 s | 1.2 s |

The first text counts from the start of the recording, the last two columns from its end. The decoder was busy for half to nearly all of the time. Here, Whisper may try again when it doubts a stable text, as a transcript of a meeting needs it. The preview in the app never tries twice and rests between the readings, for twice as long as one took but at most 2 s.

In the app, with the 4.8 s fixture, the text was in the field 1.52 s (1.30–1.75) after the release with the preview, and 1.45 s (1.31–1.61) without it: medians of 12 takes each, in turns, with releases at different moments of a reading. That is 5% more, less than the takes differ among themselves. The first words were on the screen 0.9 to 1.2 s after the press. `scripts/desktop-test.sh preview` measures this.

## Memory

The peak for all these clips was 631 MB with complete clips only and 775 MB with live text too, in the VM and with `base.en`. The 144 MB are a second state of the decoder. It is needed: with one state for both, the text of a complete clip changed after a live reading. The example checks after each clip that it does not. The default model was not measured, because it is too slow for a preview in the VM. The app took 507 MB after a take with the preview and 395 MB without. RYM frees this memory when you switch the preview off.

## Speech that is hard to hear

A window without speech should not be read, because Whisper invents words for noise. But a wrong guess would lose words for good. So the loudness decides only where a window ends. Audio is dropped unread only if it is soft, below -40 dB of full scale, and also even, with less than 0.2 s that is 6 dB above the background. One loud frame of 30 ms is enough to keep it. The rest is for Whisper to judge.

Wrong words, complete clip and windows, with speech from `say` and sounds made for this:

| Sound | Words | Complete clip | Windows | Windows, default model |
| --- | --- | --- | --- | --- |
| Speech, noise 10 dB softer | 60 | 3 | 5 | |
| Speech, noise 5 dB softer | 60 | 3 | 7 | 3 |
| Speech, music 10 dB softer | 60 | 1 | 1 | |
| Speech, music 5 dB softer | 60 | 1 | 1 | |
| 44 s of fast speech without a pause | 221 | 4 | 5 | |
| The same, compressed until it is as loud everywhere | 221 | nothing | 27 | |
| A voice 26 dB softer, right after a loud one | 35 | 2 | 3 | |
| Quiet room, or a muted input | 0 | nothing | nothing | nothing |
| Fan, hiss or music, without speech | 0 | nothing | nothing | "Thank you." or "so" for most windows |
| Loud typing, without speech | 0 | 0 to 11 words, another number each time | nothing | "Thank you." |

- The first rule asked for 10 dB above the background, as the check for silence of a complete clip still does. It lost the soft voice and the compressed speech without a trace, and cut the speech in noise in the middle of words, with 38 of 60 wrong.
- `base.en` says how likely it is that nobody speaks. That was at least 0.44 for the sounds without speech and at most 0.13 for speech, so text above 0.4 is dropped. The default model always says 0, so it invents words for loud noise, as it does for a complete clip.

## A sentence that comes twice

`Transcriber::read` has the encoder look only at the sound and a little more, not at 30 s. If that is too little, Whisper writes the last sentence again at the end, in no time: "Yes, good morning. Yes, good morning." for one "Yes, good morning." The first value was 128 positions more than the sound has, at 50 for a second. It was chosen with `base.en`, which has no trouble with it. The default model does. In the hour of [journey.md](journey.md), read in real time, 45 of 574 segments were such repeats, and 47 of 582 when it ran again.

The 470 windows of that hour, in the VM:

| Positions more than the sound | Default model: repeats | Wrong words, microphone and system audio | Time | `base.en`: repeats | Wrong words | Time |
| --- | --- | --- | --- | --- | --- | --- |
| 128 | 45 | 10.2%, 17.6% | not measured alone | **0** | 4.8%, 4.9% | 355 to 358 s |
| 384 | 3 | 4.5%, 4.0% | 1612 s | 0 | 3.7%, 4.6% | 387 s |
| 640 | **0** | 2.7%, 3.5% | 2171 s | 0 | 3.7%, 4.6% | 425 s |

Only 5 of these windows are 12 s or longer, where 640 more are more than all 1500. So the sound of both tracks was also cut into 266 pieces of 12 to 15.5 s:

| Positions | Default model: repeats | Wrong words | Time | `base.en`: repeats | Wrong words | Time |
| --- | --- | --- | --- | --- | --- | --- |
| 1024 | 36 | 18.0% | 1293 s | | | |
| 1280 | 3 | 6.2% | 1668 s | 0 | 4.7% | 385 s |
| 1500, all | 0 | 3.3% | 2103 s | 0 | 8.5%, because it left out all after a pause in some pieces | 398 s |

The readings with all 1500 had no limit on the length of the text, which RYM has. So these numbers compare the ways, and are not exactly those of RYM.

So the default model gets 640 more, and all 1500 from 12 s on. RYM knows such a model by its decoder, which has fewer layers than its encoder. Other models with a decoder that was cut down get the same, but none of them was tested. Any other model has 128 more, as before. 1500 is no multiple of 256, so whisper.cpp also reads 36 positions that it did not write. That is why these readings use the state for complete clips, where nothing else ever writes there.

- A repeat is a segment with the last words of the one before it, in less than 0.1 s for each word. Wrong words also count "11" for "eleven".
- In 10 min of two [AMI meetings](meetings.md#what-was-tested) (CC BY 4.0), 124 windows, the default model took 287 s with 128, 537 s with 640, and 922 s with the complete encoder. One reading of 1.3 s had two words twice with each value but the complete encoder. So this is rare now, and not impossible.
- RYM does not drop equal text, because people do say "Yes. Yes." A test plays a sentence once and twice, and expects it as often. Of the very same sound three times in one reading, the default model writes one sentence, also with the complete encoder.
- A complete clip always has all 1500. So with a file of your own such as `base.en`, a dictation can lose what comes after a pause. That is not new, and the default model did not do it in these pieces.
- The **preview** of a dictation still uses 128. With the default model, it can show a sentence twice until the next reading. More would make each reading slower, and if the shortest one takes more than half a second, there is no preview. How much slower that is on a GPU, nobody has measured.
- The time above is that of a VM without a GPU. With 640, a reading with the default model takes nearly twice as long as with 128. The [hour in real time](journey.md#the-engine-without-a-window) took 115 min of CPU time in place of 46, and was 41 s behind at most, in place of 22. Part of that can be from other work on the same Mac. **Not tested on a real Mac:** whether a meeting with two tracks still keeps up there. That is the first thing to check, before the preview gets more than 128 too.
- What a dictation pastes is read with the complete encoder. All 43 windows of the hour that had repeats have none that way, and neither have the 124 of the AMI meetings.

## Measure it again

```sh
scripts/live.sh        # makes the first table's clips and compares both ways
```
