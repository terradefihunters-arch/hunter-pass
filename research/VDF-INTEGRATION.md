# Hunter Pass: experimental VDF draw

This is a development implementation, not approved for real funds. Phoenix-1 release and keeper broadcasting remain disabled. The previous mainnet-review branch and its reviewed WASM are not modified by these commits.

## Draw
- The scheduled Sunday draw invokes `start_draw`. With eligible NFTs, it reserves the existing accounted jackpot and stores a 32-byte challenge derived from chain ID, contract address, week, scheduled time, and the actual start block height/time.
- `get_vdf_challenge` returns the seed, fixed step count (65536), source height, earliest resolution height (source + 5), and expiration (scheduled time + 24 hours).
- The keeper computes the experimental Pietrzak-style repeated-squaring output and 16 proof elements. `resolve_draw` accepts output and proof in base64 (CosmWasm Binary). No external beacon or trusted proof producer is required.
- The contract checks the proof and derives six distinct numbers with the existing rejection-sampling algorithm. Existing indexed winner selection, bounded payouts, fee and staking accounting are retained.
- An unverified draw may be expired by anyone after the deadline; its jackpot is not spent, and the same week is not redrawn. A verified payout cannot be canceled. A missing keeper still requires another caller to trigger these transactions. A start after the deadline skips that week.
- `target_round` remains a legacy JSON field for compatibility; it now denotes the source block height.

## Outstanding blockers
- The start block is selectable and its timestamp/height are public. The VDF does not remove this bias. The 65536-step parameter is only a test fixture, not a secure time delay. No deployment with real funds.
- Independent cryptographic review (group/encoding/proof soundness, parameter selection), authenticated unbiased entropy, chain gas measurement, and operational testing are required.
- The old mainnet-review branch, deployment package and any copies sent to reviewers are NOT updated by this development commit. Send updated source after the build and review; do not deploy any previous artifact as the VDF version.
- Admin and web wallet enhancements from the earlier separate branch are not automatically merged.

## Local tests
```
cd contracts
cargo test
```
The unit proof tests and integrated settlement fixture cover verification and rejection, payout accounting, and expiry. The synthetic fixture deliberately fixes the seed for known winning NFTs; it is not evidence of unbiased real draws. Build results are available in GitHub Actions.
