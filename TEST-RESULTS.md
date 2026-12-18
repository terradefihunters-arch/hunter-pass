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
