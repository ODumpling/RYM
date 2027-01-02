#!/bin/bash
# Checks and measures the default microphone in about two minutes. It records, plays sounds through
# the speakers, and changes the default input and its sample rate. It restores them, and the volume.
# Keep the room quiet and other apps off the microphone.
#
#   scripts/capture.sh                               every check
#   scripts/capture.sh startup --rounds 5 --idle 10  one check; see --help
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release --quiet --example capture
capture=target/release/examples/capture

volume=$(osascript -e 'output volume of (get volume settings)')
muted=$(osascript -e 'output muted of (get volume settings)')
trap 'osascript -e "set volume output volume $volume" -e "set volume output muted $muted"' EXIT
osascript -e 'set volume output volume 55' -e 'set volume output muted false'

if [ $# -gt 0 ]; then
    "$capture" "$@"
else
    uptime
    "$capture" change
    "$capture" startup
    "$capture" first-word
fi
