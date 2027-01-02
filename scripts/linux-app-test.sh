#!/bin/bash
# Uses the app: its window, its menu in the tray, a dictation with the overlay, and a meeting. It needs
# what linux-dictation-test.sh needs, and grim. The desktop is a private one. Takes a minute after the build.
#
#   MODEL=path scripts/linux-app-test.sh   (any whisper.cpp model)
#
# APP      the folder of the programs; without it, this builds them
# PICTURES a folder that gets a picture of each step
set -euo pipefail
cd "$(dirname "$0")/.."
here=$PWD/scripts/linux-test
fixture=$PWD/tests/fixtures/meeting.wav
model=$(realpath "${MODEL:?the path of a whisper.cpp model}")
if [ -z "${APP:-}" ]; then
  (cd desktop && npm run --silent tauri -- build --no-bundle)
  APP=$PWD/target/release
fi
programs=$(realpath "$APP")

. "$here/desktop.sh"
swaymsg output HEADLESS-1 resolution 1280x900 > /dev/null
. "$here/keyboard.sh"
. "$here/sound.sh"
export RYM_DATA_DIR=$work/data RYM_MEETING_DIR=$work/meeting

pictures=${PICTURES:-$work/pictures}
mkdir -p "$pictures"
picture() { grim "$pictures/$1.png"; }
tray() { python3 "$here/tray.py" "$@"; }
tray watch "$work/icons" > "$work/tray.log" 2>&1 3>&- &
cleanup+=("kill $!")
has_tray() { gdbus introspect --session --dest org.kde.StatusNotifierWatcher --object-path /StatusNotifierWatcher; }
until_ok has_tray

start_app() {
  : > "$work/icons"
  "$programs/rym-desktop" > "$work/log" 2>&1 3>&- &
  rym=$!
  cleanup+=("kill $rym")
  until_ok test -s "$work/icons"
  icon=$(tail -n 1 "$work/icons")
}
click() { tray click "$icon" "$1"; }
offers() { tray menu "$icon" | grep -qx "$1"; }
quit_app() {
  click "Quit RYM"
  gone() { ! kill -0 "$rym"; }
  until_ok gone
  wait "$rym" || fail "did not quit cleanly"
  # A helper notices within 0.1 s.
  no_helpers() { ! pgrep -f "^$programs/rym-"; }
  until_ok no_helpers
}
windows() { swaymsg -t get_tree | jq -r '.. | select(.app_id? == "rym-desktop") | .name'; }
has_window() { windows | grep -qx "$1"; }
no_windows() { [ -z "$(windows)" ]; }
# The lower part of the screen, where RYM shows its panels. The text field is above.
below() { grim -t ppm -g "0,600 1280x290" "$1"; }
# The left, top, width and height of the panel that is there since `below "$work/empty.ppm"`.
panel() { below "$work/now.ppm" && python3 "$here/difference.py" "$work/empty.ppm" "$work/now.ppm"; }
no_panel() { ! panel; }
in_the_middle() {
  local left width
  read -r left _ width _ < <(panel) && [ $((left * 2 + width - 1280)) -ge -2 ] && [ $((left * 2 + width - 1280)) -le 2 ]
}
logged() { [ "$(grep -c "$1" "$work/log")" -ge "$2" ]; }

start_app
until_ok has_window RYM
offers "Start Meeting" || fail "the menu is not complete: $(tray menu "$icon")"
! offers "Check for Updates…" || fail "offers an update that it cannot install"
sleep 2; picture first-start
echo "ok: the first start shows the window, and an icon with a menu"

swaymsg '[app_id=rym-desktop] kill' > /dev/null
until_ok no_windows
"$programs/rym-desktop" 2> /dev/null 3>&-
until_ok has_window RYM
echo "ok: RYM goes on without its window, and a second start shows it again"
quit_app
echo "ok: quits"

mkdir -p "$RYM_DATA_DIR/settings"
jq -n --arg path "$model" '{path: $path}' > "$RYM_DATA_DIR/settings/model.json"
echo '{"explained": true}' > "$RYM_DATA_DIR/settings/archive.json"
plug_in
start_app
until_ok logged ready 1
no_windows || fail "shows a window although nothing is missing"
open python3 "$here/field.py" 4 empty 3>&-
wl-copy "copied before" 3>&-
sleep 0.5; below "$work/empty.ppm"
press $CONTROL
paplay "$fixture" 3>&- & speech=$!
until_ok in_the_middle
sleep 1; picture dictation
ready || fail "the overlay took the focus"
wait "$speech"; release $CONTROL
sleep 0.5; in_the_middle || fail "the overlay is at $(panel)"
picture transcribing
heard() { [[ $(title) == *"updated budget to Sarah"* ]]; }
until_ok heard
until_ok no_panel
echo "ok: dictates into another app, and shows the overlay meanwhile"
has_copied() { [[ $(wl-paste --no-newline) == $1 ]]; }
until_ok has_copied "copied before"
click "Copy Last Transcript"
until_ok has_copied "*updated budget to Sarah*"
no_windows || fail "the clipboard opened a window"
echo "ok: gives the clipboard back, and copies the transcript"

click "Start Meeting"
until_ok offers "Stop Meeting"
until_ok panel
ready || fail "the window of the meeting took the focus"
paplay "$fixture" 3>&-
picture meeting
read -r left top width _ < <(panel)
# At its heading. `below` starts at 600.
python3 "$here/drag.py" 1280 900 $((left + width / 2)) $((top + 600 + 20)) -300 0 3>&-
has_moved() { local now; read -r now _ < <(panel) && [ $((left - now)) -ge 295 ] && [ $((left - now)) -le 305 ]; }
until_ok has_moved
echo "ok: the window of the meeting moves with the mouse"
click "Stop Meeting"
until_ok no_panel
text() {
  python3 - "$RYM_DATA_DIR"/meetings/*/meeting.sqlite3 <<'PYTHON'
import sqlite3, sys
meeting = sqlite3.connect(f"file:{sys.argv[1]}?mode=ro", uri=True)
print(*(f"{track}: {text}" for track, text in meeting.execute("SELECT track, text FROM segments")), sep="\n")
PYTHON
}
transcribed() { text | grep -q "^system:.*budget to Sarah"; }
until_ok transcribed
click "Meetings…"
until_ok has_window "RYM Meetings"
sleep 1; picture meetings
echo "ok: records a meeting and transcribes it: $(text | tail -n 1)"

quit_app
start_app
until_ok logged ready 1
is_muted() { pactl get-sink-mute room | grep -q yes; }
press $CONTROL
until_ok is_muted
kill "$rym"; wait "$rym" || true
release $CONTROL
! is_muted || fail "the sound is still muted"
echo "ok: the end of the session ends RYM, and a dictation with its mute"
echo PASS
