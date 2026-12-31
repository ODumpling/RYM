#!/bin/bash
# End-to-end check: the overlay of a built RYM.app shows each take on the display in use, also over a
# full-screen window, and the text cursor never moves. Takes the keyboard for about a minute.
#
#   scripts/overlay-test.sh [folder for screenshots]
set -euo pipefail
cd "$(dirname "$0")/.."

app=target/release/bundle/macos/RYM.app/Contents/MacOS/rym-desktop
if pgrep -xq rym-desktop; then
    echo "RYM is running; quit it first" >&2
    exit 1
fi
if [ ! -x "$app" ]; then
    echo "build RYM.app first, see README.md" >&2
    exit 1
fi
swiftc -O scripts/overlay-test.swift -o target/overlay-test
exec target/overlay-test "$app" tests/fixtures/meeting.wav tests/fixtures/meeting.txt "$@"
