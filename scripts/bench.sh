#!/bin/bash
# Transcription time for the 5 s fixture, models loaded and interleaved.
# The idle pass waits between runs, as a person does, so the GPU has clocked down.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release --quiet --example bench
models=("$HOME/Library/Application Support/rym/models/"*.bin)
fixture=(tests/fixtures/meeting.wav tests/fixtures/meeting.txt)
uptime
echo "back to back"
target/release/examples/bench "${fixture[@]}" 9 0 "${models[@]}"
echo "after 3 s idle"
target/release/examples/bench "${fixture[@]}" 5 3 "${models[@]}"
