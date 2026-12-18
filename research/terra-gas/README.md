# Terra header proof gas rehearsal, no funds

From this directory, with Rust 1.85.1 (wasm32-unknown-unknown installed), Node 22+, and Cargo lockfile:

```sh
cargo build --locked --release --target wasm32-unknown-unknown --lib
npx --yes --package binaryen@123.0.0 wasm-opt \
  target/wasm32-unknown-unknown/release/hunter_pass_terra_gas.wasm \
  --enable-bulk-memory --enable-reference-types -O2 -o /tmp/hunter-terra-probe.wasm
cargo run --locked --features meter --bin meter -- /tmp/hunter-terra-probe.wasm
```

The probe compiles the same Rust light-client verification module and uses the Cosmos VM host's Ed25519 verification. The valid historical test and a reordered-header rejection are both checked. On the development run the valid proof used **4,092,557,025 VM gas** in this isolated query. This is not a Terra transaction gas quote and excludes settlement, storage writes, SDK transaction overhead, and chain live configuration. This WASM is never a deployment artifact.

## Full Hunter Pass size gate

From the repository root, install Rust 1.85.1 with the wasm32-unknown-unknown target
and matching rust-src, then run `bash scripts/build-size-wasm.sh`. The script
uses pinned Rust/Binaryen versions, rebuilds Rust's standard library for size,
and fails if the actual uncompressed artifact exceeds 819,200 bytes.

The final development build measured **811,213 bytes**, 7,987 bytes under the bound.
With the compact compiler profile the identical real-header gas fixture also passed,
including rejection of reordered headers (4,340,438,950 raw VM gas, not a Terra transaction quote).
The contract still contains the same three-block consensus verification, trust
threshold and VDF. Only compiler size options and CW721 error text changed.
Phoenix-1 and live keeper signing were not enabled; run an audited integrated
rehearsal before considering live deployment.
