#!/bin/bash
# Proves dictation on this desktop, with the app, the command-line tool, TextEdit and real keys.
# Takes the keyboard and the clipboard for about 15 minutes, and gives them back, also on failure.
#
#   scripts/desktop-test.sh                      everything
#   scripts/desktop-test.sh overlay shortcuts    only these; any other word lists them
#
# RYM_APP          tests this RYM.app instead of building one
# RYM_OFFLINE=1    denies RYM and all it starts the network, and nothing else on this Mac
# RYM_ROUNDS       takes per side in timings, 10 at first
# RYM_JOURNEY      the folder with the meeting for journey, see "A whole meeting" in README.md
# RYM_SCREENSHOTS  a folder for pictures of the overlay, the modes, the apps and formatting
set -euo pipefail
cd "$(dirname "$0")/.."

for app in rym-desktop rym; do
    if pgrep -xq "$app"; then
        echo "RYM is running; quit it first" >&2
        exit 1
    fi
done
cargo build --release --quiet
if [ -z "${RYM_APP:-}" ]; then
    (cd desktop && npm ci --silent && npm run --silent tauri -- build)
fi
swiftc -O scripts/desktop-test/*.swift -o target/desktop-test
exec target/desktop-test "$@"
