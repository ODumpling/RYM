#!/bin/bash
# End-to-end check: a synthetic Right Option hold must dictate the fixture into TextEdit
# and leave the clipboard as it was. Takes keyboard focus for a few seconds.
set -euo pipefail
cd "$(dirname "$0")/.."

if pgrep -xq TextEdit; then
    echo "TextEdit is running; quit it first" >&2
    exit 1
fi
cargo build --release --quiet
swiftc -O scripts/textedit-test.swift -o target/textedit-test
exec target/textedit-test target/release/rym tests/fixtures/meeting.wav tests/fixtures/meeting.txt
