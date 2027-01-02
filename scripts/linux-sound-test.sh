#!/bin/bash
# What RYM does with the sound of other apps, on a sound server and a bus of its own. It needs what
# linux-test.sh needs, PipeWire with WirePlumber, and pactl. Takes a few seconds after the build.
set -euo pipefail
cd "$(dirname "$0")/.."
here=$PWD/scripts/linux-test

cargo test --quiet --release --test quiet --test devices --no-run
. "$here/desktop.sh"
. "$here/sound.sh"

python3 "$here/player.py" music "$work/player" &
cleanup+=("kill $!")
until_ok grep -q ready "$work/player"
PLAYER_LOG=$work/player cargo test --quiet --release --test quiet -- --ignored ||
  fail "the sound of other apps"
cargo test --quiet --release --test devices -- --ignored --nocapture --test-threads=1 ||
  fail "a meeting"
echo PASS
