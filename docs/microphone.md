# Microphone

The app records from the input that the user chose in the menu bar, or else from the default input of macOS. The tool `rym` always uses the default one.

`rym` records only while a take is open. Between takes it keeps a built stream that is not started, and macOS shows no microphone indicator. A take loses what you say before the hardware runs.

## Measurements

Built-in microphone and speakers of an M3 Pro, macOS 26.6.2, 2026-12-31. These commands repeat them:

```sh
scripts/capture.sh                              # 0.5 s idle, and Samantha
scripts/capture.sh startup --rounds 5 --idle 8
scripts/capture.sh first-word --voice Daniel
```

"Built on the press" uses the recorder of today with a new `Microphone` for each take, so that both kinds differ only in when the stream is built. The first version of `rym` also built its stream on each press. At its commit, before takes dropped old sound (see below), two sets of 15 presses had medians of 60 and 61 ms (worst 95 ms), but the first 11 ms of that sound were old.

Time from the press, median (worst) in ms, with the two kinds of take alternating:

| Run | Stream | Build | Start | First samples | First sound kept |
| --- | --- | --- | --- | --- | --- |
| 1: 15 presses, 0.5 s idle | on the press | 52 (54) | 37 (37) | 101 (111) | 88 (89) |
| | before it | 0 | 54 (58) | 66 (76) | 53 (56) |
| 2: 15 presses, 0.5 s idle | on the press | 38 (85) | 39 (68) | 98 (137) | 85 (124) |
| | before it | 0 | 38 (57) | 52 (89) | 35 (65) |
| 3: 15 presses, 0.5 s idle | on the press | 52 (54) | 37 (38) | 101 (111) | 88 (90) |
| | before it | 0 | 55 (56) | 67 (75) | 53 (54) |
| 4: 5 presses, 8 s idle | on the press | 53 (54) | 37 (37) | 102 (103) | 89 (90) |
| | before it | 0 | 53 (55) | 64 (66) | 51 (53) |

A stream built before the press keeps sound 35 to 50 ms sooner.

"Press" is the call that opens the take. The time from the key to that call is not included. "First sound kept" comes from Core Audio's timestamps.

The rest is Core Audio waiting for the hardware: 95% of the samples that a profile took inside `AudioOutputUnitStart` were in `HALB_IOThread::StartAndWaitForState`. Smaller buffers did not shorten it.

### First words

Eight sentences from each of two `say` voices, played by the speakers so that they begin at the press:

| Take | Speech lost, median (worst), Samantha | Daniel | First word right |
| --- | --- | --- | --- |
| Built on the press | 56 (65) ms | 53 (70) ms | 12/16 |
| Built before it | 30 (34) ms | 34 (52) ms | 12/16 |
| Opened 0.5 s early | 0 | 0 | 16/16 |

Less speech is lost, but these 16 sentences show no difference in first words. "Two" can still become "Do" when you speak at the very moment of the press.

### Old sound at the start of a recording

Core Audio starts each recording of the built-in microphone with 512 frames (11 ms) from when the microphone last ran. That was the end of the take before, or of another app's recording. `rym` drops these frames. In `scripts/capture.sh change`, a tone from one take was 0.075 at the start of the next before this and is 0.001 now.

## Changed or disconnected inputs

| What happens | Result |
| --- | --- |
| The default input or its format changes between takes | The next take uses the new one. It builds a stream on the press. |
| The default input changes during a take | The take goes on with the input it began with. |
| Another input is chosen in the app during a take | The take goes on with the input it began with. A meeting changes over at once. |
| The chosen input is not connected | Takes and meetings use the default input, without an error. RYM keeps the choice, and uses that input again once it is back. |
| The input disappears or changes its sample rate during a take | The take fails with an error, unless the change comes too late to affect its sound. The next take works. |
| There is no input, or it sends no audio | The take fails with an error. The next take looks again. |

macOS can take seconds to report a removed input. In 6 removals of an input made in software, the report came after 85 ms to more than 4 s. `rym` therefore also checks at the end of a take that audio still arrived and that the input still has its format. The error can appear only after macOS lets go of the input. One gap remains: if an input goes quiet less than 250 ms before the release and macOS still reports its format, the clip can miss that last part without an error.

`tests/microphone.rs` checks the takes on a fake audio host. `scripts/capture.sh change` checks the rows about the default input and the one that disappears on real Core Audio devices. It uses a second input that is made in software, which is not the same as a headset.

## Test by hand

Do this with the built-in microphone, then with a wired or USB headset, then with a Bluetooth headset. Start with `target/release/rym run` and a focused text field.

1. Select the input in System Settings > Sound. Check that the menu bar shows no orange dot while `rym` waits.
2. Hold Right Option and say "Two people still need a desk" at once. Check the text. The orange dot shows during the hold and goes away after it.
3. Hold, say a few words, and press another key. Check that the dot goes away and nothing is pasted.
4. Connect the headset between two takes. Dictate twice. Check that both texts are right.
5. Disconnect the headset between two takes. Dictate twice. Check that both texts are right.
6. Hold, speak, and disconnect the headset before you release. Check that `rym` prints an error, and that the next take has only its own words.
7. With a Bluetooth headset, play music while `rym` waits. Check that the music keeps its full quality until you hold the key.
8. Hold, speak, and quit `rym` with Control-C. Check that the dot goes away.

Results:

| Input | Date | Result |
| --- | --- | --- |
| Built-in, step 1 | 2026-12-31 | Passed with `scripts/capture.sh` in place of `rym run`. The system log shows the indicator on for each of 11 takes and off for the 8 s between them. |
| Built-in, other steps | | Not done |
| Wired or USB headset | | Not done |
| Bluetooth headset | | Not done |
