# Hunter Pass test results

**4 passed · 0 failed · 1 pending** — 18 December 2026

These tests ran in a local Cosmos transaction simulator, not on Terra testnet or mainnet. No real funds were used.

| Check | Result |
| --- | --- |
| Mint, stake, fees and exit | **Passed** — 100 test LUNA staked per pass; reward conversion and fee payment checked; 90 test LUNA claimed once after unbonding. |
| Three finalized Terra blocks | **Passed** — a recorded signed block sequence verified; the wrong order and wrong cutoff were rejected. |
| Draw to ampLUNA payout | **Passed** — a valid 65,536-step VDF proof paid two winners 50 units each out of a 101-unit pot. One unit rolled over. Early, invalid and repeated settlements were rejected. |
| Eligibility and rollover | **Passed** — cutoff owners received the payout; a late mint did not join the old draw. With no match, the pot stayed intact. |
| Full 4,294,967,296-step VDF | **Pending** — long proof generation is in progress, so this test was skipped in the fast suite. |

Local test runner output:

```text
test result: ok. 4 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out
```

This is a local verification report, not a GitHub Actions run or a release approval.

## Additional local checks · 18 December 2026

**6 passed · 0 failed** on [fbc0974](https://github.com/terradefihunters-arch/hunter-pass/commit/fbc0974dc017ff4243df08e8714596ceefc8d858). These checks used a temporary Rust test harness with mocked balances and contract responses. The unmodified contract compiled with `cargo test --locked --lib` and reported zero built-in unit tests. The six checks below ran separately. The earlier simulator suite was not rerun.

| Check | Observed result |
| --- | --- |
| Number entry | Rejected duplicates, 0 and 54. Accepted and sorted a valid set containing 1 and 53. |
| Number selection | All 10,000 deterministic samples contained six distinct numbers in 1–53. This checks range and uniqueness only. |
| Sunday schedule | Entries closed at 16:00 UTC and reopened at 22:00 UTC. At the cutoff, the next cutoff advanced one week. |
| Prize allocation | Only owners recorded strictly before cutoff qualified. Two matching passes received payment instructions for 50 units each from 101. One unit remained. No match preserved the full pot. |
| Exit | Unbonding was blocked before day 4. A 90 LUNA claim was allowed once, 21 days after unbonding began. Reward and jackpot accounting stayed unchanged. |
| Principal reserve | Conversion was blocked when spending the rewards would leave the matured principal one micro-LUNA short. |

**Still open** — The contract uses 4,294,967,296 VDF steps. The earlier short proof does not establish full proof timing or gas costs. Live Eris behavior and end-to-end draw automation remain unverified. This build accepts only the local chain.

## Fee wallet update · 18 December 2026

The six local checks above passed again, along with one new mocked test. Only the admin could change the fee wallet. Empty and self addresses were rejected. The change moved no funds. The next simulated conversion directed 10 of 100 new ampLUNA units to the new wallet and credited 90 to the jackpot. No live transactions were made.

## Keeper compatibility · 18 December 2026

Six mocked keeper scenarios passed locally (daily maintenance, Sunday draw timing, existing challenge, concurrent settlement, short-challenge rejection and consecutive block selection). The restored C prover now uses the contract modulus. Its 65,536-step output passed the Rust short verifier and was rejected by the long verifier as expected. The separate Rust harness passed 21 checks including this compatibility check. Missing configuration stopped signing. No mainnet deployment, signed transaction, full-length proof or scheduled production run was tested.
