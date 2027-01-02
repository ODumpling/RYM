#!/bin/bash
# Builds the RYM app and installs it for you alone, in ~/.local. It needs what README.md lists under Linux.
# Run it again to update.
#
#   scripts/install-linux.sh            Build and install
#   scripts/install-linux.sh --remove   Remove the app, but not your models, settings and meetings
set -euo pipefail
cd "$(dirname "$0")/.."

# What the windows of RYM call themselves on Wayland, so that the desktop finds their icon.
id=rym-desktop
share=${XDG_DATA_HOME:-$HOME/.local/share}
programs=$HOME/.local/lib/rym
entry=$share/applications/$id.desktop
icon=$share/icons/hicolor/512x512/apps/$id.png

quit_first() {
  ! pgrep -u "$UID" -x rym-desktop > /dev/null || { echo "RYM is running. Quit it first." >&2; exit 1; }
}

case ${1:-} in
--remove)
  quit_first
  rm -rf "$programs"
  rm -f "$entry" "$icon"
  echo "Removed RYM. Your data is still in $share/rym."
  exit
  ;;
'') ;;
*) sed -n '2,7s/^# \{0,1\}//p' "$0" >&2; exit 2 ;;
esac

quit_first
# RYM downloads models with curl.
for tool in cargo cmake npm pkg-config curl; do
  command -v "$tool" > /dev/null || { echo "$tool is missing, see README.md" >&2; exit 1; }
done
for library in alsa dbus-1 gtk-layer-shell-0 webkit2gtk-4.1; do
  pkg-config --exists "$library" || { echo "The library $library is missing, see README.md" >&2; exit 1; }
done
# RYM loads this one when it starts, for its icon in the tray.
[[ $(/sbin/ldconfig -p) == *appindicator3.so* ]] || {
  echo "The library libayatana-appindicator is missing, see README.md" >&2
  exit 1
}

(cd desktop && npm ci --silent && npm run --silent tauri -- build --no-bundle -- --locked)

quit_first
mkdir -p "$programs"
for program in rym-desktop rym-language-model rym-speech-model rym-mcp; do
  # An agent can be running the last one. It cannot be written to then, but another can take its place.
  install -m 755 "target/release/$program" "$programs/$program.new"
  mv "$programs/$program.new" "$programs/$program"
done
install -D -m 644 desktop/src-tauri/icons/icon.png "$icon"
mkdir -p "$(dirname "$entry")"
cat > "$entry" <<ENTRY
[Desktop Entry]
Type=Application
Name=RYM
Comment=Offline dictation and meeting transcripts
Exec="$programs/rym-desktop"
Icon=$id
Categories=AudioVideo;Audio;Utility;
ENTRY
echo "Installed RYM. Open it from your app launcher."
