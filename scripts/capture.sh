#!/bin/bash
# Measures the default microphone. Records for about 25 seconds; keeps nothing.
# No other app may use the microphone meanwhile.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release --quiet --example capture
uptime
target/release/examples/capture startup
