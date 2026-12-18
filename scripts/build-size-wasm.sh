#!/usr/bin/env bash
# Deterministic no-funds development build. Does not publish or deploy.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
rust=1.85.1
target=wasm32-unknown-unknown
limit=819200
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/contracts/target-terra}"
# Pin the compiler and rebuild std with size flags. Only panic and debug
# diagnostics are stripped; the proof rules and release guard do not vary.
export RUSTC_BOOTSTRAP=1
export RUSTFLAGS='-Z fmt-debug=none -Z location-detail=none -C target-feature=-reference-types,-multivalue,-bulk-memory'
output="${1:-$root/contracts/artifacts/hunter_pass.wasm}"
cd "$root/contracts"
cargo "+$rust" -Zbuild-std=std,panic_abort -Zbuild-std-features=panic_immediate_abort,optimize_for_size \
    build --locked --release --target "$target"
mkdir -p "$(dirname "$output")"
npx --yes --package binaryen@123.0.0 wasm-opt \
    "$CARGO_TARGET_DIR/$target/release/hunter_pass.wasm" \
    --enable-bulk-memory --enable-reference-types -Oz --merge-similar-functions -o "$output"
bytes="$(wc -c < "$output")"
printf 'uncompressed_bytes=%s\nlimit_bytes=%s\n' "$bytes" "$limit"
test "$bytes" -le "$limit"
sha256sum "$output"
