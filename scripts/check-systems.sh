#!/bin/bash
# Type-checks and lints RYM for macOS, Linux and Windows, on macOS or Linux. It runs nothing and
# compiles no C or C++, so it needs no SDK of another system. CI does the real builds and tests. For
# Windows, it leaves out the app, which does not exist there yet.
#
#   scripts/check-systems.sh [system]...
set -euo pipefail
cd "$(dirname "$0")/.."

# Always in the same place, or Cargo would run all build scripts again.
tools=$PWD/target/check-systems/tools
mkdir -p "$tools/include"
# The `cc` crate compiles SQLite. Nothing links here, so an empty file does. The compiler of Windows gets
# the name of the file in another way.
cat > "$tools/cc" <<'CC'
#!/bin/bash
for argument in "$@"; do
  case $argument in
    [-/]Fo*) : > "${argument:3}" ;;
    [-/]out:* | [-/]OUT:*) : > "${argument:5}" ;;
  esac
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
# A Mac has none of the libraries of Linux. Their crates ask only whether the version is new enough.
cat > "$tools/pkg-config" <<'PKG'
#!/bin/bash
[ "$1" != --modversion ] || echo 99.0.0
PKG
chmod +x "$tools"/{cc,ar,cmake,pkg-config}
# The bindings of whisper.cpp that come with its crate are for Unix, so Windows gets its own. They need
# only the names of these headers.
echo 'typedef struct FILE FILE;' > "$tools/include/stdio.h"
touch "$tools/include/stdlib.h" "$tools/include/string.h"

# The app comes with its windows, which Node builds. Nothing looks into them here.
mkdir -p desktop/dist
# Headers of llama.cpp are read as if they were for this system.
host=$(rustc -vV | sed -n 's/^host: //p')
check() {
  local name=${1//-/_} packages=(--workspace) bindings=(WHISPER_DONT_GENERATE_BINDINGS=1)
  local headers="--target=$host"
  if [[ $1 = *-windows-* ]]; then
    packages=(-p rym -p rym-mcp)
    # CMake would look for Visual Studio.
    bindings=(CMAKE_GENERATOR=Ninja)
    headers="--target=$1 -ffreestanding -isystem $tools/include"
  fi
  # With DOCS_RS, the build script of whisper.cpp leaves out its C++.
  env DOCS_RS=1 "${bindings[@]}" "CMAKE=$tools/cmake" "PKG_CONFIG=$tools/pkg-config" \
    "CC_$name=$tools/cc" "CXX_$name=$tools/cc" "AR_$name=$tools/ar" \
    "BINDGEN_EXTRA_CLANG_ARGS_$name=$headers" \
    cargo clippy --quiet --target "$1" --target-dir "target/check-systems/$1" \
    "${packages[@]}" --all-targets -- -D warnings > "$tools/$1.log" 2>&1
}

systems=("$@")
[ $# -gt 0 ] ||
  systems=(aarch64-apple-darwin x86_64-unknown-linux-gnu x86_64-pc-windows-msvc)
rustup target add "${systems[@]}" 2> /dev/null
jobs=()
for system in "${systems[@]}"; do check "$system" & jobs+=($!); done
failed=0
for index in "${!systems[@]}"; do
  system=${systems[$index]}
  if wait "${jobs[$index]}"; then
    echo "$system: ok"
  else
    cat "$tools/$system.log"
    echo "$system: FAILED"
    failed=1
  fi
done
exit "$failed"
