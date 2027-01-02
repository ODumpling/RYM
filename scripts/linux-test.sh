#!/bin/bash
# Pastes into real apps on a private desktop, which the one in use does not notice. It needs sway, foot, wl-clipboard, wtype, python-gobject with GTK 3 and 4, and jq. With
# CHROMIUM=path it also pastes into a browser. Takes half a minute after the build.
set -euo pipefail
cd "$(dirname "$0")/.."
here=$PWD/scripts/linux-test

cargo build --quiet --release
rym=$PWD/target/release/rym

. "$here/desktop.sh"

text='Grüße, "RYM" — 1 € 👋'
printf '\x00\xff\x01binary' > "$work/old"
old() { wl-copy --type application/x-rym < "$work/old"; }
old_is_back() {
  wl-paste --type application/x-rym > "$work/now" && cmp "$work/old" "$work/now" ||
    fail "$1: the clipboard was not given back"
}
pastes_into() {
  local name=$1; shift
  open "$@"; old
  "$rym" paste "$text" || fail "$name: not confirmed"
  until_ok title_is "ready:$text"
  old_is_back "$name"; close
  echo "ok: pastes into $name, and gives the clipboard back"
}

# What a clipboard manager does: it reads everything that is new.
wl-paste --watch cat > /dev/null 2>&1 &

pastes_into "GTK 3" python3 "$here/field.py" 3 selected
pastes_into "GTK 4" python3 "$here/field.py" 4 selected
# Without selected text: an X11 app forgets its selection when RYM takes the clipboard that terminals
# paste from, so the text would go beside it.
[ -z "$DISPLAY" ] || pastes_into "an X11 app" env GDK_BACKEND=x11 python3 "$here/field.py" 3 empty

open foot --title ready: --override locked-title=yes sh -c "cat > '$work/typed'"; old
"$rym" paste "$text" || fail "foot: not confirmed"
# The terminal hands over a line when it ends.
"$rym" paste $'\n' || fail "foot: not confirmed"
until_ok grep -qxF "$text" "$work/typed"
old_is_back foot; close
echo "ok: pastes into a terminal"

if [ -n "${CHROMIUM:-}" ]; then
  page='data:text/html,<title>ready:</title><textarea autofocus oninput="document.title=`ready:${value}`">'
  browser=("$CHROMIUM" --no-sandbox --ozone-platform=wayland --user-data-dir="$work/browser"
    --no-first-run --disable-gpu --password-store=basic "--app=$page")
  open "${browser[@]}"; old
  sleep 1
  "$rym" paste "$text" || fail "Chromium: not confirmed"
  until_ok title_is "ready:$text"
  old_is_back Chromium; close
  echo "ok: pastes into Chromium"
fi

open python3 "$here/field.py" 3 none; old
if "$rym" paste "$text" 2> "$work/error"; then fail "confirmed a paste that no app took"; fi
grep -q 'cannot confirm' "$work/error" || fail "$(cat "$work/error")"
old_is_back "an app without a field"
echo "ok: does not confirm a paste that no app took"

wl-copy --clear
"$rym" paste "$text" 2> /dev/null || true
[ -z "$(wl-paste --list-types 2> /dev/null)" ] || fail "an empty clipboard got something"
echo "ok: an empty clipboard is empty again"

close; old
if "$rym" paste "$text" 2> "$work/error"; then fail "pasted without a window"; fi
grep -q 'the focus changed' "$work/error" || fail "$(cat "$work/error")"
old_is_back "no window"
echo "ok: pastes nothing without a window"

# The old clipboard is kept by a process of its own, which must not outlive the desktop.
holders() { pgrep -f "^/proc/self/exe --hold-clipboard" | while read -r id; do
  tr '\0' '\n' < "/proc/$id/environ" 2> /dev/null | grep -qx "XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR" && echo "$id"
done; true; }
"$rym" paste "$text" 2> /dev/null || true
open python3 "$here/field.py" 3 selected
"$rym" paste "$text"
[ "$(holders | wc -l)" = 1 ] || fail "$(holders | wc -l) processes keep one clipboard"
kill "$desktop"; wait "$desktop" 2> /dev/null || true
no_holder() { [ -z "$(holders)" ]; }
until_ok no_holder
echo "ok: nothing is left when the desktop ends"
echo PASS
