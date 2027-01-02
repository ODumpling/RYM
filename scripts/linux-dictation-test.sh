#!/bin/bash
# Whole dictations: a key of a real keyboard device, a microphone of PipeWire, a speech model, and a
# text field. The desktop is a private one. It needs what linux-test.sh needs, PipeWire, and sudo.
#
#   MODEL=path scripts/linux-dictation-test.sh   (any whisper.cpp model)
set -euo pipefail
cd "$(dirname "$0")/.."
here=$PWD/scripts/linux-test
fixture=$PWD/tests/fixtures/meeting.wav
model=${MODEL:?the path of a whisper.cpp model}

cargo build --quiet --release
rym=$PWD/target/release/rym
. "$here/desktop.sh"
export RYM_DATA_DIR=$work/data

. "$here/keyboard.sh"
. "$here/sound.sh"
speak() { paplay "$fixture" 3>&-; }

plug_in
"$rym" run --model "$model" > "$work/out" 2> "$work/log" 3>&- &
run=$!
cleanup+=("kill $run")
logged() { [ "$(grep -c "$1" "$work/log")" -ge "$2" ]; }
until_ok logged '^ready' 1
open python3 "$here/field.py" 4 empty 3>&-
printf old | wl-copy 3>&-

press $CONTROL; speak; release $CONTROL
heard() { [[ $(title) == *"updated budget to Sarah"* ]]; }
until_ok heard
[ "$(title)" = "ready:$(cat "$work/out")" ] || fail "typed $(title), not $(cat "$work/out")"
given_back() { [ "$(wl-paste --no-newline)" = old ]; }
until_ok given_back
echo "ok: hold, speak, release: $(title)"

before=$(title)
press $CONTROL; sleep 1; press $ESCAPE; release $ESCAPE; release $CONTROL
until_ok logged discarded 1
[ "$(title)" = "$before" ] || fail "a cancelled take typed something"
echo "ok: Escape cancels"

unplug; plug_in
sleep 0.5
press $CONTROL; speak; release $CONTROL
twice() { [ "$(grep -c . "$work/out")" = 2 ]; }
until_ok twice
echo "ok: a keyboard that is connected again works"

press $CONTROL; sleep 1; unplug
until_ok logged 'discarded\|no speech' 2
echo "ok: a take ends when its keyboard is gone"

kill -INT "$run"; wait "$run" || fail "did not quit cleanly: $(tail -3 "$work/log")"
echo PASS
