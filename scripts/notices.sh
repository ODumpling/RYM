#!/bin/bash
# Writes the licenses of the libraries in the app to assets/third-party.txt. Run it after a dependency changes.
# Needs cargo-about 0.9 (`cargo install cargo-about`) and the network.
set -euo pipefail
cd "$(dirname "$0")/.."

(cd desktop && npm ci --silent)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cargo about generate --locked --fail -m desktop/src-tauri/Cargo.toml -c about.toml scripts/notices.hbs -o "$work/crates"

# What cargo-about does not see: C and C++ code inside crates, and the packages of the windows.
add() {
    printf -- '%.0s-' {1..80}
    printf '\n%s\n\n' "$1"
    cat "$2"
    printf '\n'
}
crate() {
    dirname "$(cargo metadata --format-version 1 --locked | python3 -c '
import json, sys
print(next(p["manifest_path"] for p in json.load(sys.stdin)["packages"] if p["name"] == sys.argv[1]))' "$1")"
}
{
    echo "RYM contains the software below, under these licenses."
    echo
    add "whisper.cpp and ggml (https://github.com/ggml-org/whisper.cpp)" "$(crate whisper-rs-sys)/whisper.cpp/LICENSE"
    add "llama.cpp and ggml (https://github.com/ggml-org/llama.cpp)" "$(crate llama-cpp-sys-2)/llama.cpp/LICENSE"
    transcribe=$(crate transcribe-cpp-sys)
    add "transcribe.cpp (https://github.com/handy-computer/transcribe.cpp)" "$transcribe/LICENSE"
    # Has the license of its ggml too.
    add "Software in transcribe.cpp" "$transcribe/THIRD-PARTY-LICENSES.md"
    for package in react react-dom scheduler; do
        add "$package (https://github.com/facebook/react)" "desktop/node_modules/$package/LICENSE"
    done
    add "@tauri-apps/api (https://github.com/tauri-apps/tauri)" desktop/node_modules/@tauri-apps/api/LICENSE-MIT
    cat "$work/crates"
} | tr -d '\r' >"$work/all"
mv "$work/all" assets/third-party.txt
