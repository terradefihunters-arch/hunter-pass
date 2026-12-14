# Proposed fixed future block VDF — review requirements, not implemented

The current experimental draw is not suitable for real funds. This proposal does not change the contract, keeper, release flag or compiled WASM.

## Weekly target
- Preserve Sunday 18:00 UTC as the approximate target time and the Sunday 16:00 UTC entry cutoff.
- At or before the entry cutoff, lock one deterministic future Terra height. An illustrative 6 seconds/block estimate yields 1,200 blocks in two hours. The estimate is not a guarantee.
- A future adaptive estimator must use authenticated historical observations and a deterministic reference point. Neither the caller's chosen execution height nor a discretionary admin adjustment should select the target. Lock the target before its data is knowable and ensure entries are closed before it can occur. Do not reselect a target if it arrives early, late or the result is undesirable.
- Authenticate the exact finalized target block data using an independently reviewed chain-native interface or a trust-minimized proof with a suitable security and liveness model. Standard CosmWasm BlockInfo does not provide historical block hashes. Do not trust arbitrary relayer claims or substitute public height/time as secure entropy.
- Use a domain-separated seed bound to chain, contract, draw week and authenticated target data. Assess proposer bias and precomputation against the chosen source.

## VDF
- Retain verifiable delay as a design candidate. Target approximately one hour of sequential computation under a conservative attacker hardware model; this is not a guaranteed wall-clock duration.
- The current 65,536-step RSA experiment is not a production parameter. Benchmark evaluation, proof generation, and on-chain verification, including transaction gas/size limits and keeper availability.
- A time lock alone does not enforce delayed computation. A chain speed change does not directly change off-chain VDF work.
- Proof submission must be permissionless. Define timeouts, non-selective failure behavior and preservation of exits and principal. A failed draw must not permit profitable selective cancellation.

## Long-term cryptography
- A Terra post-quantum consensus/signature upgrade does not automatically make application-level RSA VDF post-quantum secure.
- The existing repeated-squaring RSA construction depends on unknown group order; sufficiently capable quantum factoring could defeat that assumption. Raising the iteration count is not a fix for a broken assumption.
- Decide before irreversible deployment whether to accept immutable cryptography risk or introduce a narrowly scoped, independently audited cryptographic transition with transparent governance, future-week activation and no arbitrary access to funds or economic terms. Such a transition would be a change to the requested validator-only admin model and needs explicit approval. Do not add it silently.
- Without an authorized transition, a replacement contract would require a planned and voluntary user exit/migration path; existing locked or permanently staked funds cannot be assumed transferable.

Reference: https://docs.rs/cosmwasm-std/latest/cosmwasm_std/struct.BlockInfo.html
Reference: https://drops.dagstuhl.de/entities/document/10.4230/LIPIcs.ITCS.2019.60
Reference: https://www.nist.gov/cybersecurity-and-privacy/what-post-quantum-cryptography

No mainnet deployment until the authenticated entropy source, delay parameters, gas costs and failure model have been reviewed and tested.
