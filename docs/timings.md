# How fast the app and the command-line tool are

Measured on an M3 Pro with macOS 26.6 and the default model, with the 4.8 s fixture. Both are release builds and take turns, take by take. Every take counted here put the exact text in the field. Values are the median and the range.

```sh
scripts/desktop-test.sh first-launch timings
```

## From the release of the key

| | App | Tool | Runs each |
| --- | --- | --- | --- |
| Transcript ready, by RYM's own clock | 700 ms (696–719) | 693 ms (687–706) | 10 |
| Clipboard read by the target app | 709 ms (706–744) | 708 ms (698–724) | 10 |
| Text verified in the target field | 710 ms (706–745) | 709 ms (699–725) | 10 |

- There is no measurable difference between the two. Two earlier sets of 10 had 688 and 677 ms, then 697 and 691 ms, for the verified text.
- Transcription is nearly all of the time, and both run the same code for it.
- The target is a text view of the test, which notes the time of each step. It polls every 2 ms.
- The clipboard is read before the text is in the field, so a time from the clipboard does not prove that the text arrived.
- Other work on the GPU slows a take down. With six other transcriptions at once, as `scripts/test.sh` runs them, a transcript took 4.4 s (4.2–4.6) in both, 10 runs each. So do not run the two at the same time.

## With modes and a language model

Measured again after the modes were added, on the same Mac. The first two rows are the text verified in the target field, as above.

| | App | Tool | Runs each |
| --- | --- | --- | --- |
| Plain mode | 663 ms (658–706) | 665 ms (652–686) | 10 |
| Plain mode, [no network](release-checklist.md#offline) | 671 ms (660–713) | 665 ms (658–706) | 10 |
| Mode with the [model on this Mac](language-model.md) | 1061 ms (1055–1067) | | 10 |
| The same, no network | 1060 ms (1056–1070) | | 10 |
| Of that, the formatting alone | 397 ms (396–399) | | 10 |
| The same, no network | 398 ms (396–403) | | 10 |

- Plain mode is not slower than before. That it is 47 ms faster is no gain of the code: sets of the same build differ by 33 ms above, and the cause of the rest is unknown.
- The formatting comes on top of the transcription, which took 657 ms (653–665) in these takes. The model was loaded, and wrote 15 words. [More text takes longer](language-model.md#how-fast-and-how-much-memory).
- The overlay is on the screen 49 ms (32–62) after the first press after a launch, 5 launches.
- Later launches took 1.06 s (1.05–1.09) for the app and 0.86 s (0.84–0.88) for the tool. First launches took 8.4 s (8.2–8.9) and 7.8 s (7.8–7.8).

## From the launch until RYM is ready

| | App | Tool | Runs each |
| --- | --- | --- | --- |
| First launch | 12.1 s (12.0–12.3) | 9.3 s (9.3–9.5) | 3 |
| Later launches | 1.25 s (1.23–1.26) | 0.93 s (0.93–0.97) | 5 |

- At the first launch, macOS compiles the GPU code of whisper.cpp. It keeps the result for that app, so later launches skip this. `first-launch` repeats it with a copy of RYM under a new bundle ID.
- The first launch varies between runs of the test. Others had 8.0 and 7.7 s, and 9.6 and 9.2 s, with the same number of launches. The cause of the difference is unknown.
- A new build does not always need this again. One started in 1.1 s, while two others took 10.6 and 13.2 s next to other work on the Mac.
- A hold during "Starting…" records nothing. The first hold after "Ready" always did, in each of these 6 first launches.
- The model file was in the disk cache. The first launch after a restart of the Mac also has to read its 574 MB, which was not measured.
