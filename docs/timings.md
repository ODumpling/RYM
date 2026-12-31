# How fast the app and the command-line tool are

Measured on an M3 Pro with macOS 26.6 and the default model, with the 4.8 s fixture. Both are release builds and take turns, take by take. Every take counted here put the exact text in the field. Values are the median and the range.

```sh
scripts/desktop-test.sh first-launch timings
```

## From the release of the key

| | App | Tool | Runs each |
| --- | --- | --- | --- |
| Transcript ready, by RYM's own clock | 677 ms (673–681) | 671 ms (664–674) | 10 |
| Clipboard read by the target app | 687 ms (681–702) | 676 ms (669–707) | 10 |
| Text verified in the target field | 688 ms (681–708) | 677 ms (670–708) | 10 |

- Transcription is nearly all of it, and both run the same code for it.
- The target is a text view of the test, which notes the time of each step. It polls every 2 ms.
- The clipboard is read about 1 ms before the text is in the field, so a time from the clipboard alone does not prove that the text arrived.
- Other work on the GPU slows a take down. With six other transcriptions at once, as `scripts/test.sh` runs them, a transcript took 4.4 s (4.2–4.6) in both, 10 runs each. So do not run the two at the same time.

## From the launch until RYM is ready

| | App | Tool | Runs each |
| --- | --- | --- | --- |
| First launch | 8.4 s (8.3–8.6) | 8.1 s (8.1–8.2) | 3 |
| Later launches | 1.12 s (1.09–1.15) | 0.89 s (0.88–0.91) | 4 |

- At the first launch, macOS compiles the GPU code of whisper.cpp. It keeps the result for that app, so later launches skip this. `first-launch` repeats it with a copy of RYM under a new bundle ID.
- A new build does not always need this again. One started in 1.1 s, while two others took 10.6 and 13.2 s next to other work on the Mac.
- A hold during "Starting…" records nothing. The first hold after "Ready" always did, in 6 of 6 first launches.
- The model file was in the disk cache. The first launch after a restart of the Mac also has to read its 574 MB, which was not measured.
