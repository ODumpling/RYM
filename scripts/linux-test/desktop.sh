# For the tests on Linux: a private desktop, which the one in use does not notice. It is a Sway without
# a screen. Sets `work`, a folder that goes away at the end, and `cleanup`, to add to.

set -euo pipefail
work=$(mktemp -d)
cleanup=()
at_exit() {
  for job in "${cleanup[@]}"; do eval "$job" 2> /dev/null || true; done
  # What the bus started can have mounted a file system, such as the portal for documents.
  fusermount3 -uz "$XDG_RUNTIME_DIR/doc" 2> /dev/null || true
  fusermount3 -uz "$XDG_RUNTIME_DIR/gvfs" 2> /dev/null || true
  rm -rf "$work"
}
trap at_exit EXIT
export XDG_RUNTIME_DIR=$work/run
mkdir -m 700 "$XDG_RUNTIME_DIR"
# What the sound server and the apps remember is not for those in use.
export XDG_STATE_HOME=$work/state XDG_CONFIG_HOME=$work/config.d XDG_DATA_HOME=$work/share XDG_CACHE_HOME=$work/cache
unset DISPLAY WAYLAND_DISPLAY SWAYSOCK HYPRLAND_INSTANCE_SIGNATURE DBUS_SESSION_BUS_ADDRESS
# Another desktop's portal would start, and can crash here.
export XDG_CURRENT_DESKTOP=sway XDG_SESSION_DESKTOP=sway
export GTK_A11Y=none NO_AT_BRIDGE=1 GSETTINGS_BACKEND=memory

fail() { echo "FAILED: $*" >&2; tail -n 15 "$work"/log >&2 2> /dev/null || true; exit 1; }
# Waits up to 15 s until the command succeeds.
until_ok() {
  for _ in $(seq 300); do "$@" > /dev/null 2>&1 && return; sleep 0.05; done
  fail "waited too long for: $*"
}

cat > "$work/config" <<'CONFIG'
output HEADLESS-1 resolution 800x600
seat seat0 fallback true
CONFIG
WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman \
  sway -c "$work/config" > "$work/sway.log" 2>&1 &
desktop=$!
cleanup+=("kill $desktop; wait $desktop")
socket() { ls "$XDG_RUNTIME_DIR"/wayland-? "$XDG_RUNTIME_DIR"/sway-ipc.*.sock; }
until_ok socket
export WAYLAND_DISPLAY=wayland-1 SWAYSOCK=$(ls "$XDG_RUNTIME_DIR"/sway-ipc.*.sock)
until_ok swaymsg -t get_version
# Only the desktop itself knows which X11 display is its own.
swaymsg exec "echo \"\$DISPLAY\" > '$work/display'" > /dev/null
until_ok test -s "$work/display"
export DISPLAY=$(cat "$work/display")
# Apps listen for keys once a desktop has a keyboard, as every real one does. This one types nothing.
wtype -s 600000 > /dev/null 2>&1 &
cleanup+=("kill $!")
has_keyboard() { swaymsg -t get_seats | jq -e '.[0].devices | length > 0'; }
until_ok has_keyboard

title() { swaymsg -t get_tree | jq -r '.. | select(.focused? == true) | .name // ""'; }
title_is() { [ "$(title)" = "$1" ]; }
ready() { [[ $(title) == ready:* ]]; }
open() { "$@" > "$work/app.log" 2>&1 & app=$!; until_ok ready; }
no_window() { swaymsg -t get_tree | jq -e '[.. | select(.pid? != null)] | length == 0'; }
close() { kill "$app"; wait "$app" 2> /dev/null || true; until_ok no_window; }
