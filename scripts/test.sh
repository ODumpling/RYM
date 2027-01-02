#!/bin/bash
# Every check that needs no person, no permission and no unlocked desktop. It needs the default model.
# Takes about a minute after the first build. scripts/desktop-test.sh does the rest.
set -euo pipefail
cd "$(dirname "$0")/.."

(cd desktop && npm ci --silent && npm run --silent build)

# These do not depend on each other. The tests wait for them, because some of them watch the clock.
jobs=()
cargo fmt --all --check & jobs+=($!)
cargo clippy --quiet --workspace --all-targets -- -D warnings & jobs+=($!)
cargo test --quiet --release --workspace --no-run & jobs+=($!)
swiftc -typecheck scripts/desktop-test/*.swift & jobs+=($!)
failed=0
for job in "${jobs[@]}"; do wait "$job" || failed=1; done
[ "$failed" = 0 ] || exit 1

cargo test --quiet --release --workspace
echo "PASS"
