#!/bin/bash
# Type-checks and lints RYM for macOS and Linux, on either of them. It runs nothing and
# compiles no C or C++, so it needs no SDK of another system. CI does the real builds and tests.
#
#   scripts/check-systems.sh   The command-line tool on all systems, and the app on those it runs on
set -euo pipefail
cd "$(dirname "$0")/.."

tools=$(mktemp -d)
trap 'rm -rf "$tools"' EXIT
# The `cc` crate compiles SQLite. Nothing links here, so an empty file does.
cat > "$tools/cc" <<'CC'
#!/bin/bash
for argument in "$@"; do
  [ "${previous:-}" = -o ] && : > "$argument"
  previous=$argument
done
CC
cp "$tools/cc" "$tools/ar"
# The build script of llama.cpp wants to find at least one library, and that of transcribe.cpp its list.
cat > "$tools/cmake" <<'CMAKE'
#!/bin/bash
[ "$1" = --build ] || exit 0
mkdir -p "$2/../lib"
: > "$2/../lib/libllama.a"
echo '{}' > "$2/../lib/transcribe-link.json"
CMAKE
# A Mac has no ALSA to ask for.
printf '#!/bin/bash\n[ "$1" != --modversion ] || echo 1.2.0\n' > "$tools/pkg-config"
chmod +x "$tools"/*

# The app comes with its windows, which Node builds. Nothing looks into them here.
mkdir -p desktop/dist
# Headers of llama.cpp are read as if they were for this system.
host=$(rustc -vV | sed -n 's/^host: //p')
check() {
  local name=${1//-/_} crates=(--package=rym --package=rym-mcp)
  [[ $1 != *-apple-* ]] || crates+=(--package=rym-desktop)
  # With DOCS_RS, the build script of whisper.cpp leaves out its C++.
  env DOCS_RS=1 WHISPER_DONT_GENERATE_BINDINGS=1 "CMAKE=$tools/cmake" "PKG_CONFIG=$tools/pkg-config" \
    "CC_$name=$tools/cc" "CXX_$name=$tools/cc" "AR_$name=$tools/ar" \
    "BINDGEN_EXTRA_CLANG_ARGS_$name=--target=$host" \
    cargo clippy --quiet --target "$1" --target-dir "target/check-systems/$1" \
    "${crates[@]}" --all-targets -- -D warnings > "$tools/$1" 2>&1
}

systems=(aarch64-apple-darwin x86_64-unknown-linux-gnu)
rustup target add "${systems[@]}" 2> /dev/null
jobs=()
for system in "${systems[@]}"; do check "$system" & jobs+=($!); done
failed=0
for index in "${!systems[@]}"; do
  system=${systems[$index]}
  if wait "${jobs[$index]}"; then
    echo "$system: ok"
  else
    cat "$tools/$system"
    echo "$system: FAILED"
    failed=1
  fi
done
exit "$failed"
