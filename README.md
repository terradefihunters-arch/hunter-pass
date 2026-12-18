# Hunter Pass

Weekly staking jackpot prototype for Terra. **The included contract and WASM are local only.** The separate Phoenix-1 keeper is inactive until a compatible deployment is available.

- [Contract](contracts/src/contract.rs) · [Compiled WASM](contracts/release/hunter_pass_local_only.wasm) · [Website](https://terradefihunters-arch.github.io/hunter-pass/site/)
- Mint with 100 LUNA and six numbers from 1 to 53. Three authenticated blocks from Sunday 16:00 UTC seed the VDF; settlement opens at 18:00 UTC. Mint and transfers reopen at 22:00 UTC.
- Rewards are tracked separately from principal. The jackpot pays in ampLUNA; withdrawals follow the staking unbond period. The admin can change the validator and the fee recipient. The keeper cannot perform either operation.

Rebuild locally with `bash contracts/build.sh` (Rust 1.85.1 with `rust-src` and the Wasm target, plus Node). The review build caps lifetime issuance at 16 passes and uses a pinned checkpoint. Full VDF timing, gas, and live Eris behavior are not verified.

## Tests

[Open the test results](TEST-RESULTS.md) to see what passed, what was rejected, and what is still pending.

## Phoenix-1 keeper

[Keeper](contracts/keeper.mjs) · [VDF prover](contracts/hunter_vdf.c) · [Schedule](.github/workflows/hunter-pass-keeper.yml)

The keeper targets a future immutable Phoenix-1 deployment with this message format. Never use the local WASM as a live release. Confirm full proof timing, gas, signed header compatibility and Eris behavior before enabling.

- Daily at 05:17 UTC and Sunday at 15:37 UTC, check eligible unbond batches, refresh the checkpoint when needed, harvest and convert before cutoff. Owners claim their own withdrawals.
- Sunday at 16:05 UTC, submit the three finalized blocks, compute the long proof and settle at or after 18:00 UTC. Sunday at 19:11 UTC and daily runs retry unsettled rounds. A restart recomputes the proof. No admin authority or transfer funds are needed.
- Use a separately funded, low-balance gas wallet on the Terra 330 derivation path. Never commit wallet words. Configure the hunter-pass-production environment secret HUNTER_PASS_BOT_MNEMONIC and the HUNTER_PASS_ variables listed in the workflow, including a reviewed 40-character release SHA, contract and wallet addresses, code ID, lowercase WASM SHA-256, HTTPS RPC with historical headers and validator sets, gas price in uluna and positive fee limits per transaction and run. PROOF_RPC_URLS is optional with the same prefix.
- Enable the repository variable HUNTER_PASS_KEEPER_ENABLED only after configuration. Check the first manual daily run and monitor scheduled runs, gas funds and checkpoint age independently. GitHub can delay or disable schedules. An expired checkpoint cannot be repaired by this keeper.
- For an independent scheduler, run npm ci --ignore-scripts and cc -O3 hunter_vdf.c -o hunter_vdf -lcrypto in contracts with Node 22+ and OpenSSL headers. Supply the workflow step's environment securely and run node keeper.mjs with KEEPER_MODE=daily or draw. Use one scheduler and prevent overlapping processes.
