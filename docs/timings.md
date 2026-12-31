# How fast the app and the command-line tool are

Measured on an M3 Pro with macOS 26.6 and the default model, with the 4.8 s fixture. Both are release builds and take turns, take by take. Every take counted here put the exact text in the field. Values are the median and the range.

```sh
scripts/desktop-test.sh first-launch timings
```

## From the release of the key

| | App | Tool | Runs each |
| --- | --- | --- | --- |
| Transcript ready, by RYM's own clock | 664 ms (657–715) | 685 ms (655–703) | 10 |
| Clipboard read by the target app | 690 ms (662–725) | 690 ms (660–712) | 10 |
| Text verified in the target field | 697 ms (662–726) | 691 ms (661–713) | 10 |

- There is no measurable difference between the two. An earlier set of 10 had 688 and 677 ms for the verified text, which is also within the spread of this one.
- Transcription is nearly all of the time, and both run the same code for it.
- The target is a text view of the test, which notes the time of each step. It polls every 2 ms.
- The clipboard is read before the text is in the field, so a time from the clipboard does not prove that the text arrived.
- Other work on the GPU slows a take down. With six other transcriptions at once, as `scripts/test.sh` runs them, a transcript took 4.4 s (4.2–4.6) in both, 10 runs each. So do not run the two at the same time.

## From the launch until RYM is ready

| | App | Tool | Runs each |
| --- | --- | --- | --- |
| First launch | 8.1 s (8.1–8.2) | 7.9 s (7.9–8.0) | 3 |
| Later launches | 1.08 s (1.03–1.16) | 0.89 s (0.85–0.92) | 5 |

- At the first launch, macOS compiles the GPU code of whisper.cpp. It keeps the result for that app, so later launches skip this. `first-launch` repeats it with a copy of RYM under a new bundle ID.
- A new build does not always need this again. One started in 1.1 s, while two others took 10.6 and 13.2 s next to other work on the Mac.
- A hold during "Starting…" records nothing. The first hold after "Ready" always did, in each of these 6 first launches.
- The model file was in the disk cache. The first launch after a restart of the Mac also has to read its 574 MB, which was not measured.
