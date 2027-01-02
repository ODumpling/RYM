#!/bin/bash
# Makes a release on this Mac, in two steps. In between, test the disk image, see "Make a release" in README.md.
#
#   scripts/release.sh build    builds with scripts/package.sh, and has Apple notarize the app and the disk image
#   scripts/release.sh publish  tags the commit of that disk image as v<version> and uploads it to a GitHub release, with
#                               what RYM needs to update itself, see "The key for updates" in README.md
#
# APPLE_SIGNING_IDENTITY  a Developer ID Application identity, otherwise the first one in your keychain
# RYM_NOTARY_PROFILE      a profile of `xcrun notarytool store-credentials`, otherwise `rym`
# RYM_UPDATER_KEY         the private key for updates, otherwise ~/.tauri/rym_updater.key. Its password is next to it.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(pwd -P)

fail() {
    echo "FAIL $*" >&2
    exit 1
}

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
out=target/package
app=$out/release/bundle/macos/RYM.app
dmg=$out/RYM-$version-arm64.dmg
update=$out/RYM-$version-arm64.app.tar.gz
# What rym.ox7.dev/latest.json leads to.
manifest=$out/latest.json
# The commit, and the checksums of the files that are ready.
ready=$out/ready

# Waits for Apple, and fails if it does not accept the file.
notarize() {
    xcrun notarytool submit "$1" --keychain-profile "${RYM_NOTARY_PROFILE:-rym}" --wait
}

[ -z "$(git status --porcelain)" ] || fail "there are uncommitted changes"
commit=$(git rev-parse HEAD)

case ${1:-} in
build)
    if [ -z "${APPLE_SIGNING_IDENTITY:-}" ]; then
        APPLE_SIGNING_IDENTITY=$(security find-identity -v -p codesigning |
            awk -F '"' '$2 ~ /^Developer ID Application/ && !n++ { print $2 }')
    fi
    [ -n "$APPLE_SIGNING_IDENTITY" ] || fail "there is no Developer ID Application identity in the keychain"
    export APPLE_SIGNING_IDENTITY
    key=${RYM_UPDATER_KEY:-$HOME/.tauri/rym_updater.key}
    password=${key%.key}.password.txt
    [ -f "$key" ] && [ -f "$password" ] || fail "the private key for updates is missing, see README.md"
    # Otherwise no installed RYM would take the update.
    [ "$(cat "$key.pub")" = "$(plutil -extract plugins.updater.pubkey raw desktop/src-tauri/tauri.conf.json)" ] ||
        fail "the key for updates is not the one in tauri.conf.json"
    rm -f "$ready"
    scripts/package.sh

    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    # The app first, because its ticket must be in it before it goes into the disk image and the update.
    ditto -c -k --keepParent "$app" "$work/app.zip"
    notarize "$work/app.zip"
    xcrun stapler staple -q "$app"
    scripts/dmg.sh pack "$app" "$dmg"
    notarize "$dmg"
    xcrun stapler staple -q "$dmg"

    COPYFILE_DISABLE=1 tar --no-xattrs -czf "$update" -C "$(dirname "$app")" RYM.app
    (cd desktop && TAURI_SIGNING_PRIVATE_KEY_PATH=$key TAURI_SIGNING_PRIVATE_KEY_PASSWORD=$(cat "$password") \
        npm run --silent tauri -- signer sign --app-version "$version" "$root/$update" >/dev/null)
    python3 - "$version" "$update.sig" >"$manifest" <<'END'
import json, sys
version, signature = sys.argv[1:]
url = f"https://github.com/ODumpling/RYM/releases/download/v{version}/RYM-{version}-arm64.app.tar.gz"
platform = {"url": url, "signature": open(signature).read()}
print(json.dumps({"version": version, "platforms": {"darwin-aarch64": platform}}, indent=2))
END

    spctl --assess --type open --context context:primary-signature -vv "$dmg" 2>&1 |
        grep -qx "source=Notarized Developer ID" || fail "macOS would not open the disk image"
    mkdir "$work/dmg" "$work/update"
    scripts/dmg.sh unpack "$dmg" "$work/dmg"
    tar -xzf "$update" -C "$work/update"
    for copy in "$work"/*/RYM.app; do
        codesign --verify --deep --strict "$copy"
        spctl --assess -vv "$copy" 2>&1 | grep -qx "source=Notarized Developer ID" || fail "macOS would not open the app"
    done
    { echo "$commit" && shasum -a 256 "$dmg" "$update" "$manifest"; } >"$ready"
    echo "PASS notarized, sha256 $(shasum -a 256 "$dmg" | cut -d ' ' -f 1)"
    echo "     $dmg"
    ;;
publish)
    [ -f "$ready" ] || fail "run scripts/release.sh build first"
    read -r built <"$ready"
    [ "$built" = "$commit" ] || fail "the disk image is from commit $built"
    tail -n +2 "$ready" | shasum -a 256 --check --status || fail "a file changed since it was notarized"
    sha=$(shasum -a 256 "$dmg" | cut -d ' ' -f 1)
    git fetch --quiet origin main
    git merge-base --is-ancestor "$commit" origin/main || fail "the commit is not on main"
    git tag -a "v$version" -m "RYM $version" "$commit"
    git push origin "v$version"
    gh release create "v$version" "$dmg" "$update" "$manifest" --verify-tag --title "RYM $version" --generate-notes \
        --notes "For Macs with Apple silicon and macOS 14.2 or later. Signed and notarized.

SHA-256 of \`$(basename "$dmg")\`: \`$sha\`"
    ;;
*)
    fail "say build or publish"
    ;;
esac
