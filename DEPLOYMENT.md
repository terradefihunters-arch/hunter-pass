# Hunter Pass • experimental three-block Terra verifier

This branch requires a fresh instantiation. Do not migrate a live contract. Phoenix-1 execution and wallet signing remain disabled. The hosted browser demo uses independent simulated draws.
The compact full development WASM measured 811,213 uncompressed bytes, below the 819,200-byte reference limit. The [archived build and gas notes](https://github.com/terradefihunters-arch/hunter-pass/blob/0a6651251cc26ec3bbded25e876d457521900ec0/research/terra-gas/README.md) describe the original measurement. A passing size check does not authorize live deployment.

## Authenticated draw inputs

- Sunday 16:00 UTC freezes eligible NFTs and owners. Mint and transfers resume at 22:00 UTC, even if settlement is pending. Burn, unbond and claim stay independent.
- At initialization an operator must verify and pin a recent canonical Terra checkpoint, including its next validator-set hash. The contract cannot establish that first trust root by asking an RPC. The permissionless light-client updater checks later signed headers against that checkpoint and never advances it past an unanchored cutoff. The 14-day trust window is a development assumption, not permanent recovery; keep it refreshed and verify its margin against the real chain rules before release. There is no reset or alternate random source.
- Submit the predecessor (timestamp before 16:00 UTC), first and second eligible headers, and a light-client proof for the third. CometBFT's signed commit and validator-set transitions authenticate the latest header. Its previous-block hash authenticates the second header, and similarly back to the predecessor. Incorrect, substituted or reordered headers fail. Verified draw input consists of the three ordered hashes after the cutoff. The test-only sudo route is not exported in WASM.
- Anyone may relay proof data. The keeper reads public RPCs, optionally via a comma-separated PROOF_RPC_URLS list. Endpoint failures do not change the block-selection rule. RPC transport should be redundantly operated. If the verifier cannot be advanced between sets, submit intermediate valid checkpoints; if its trust window expires, this build deliberately stops accepting updates rather than silently resetting.
- The VDF seed uses SHA-256 with domain HunterPass/block-vdf/v4 and fixed chain ID, contract address, week, scheduled time, predecessor height and three ordered pairs of block height and raw block hash. Calculation can start after the third block is finalized; the contract does not settle before 18:00 UTC. An off-chain calculator may know the result sooner.
- The verifier authenticates the chain's chosen headers, not an unbiased randomness source. A missing header update or VDF proof can stall weekly draws. Do not use a manually chosen replacement block. No service is activated here.
- Winners of the six unique values out of 53 split the payout equally under the unchanged contest rules.

## One-time fee wallet

Set the required protocol_fee_recipient field in the instantiate JSON to your own public 20-byte Terra account address. There is no fallback. Verify wallet control separately. A correct checksum does not prove ownership. No manager method can change the recipient. Before a reviewed release, pin the exact same address in chain-read.js as DEPLOYMENT.feeRecipient. Keep validator and admin configuration separate.

After converting verified staking rewards, 10% of the resulting ampLUNA (rounded down to whole micro-units) goes to the protocol wallet and the remainder to the jackpot. No proof submission reward or native reserve is retained. The submitter pays normal network gas. Direct LUNA stake donations remain permanent principal.

## Reserve checks

The contract has one account. Native matured principal and verified native rewards are separately accounted. Claims require liquid coverage of both. Conversion checks coverage and reconciles balance changes. Jackpot payments use accounted CW20 ampLUNA. A shortfall can block claims. Validator slashing or larger queues can delay or prevent withdrawals. Burns retain 10 LUNA and queue a nominal 90 LUNA. Wait at least four days for a batch, then 21 days from actual undelegation. At most 50 requests per batch and at least three days between batches. Processing needs transactions.

## Build the single development WASM

Install Rust 1.85.1 with the `wasm32-unknown-unknown` target and `rust-src`, plus Node.js 22+. From the repository root run `bash scripts/build-size-wasm.sh`. It produces `contracts/artifacts/hunter_pass.wasm`, checks the uncompressed size, and prints a SHA-256 checksum. The GitHub build also packages this single artifact and checksum.

The former automated tests and experimental research are preserved in the [archived review revision](https://github.com/terradefihunters-arch/hunter-pass/tree/0a6651251cc26ec3bbded25e876d457521900ec0), not in current main. The [archived GitHub build](https://github.com/terradefihunters-arch/hunter-pass/actions/runs/50284022015) passed 32 tests on that earlier source. Neither that build nor this size check is permission to deploy to Phoenix-1 or enable keeper signing.
