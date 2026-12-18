#!/usr/bin/env bash
# Local review build only. Does not upload, migrate or sign anything.
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export RUSTC_BOOTSTRAP=1
export RUSTFLAGS='-Z fmt-debug=none -Z location-detail=none -C target-feature=-reference-types,-multivalue,-bulk-memory'
cargo +1.85.1 -Zbuild-std=std,panic_abort -Zbuild-std-features=panic_immediate_abort,optimize_for_size \
    build --locked --release --target wasm32-unknown-unknown
mkdir -p release
npx --yes --package binaryen@123.0.0 wasm-opt \
    "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/hunter_pass.wasm" \
    --enable-bulk-memory --enable-reference-types -Oz --merge-similar-functions \
    -o release/hunter_pass_local_only.wasm
(cd release && sha256sum hunter_pass_local_only.wasm > SHA256SUMS)
