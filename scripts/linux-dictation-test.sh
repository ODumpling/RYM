#!/bin/bash
# Whole dictations: a key of a real keyboard device, a microphone of PipeWire, a speech model, and a
# text field. The desktop is a private one. It needs what linux-test.sh needs, PipeWire, and sudo.
#
#   MODEL=path scripts/linux-dictation-test.sh   (any whisper.cpp model)
#
# The keyboard comes from the kernel, so every desktop would get its keys. A rule for udev, which is
# removed at the end, makes them ignore it, and lets this user read it.
set -euo pipefail
cd "$(dirname "$0")/.."
here=$PWD/scripts/linux-test
fixture=$PWD/tests/fixtures/meeting.wav
model=${MODEL:?the path of a whisper.cpp model}

cargo build --quiet --release
rym=$PWD/target/release/rym
. "$here/desktop.sh"
export RYM_DATA_DIR=$work/data

rule=/run/udev/rules.d/99-rym-test.rules
sudo mkdir -p /run/udev/rules.d
echo "SUBSYSTEM==\"input\", ATTRS{name}==\"rym-test-keyboard\", ENV{LIBINPUT_IGNORE_DEVICE}=\"1\", OWNER=\"$USER\"" |
  sudo tee "$rule" > /dev/null
cleanup+=("sudo rm -f $rule; sudo udevadm control --reload")
sudo udevadm control --reload

keys() {
  node=$(grep -l rym-test-keyboard /sys/class/input/event*/device/name | grep -o 'event[0-9]*')
  [ -n "$node" ] && [ -r "/dev/input/$node" ]
}
plug_in() {
  rm -f "$work/keys"; mkfifo "$work/keys"
  sudo python3 "$here/keyboard.py" < "$work/keys" 2> "$work/keyboard.log" &
  exec 3> "$work/keys"
  until_ok keys
  # Without this, the keys would go to the desktop in use too.
  udevadm info "/dev/input/$node" | grep -q LIBINPUT_IGNORE_DEVICE=1 || fail "the rule does not work"
}
unplug() { exec 3>&-; until_ok no_keys; }
no_keys() { ! grep -q rym-test-keyboard /sys/class/input/event*/device/name; }
cleanup+=("exec 3>&-")
CONTROL=97 ESCAPE=1

# A microphone that hears what is played.
setsid dbus-run-session -- bash -c 'pipewire & sleep 0.3; wireplumber & pipewire-pulse & wait' \
  > "$work/pipewire.log" 2>&1 &
cleanup+=("kill -- -$!")
until_ok pactl info
pactl load-module module-null-sink sink_name=room > /dev/null
# They fail until the session manager runs.
until_ok pactl set-default-sink room
pactl load-module module-remap-source master=room.monitor source_name=microphone > /dev/null
until_ok pactl set-default-source microphone
is_default() { pactl get-default-source | grep -qx microphone; }
until_ok is_default
speak() { paplay "$fixture" 3>&-; }

plug_in
"$rym" run --model "$model" > "$work/out" 2> "$work/log" 3>&- &
run=$!
cleanup+=("kill $run")
logged() { [ "$(grep -c "$1" "$work/log")" -ge "$2" ]; }
until_ok logged '^ready' 1
open python3 "$here/field.py" 4 empty 3>&-
printf old | wl-copy 3>&-

echo "$CONTROL 1" >&3; speak; echo "$CONTROL 0" >&3
heard() { [[ $(title) == *"updated budget to Sarah"* ]]; }
until_ok heard
[ "$(title)" = "ready:$(cat "$work/out")" ] || fail "typed $(title), not $(cat "$work/out")"
given_back() { [ "$(wl-paste --no-newline)" = old ]; }
until_ok given_back
echo "ok: hold, speak, release: $(title)"

before=$(title)
echo "$CONTROL 1" >&3; sleep 1; echo "$ESCAPE 1" >&3; echo "$ESCAPE 0" >&3; echo "$CONTROL 0" >&3
until_ok logged discarded 1
[ "$(title)" = "$before" ] || fail "a cancelled take typed something"
echo "ok: Escape cancels"

unplug; plug_in
sleep 0.5
echo "$CONTROL 1" >&3; speak; echo "$CONTROL 0" >&3
twice() { [ "$(grep -c . "$work/out")" = 2 ]; }
until_ok twice
echo "ok: a keyboard that is connected again works"

echo "$CONTROL 1" >&3; sleep 1; unplug
until_ok logged 'discarded\|no speech' 2
echo "ok: a take ends when its keyboard is gone"

kill -INT "$run"; wait "$run" || fail "did not quit cleanly: $(tail -3 "$work/log")"
echo PASS
