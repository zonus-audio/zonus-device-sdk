#!/usr/bin/env bash
# Compiles include/zonus/clap-ext.h as C11 and C++17 with every warning as an error, against the
# vendored CLAP headers, or against the CLAP include directory given as $1 (the C++ build's copy).
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
clap_include="${1:-$root/crates/zonus-clap-sys/include}"
ext_include="$root/crates/zonus-clap-ext/include"
# The one struct that crosses as data rather than as a function table (transport/1): its layout is
# the contract, so the C compilers pin it as well as the Rust test (zonus-clap-ext tests/spec.rs).
layout='#include <stddef.h>
#include <zonus/clap-ext.h>
#define ZONUS_LAYOUT(cond) _Static_assert(cond, #cond)
ZONUS_LAYOUT(sizeof(clap_zonus_transport_t) == 48);
ZONUS_LAYOUT(_Alignof(clap_zonus_transport_t) == 8);
ZONUS_LAYOUT(offsetof(clap_zonus_transport_t, steady_time) == 0);
ZONUS_LAYOUT(offsetof(clap_zonus_transport_t, song_pos_beats) == 8);
ZONUS_LAYOUT(offsetof(clap_zonus_transport_t, song_pos_seconds) == 16);
ZONUS_LAYOUT(offsetof(clap_zonus_transport_t, bar_start_beats) == 24);
ZONUS_LAYOUT(offsetof(clap_zonus_transport_t, loop_start_beats) == 32);
ZONUS_LAYOUT(offsetof(clap_zonus_transport_t, loop_end_beats) == 40);
ZONUS_LAYOUT(sizeof(clap_host_zonus_transport_t) == sizeof(void *));'
echo "$layout" | clang -std=c11 -fsyntax-only -Wall -Wextra -Wpedantic -Werror \
    -I"$clap_include" -I"$ext_include" -x c -
echo "$layout" | sed -e 's/_Static_assert/static_assert/' -e 's/_Alignof/alignof/' \
    | clang++ -std=c++17 -fsyntax-only -Wall -Wextra -Wpedantic -Werror \
    -I"$clap_include" -I"$ext_include" -x c++ -
echo "clap-ext.h compiles as C11 and C++17 against $clap_include, transport/1's layout asserted in both"
