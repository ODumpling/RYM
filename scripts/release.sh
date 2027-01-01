#!/bin/bash
# Makes a release on this Mac, in two steps. In between, test the zip, see docs/release-checklist.md.
#
#   scripts/release.sh build    builds with scripts/package.sh, sends the app to Apple to notarize it, and packs it again
#   scripts/release.sh publish  tags the commit of that zip as v<version> and uploads the zip to a GitHub release
#
# APPLE_SIGNING_IDENTITY  a Developer ID Application identity, otherwise the first one in your keychain
# RYM_NOTARY_PROFILE      a profile of `xcrun notarytool store-credentials`, otherwise `rym`
set -euo pipefail
cd "$(dirname "$0")/.."

fail() {
    echo "FAIL $*" >&2
    exit 1
}

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
out=target/package
app=$out/release/bundle/macos/RYM.app
zip=$out/RYM-$version-arm64.zip
# The commit and the checksum of the zip that is ready.
ready=$out/ready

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
    rm -f "$ready"
    scripts/package.sh
    xcrun notarytool submit "$zip" --keychain-profile "${RYM_NOTARY_PROFILE:-rym}" --wait
    # Fails if Apple did not accept the app. The ticket goes into the app, so the zip is made again.
    xcrun stapler staple -q "$app"
    rm "$zip"
    ditto -c -k --keepParent "$app" "$zip"

    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    ditto -x -k "$zip" "$work"
    codesign --verify --deep --strict "$work/RYM.app"
    spctl --assess -vv "$work/RYM.app" 2>&1 | grep -qx "source=Notarized Developer ID" || fail "macOS would not open the app"
    echo "$commit $(shasum -a 256 "$zip" | cut -d ' ' -f 1)" >"$ready"
    echo "PASS notarized, sha256 $(cut -d ' ' -f 2 "$ready")"
    echo "     $zip"
    ;;
publish)
    [ -f "$ready" ] || fail "run scripts/release.sh build first"
    read -r built sha <"$ready"
    [ "$built" = "$commit" ] || fail "the zip is from commit $built"
    echo "$sha  $zip" | shasum -a 256 --check --status || fail "the zip changed since it was notarized"
    git fetch --quiet origin main
    git merge-base --is-ancestor "$commit" origin/main || fail "the commit is not on main"
    git tag -a "v$version" -m "RYM $version" "$commit"
    git push origin "v$version"
    gh release create "v$version" "$zip" --verify-tag --title "RYM $version" --generate-notes \
        --notes "For Macs with Apple silicon and macOS 14.2 or later. Signed and notarized.

SHA-256 of \`$(basename "$zip")\`: \`$sha\`"
    ;;
*)
    fail "say build or publish"
    ;;
esac
