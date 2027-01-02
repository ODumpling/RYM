#!/bin/bash
# Makes the disk image that people download: RYM.app beside a link to Applications.
#
#   scripts/dmg.sh pack <RYM.app> <file.dmg>     signs it with APPLE_SIGNING_IDENTITY, if that is set
#   scripts/dmg.sh unpack <file.dmg> <folder>    copies the app out of it, as a person does
#
# assets/dmg/DS_Store is what Finder saves about a window: its size, and where the two icons are. It was made
# with the Python package ds_store, because Finder can only be asked to do it on a desktop in use.
set -euo pipefail
assets=$(cd "$(dirname "$0")/../assets/dmg" && pwd -P)
work=$(mktemp -d)
mounted=
clean_up() {
    [ -z "$mounted" ] || hdiutil detach -quiet "$work/disk" || hdiutil detach -quiet -force "$work/disk"
    rm -rf "$work"
}
trap clean_up EXIT

case "${1:-} $#" in
"pack 3")
    mkdir "$work/RYM"
    ditto "$2" "$work/RYM/RYM.app"
    ln -s /Applications "$work/RYM/Applications"
    cp "$assets/DS_Store" "$work/RYM/.DS_Store"
    hdiutil create -quiet -ov -volname RYM -srcfolder "$work/RYM" -fs HFS+ -format ULFO "$3"
    if [ -n "${APPLE_SIGNING_IDENTITY:-}" ] && [ "$APPLE_SIGNING_IDENTITY" != - ]; then
        codesign --sign "$APPLE_SIGNING_IDENTITY" --timestamp "$3"
    fi
    ;;
"unpack 3")
    mkdir "$work/disk"
    hdiutil attach -quiet -nobrowse -readonly -mountpoint "$work/disk" "$2"
    mounted=yes
    [ "$(readlink "$work/disk/Applications")" = /Applications ] || { echo "the link to Applications is missing" >&2; exit 1; }
    ditto "$work/disk/RYM.app" "$3/RYM.app"
    ;;
*)
    sed -n '4,5p' "$0" >&2
    exit 2
    ;;
esac
