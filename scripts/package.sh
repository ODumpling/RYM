#!/bin/bash
# Builds RYM.app for other Macs, checks it, and packs it as target/package/RYM-<version>-arm64.dmg.
# Takes about 4 minutes the first time. Needs an Apple silicon Mac and what README.md lists.
#
#   scripts/package.sh
#
# APPLE_SIGNING_IDENTITY  a code signing identity in your keychain; without it, the signature is ad hoc
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(pwd -P)

fail() {
    echo "FAIL $*" >&2
    exit 1
}

[ "$(uname -m)" = arm64 ] || fail "needs an Apple silicon Mac"
for tool in cargo cmake npm; do
    command -v "$tool" >/dev/null || fail "$tool is missing, see README.md"
done
# The C flags below would fall apart at a space.
case $HOME$root in *\ *) fail "needs a folder without spaces in its path" ;; esac

# whisper.cpp would use every instruction of this Mac's chip, and an M1 does not have those of an M3.
export GGML_NATIVE=OFF
# Panics and asserts name source files. Keep the folders of this Mac out of the app.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home"$'\x1f'"--remap-path-prefix=$root=/rym"
export CFLAGS="-ffile-prefix-map=$HOME=/home -ffile-prefix-map=$root=/rym"
export CXXFLAGS=$CFLAGS
# Not shared with other builds, because Cargo would reuse a whisper.cpp that was built without these.
out=$root/target/package
export CARGO_TARGET_DIR=$out

(cd desktop && npm ci --silent && npm run --silent tauri -- build -- --locked)

app=$out/release/bundle/macos/RYM.app
info() { plutil -extract "$1" raw "$app/Contents/Info.plist"; }
version=$(info CFBundleShortVersionString)
minimum=$(info LSMinimumSystemVersion)

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# Prints the most common matches.
finds() { grep "$@" | sort | uniq -c | sort -rn | awk 'NR <= 5; END { exit !NR }'; }
secrets='sk-ant-[A-Za-z0-9_-]{20}|gh[pousr]_[A-Za-z0-9]{30}|github_pat_[A-Za-z0-9]{20}|hf_[A-Za-z0-9]{30}|AKIA[0-9A-Z]{16}|BEGIN [A-Z ]*PRIVATE KEY'
newer='smmla|ummla|usmmla|usdot|sudot|bfdot|bfmmla|bfmlalb|bfmlalt|smstart'
for program in "$app"/Contents/MacOS/*; do
    name=$(basename "$program")
    [ "$(lipo -archs "$program")" = arm64 ] || fail "$name is not built for arm64 alone"
    [ "$(vtool -show-build "$program" | awk '$1 == "minos" { print $2 }')" = "$minimum" ] ||
        fail "$name and Info.plist disagree about the minimum macOS version"
    # Not in the conditions below, where a tool that fails would look like one that finds nothing.
    otool -L "$program" | tail -n +2 >"$work/libraries"
    xcrun objdump -d --mattr=+all "$program" >"$work/code"
    strings -a "$program" >"$work/strings"
    if finds -vE '^\s+(/System/Library|/usr/lib)/' "$work/libraries"; then
        fail "$name needs a library that is not part of macOS"
    fi
    if finds -owE "$newer" "$work/code"; then
        fail "$name uses instructions that an M1 does not have"
    fi
    if finds -F -e "$HOME" -e "$root" "$work/strings"; then
        fail "$name contains folders of this Mac"
    fi
    # Without the match in the message, because it would be a secret.
    # The compiler packs the prefixes in cloud.rs into one string, which looks like a key of Anthropic.
    sed 's/sk-ant-sk-proj-sk-svcacct-AIzaSy/ /g' "$work/strings" >"$work/without-prefixes"
    if grep -qE "$secrets" "$work/without-prefixes"; then
        fail "$name contains what looks like a key or a token"
    fi
done
[ -x "$app/Contents/MacOS/rym-language-model" ] || fail "the helper for language models is missing"
[ -x "$app/Contents/MacOS/rym-speech-model" ] || fail "the helper for speech models is missing"
[ -x "$app/Contents/MacOS/rym-mcp" ] || fail "the program for agents is missing"

dmg=$out/RYM-$version-arm64.dmg
scripts/dmg.sh pack "$app" "$dmg"

# What a person gets, not what was built.
scripts/dmg.sh unpack "$dmg" "$work"
codesign --verify --deep --strict "$work/RYM.app"
codesign -d --entitlements - --xml "$work/RYM.app" 2>/dev/null |
    plutil -convert json -o - - | grep -qxF '{"com.apple.security.device.audio-input":true}' ||
    fail "the entitlements are not the microphone alone"

changes=$([ -z "$(git status --porcelain)" ] || echo ", with uncommitted changes")
signature=$(codesign -dvv "$work/RYM.app" 2>&1)
case $signature in
*Signature=adhoc*) signed="ad hoc" ;;
*"Authority=Developer ID Application"*) signed="Developer ID" ;;
*) signed="another identity" ;;
esac
notarized=$(xcrun stapler validate -q "$work/RYM.app" 2>/dev/null && echo yes || echo no)
cat <<END
PASS RYM $version for macOS $minimum or later on Apple silicon
     commit     $(git rev-parse --short HEAD)$changes
     signature  $signed, notarized: $notarized
     sha256     $(shasum -a 256 "$dmg" | cut -d ' ' -f 1)
     $dmg
END
