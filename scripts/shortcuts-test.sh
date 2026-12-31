#!/bin/bash
# End-to-end check of the shortcuts: picks keys in Settings, then dictates a beep with them.
# Takes the keyboard for about a minute and a half. Quit RYM first. Pass another app to test that.
set -euo pipefail
cd "$(dirname "$0")/.."

if pgrep -xq rym-desktop; then
    echo "RYM is running; quit it first" >&2
    exit 1
fi
swiftc -O scripts/shortcuts-test.swift -o target/shortcuts-test
exec target/shortcuts-test \
    "${1:-target/release/bundle/macos/RYM.app/Contents/MacOS/rym-desktop}" \
    "$HOME/Library/Application Support/rym/models/ggml-large-v3-turbo-q5_0.bin"
