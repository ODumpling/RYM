<img src="assets/icon.svg" width="64" height="64" alt="">

# RYM

Offline dictation for macOS. Hold Right Option, speak, release. The text is pasted into the focused app. Audio never leaves the Mac.

Created in [T3 Code](https://t3.codes).

## Build

Needs Rust, `cmake` and the Xcode Command Line Tools.

```sh
cargo build --release
```

## Get a model

```sh
curl -L --fail --create-dirs \
  -o "$HOME/Library/Application Support/rym/models/ggml-large-v3-turbo-q5_0.bin" \
  https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin
```

Any whisper.cpp model works with `--model PATH`. On an M3 Pro, for a 4.8 s clip:

| Model | Median of 9 | Range | Fixture text exact |
| --- | --- | --- | --- |
| large-v3-turbo-q5_0 (default) | 668 ms | 665–670 ms | 9/9 |
| small.en | 190 ms | 188–191 ms | 0/9 |
| base.en | 68 ms | 68–69 ms | 0/9 |

## Run

```sh
target/release/rym run                  # hold Right Option to dictate
target/release/rym transcribe clip.wav  # text on stdout, timing on stderr
target/release/rym paste "some text"
```

Holds under 300 ms are ignored. Pressing any other key during a hold cancels it. Each transcript is also printed to stdout. Ctrl-C quits.

The text goes to the field that had focus when the hold began. If the focus has moved, or the field is a password field, nothing is pasted and `rym` says so. After a paste, `rym` checks that the field shows the text. If the field does not, `rym` reports the paste as unconfirmed and never repeats it. In every case your previous clipboard comes back, unless you copied something newer.

## Permissions

macOS grants these to the app that launches `rym`, such as your terminal. Set them in System Settings > Privacy & Security, then restart that app.

- Microphone, to record
- Input Monitoring, to see the hotkey
- Accessibility, to paste, and to check the focused field

## Tests

```sh
cargo test --release      # needs the default model
scripts/textedit-test.sh  # types into TextEdit; quit TextEdit first, hands off for 30 s
scripts/bench.sh          # needs every model you want compared
scripts/capture.sh        # plays sounds, records and changes the input for 2 min
```

## Known limits

- English only.
- The microphone is off between takes and needs 35 to 55 ms to start, so a word spoken at the very moment of the press can lose its first sound. [Measurements and a test by hand](docs/microphone.md).
- Clips over 30 s take longer: a 40 s clip took 1.7 s.
- Some apps, such as many terminals, do not expose their text. Pastes there are always unconfirmed and keep the transcript on the clipboard for 2 s.
- While a password field has focus, macOS may hide the hotkey from `rym`.
- Killing `rym` with `kill -9` in the moment between paste and restore loses the previous clipboard.
