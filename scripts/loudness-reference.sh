#!/usr/bin/env bash
# Regenerates crates/zonus-dsp/tests/loudness_reference.txt: the C++ app's own meter
# (`sdk/dsp/LoudnessMeter.cpp` in a zonus checkout, not copied here) on zonus-dsp's test signals,
# built with the flags the app's release build uses. usage: loudness-reference.sh <zonus checkout>
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
zonus="${1:?usage: loudness-reference.sh <zonus checkout>}"
out="$(mktemp -d)/loudness-reference"
c++ -std=c++20 -O2 -I "$zonus/sdk" "$root/tools/loudness-reference/main.cpp" "$zonus/sdk/dsp/LoudnessMeter.cpp" -o "$out"
"$out" > "$root/crates/zonus-dsp/tests/loudness_reference.txt"
echo "wrote $(wc -l < "$root/crates/zonus-dsp/tests/loudness_reference.txt") lines (zonus $(git -C "$zonus" rev-parse --short HEAD))"
