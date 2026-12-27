#!/usr/bin/env bash
# Regenerates the committed bindings of zonus-clap-sys and zonus-clap-ext with bindgen 0.73.
# Needs libclang (Xcode command-line tools on macOS; LIBCLANG_PATH overrides the lookup).
# Run after updating the vendored CLAP headers or include/zonus/clap-ext.h, then review the diff.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
if [[ -z "${LIBCLANG_PATH:-}" && "$(uname)" == Darwin ]]; then
    export LIBCLANG_PATH="$(dirname "$(xcrun --find clang)")/../lib"
fi
cargo run --quiet --manifest-path "$root/tools/regen-bindings/Cargo.toml" -- "$root"
rustfmt --edition 2024 "$root/crates/zonus-clap-sys/src/bindings.rs" "$root/crates/zonus-clap-ext/src/bindings.rs"
