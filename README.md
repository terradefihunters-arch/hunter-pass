# Hunter Pass

Weekly staking jackpot prototype for Terra. **Local review only.** This code cannot run on Terra mainnet.

- [Contract](contracts/src/contract.rs) · [Compiled WASM](contracts/release/hunter_pass_local_only.wasm) · [Website](https://terradefihunters-arch.github.io/hunter-pass/site/)
- Mint with 100 LUNA and six numbers from 1 to 53. Three authenticated blocks from Sunday 16:00 UTC seed the VDF; settlement opens at 18:00 UTC. Mint and transfers reopen at 22:00 UTC.
- Rewards are tracked separately from principal. The jackpot pays in ampLUNA; withdrawals follow the staking unbond period. No keeper, public simulator, admin payout switch or live signing is included.

Rebuild locally with `bash contracts/build.sh` (Rust 1.85.1 with `rust-src` and the Wasm target, plus Node). The review build caps lifetime issuance at 16 passes and uses a pinned checkpoint. Full VDF timing, gas, and live Eris behavior are not verified.

## Tests

Four local checks passed in the separate review package. The integration test replays three signed Terra blocks, verifies a real short VDF proof, and checks ampLUNA balances after payout. It also rejects invalid proofs, early settlement, and a second payout. Staking, fees, and redemption were checked in the same local suite.

The quick run uses 65,536 squarings. The full 4,294,967,296-squaring run is pending. No real funds were used; this is not a mainnet release.
