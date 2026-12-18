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

The locally size-optimized complete contract, including the existing NFT/position accounting, measured **918,796 bytes uncompressed** with Rust size optimization and Binaryen 123 `-Oz --converge --merge-similar-functions`. It exceeds the stock wasmd v0.54.12 store-code bound of **819,200 bytes**; gzip does not avoid the decompression cap. Do not release this build. Reduce the complete contract's wire/serialization footprint and re-check the actual optimized release artifact before merging or planning a live rehearsal. Preserve the single-contract architecture unless the owner explicitly chooses otherwise.
