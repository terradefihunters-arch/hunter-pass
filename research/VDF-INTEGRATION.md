# Hunter Pass: fixed-target long VDF development candidate

**NOT safe to deploy with real funds.** Phoenix-1 contract and keeper release gates remain disabled. No new admin authority, jackpot withdrawal, principal withdrawal, arbitrary migration, or economic-term changes were introduced. Earlier reviewed artifacts and branches remain unchanged.

## Weekly plan
- Sunday 16:00–16:30 UTC: anyone may call `plan_draw` once. Target = current height + ceil((scheduled Sunday 18:00 UTC - current time) / 6 seconds). The plan is immutable for that week. This is a six-second estimate, not a guaranteed UTC alignment; the plan transaction's execution block is not fixed by the protocol.
- `get_vdf_plan` exposes the stored target. In the current development-only capture, `start_draw` must execute in exactly that target height (no substitute height); mint/transfer are already closed, and burn is blocked from the target until settlement/expiry.
- The experimental seed uses host-authenticated target height and timestamp plus domain, chain, address, week and schedule. **It does NOT contain the real target block hash.** Standard CosmWasm BlockInfo does not expose the hash. The plan/capture code explicitly rejects Phoenix-1; a native authenticated historical header interface or a reviewed proof is still required.
- A periodic keeper cannot reliably land a transaction in an exact six-second block. The current keeper can plan, but exact capture can fail. It must not silently choose another target. If no valid draw starts or resolves by the scheduled 24-hour deadline, permissionless expiry/skip preserves the jackpot; this does not solve selective abort/censorship. A verified payout must finish.
- Actual draw time and prize snapshot can occur before/after the scheduled Sunday 18:00 UTC time when the target arrives early/late. The six-second estimate must be revisited if chain speed changes. Real deployment requires a reviewed target anchoring and authenticated historical data design.

## Long VDF
- Compiled WASM uses exactly 2^32 = 4,294,967,296 sequential squares, and 32 proof elements (8192 bytes excluding output/encoding). The unit-test binary intentionally uses 2^16 for fast CI. A short proof is rejected for the long parameter.
- `bot/hunter_vdf.c` is a native OpenSSL Montgomery prover; its output is independently checked against the existing Python reference at 2^16. The helper reuses the first midpoint, so naive proof plus evaluation is about 1.5T squares plus smaller exponentiations.
- One local benchmark of 1,048,576 Montgomery squares measured 1.062 seconds (about 72.5 minutes extrapolated for evaluation and 109 minutes for evaluation plus proof). Hardware performance varies; no full 2^32 proof was timed. Faster attacker hardware, precomputation, RSA unknown-order assumptions and gas limits must be independently reviewed. One hour is not guaranteed.
- The keeper workflow is prepared for long computations and remains release gated; it does not run on mainnet. Its locked npm dependencies and reviewed release pin still require deployment verification.
- Terra gas usage and transaction size for 32 proof elements are not yet measured. Native prover short-vector test is not a production proof or a security audit.

## Deployment decision
Do not set the mainnet flags or deploy as immutable before the entropy source, timing/target, proof soundness, liveness, gas and operational tests are reviewed. The existing contract admin may only redelegate the actual bonded stake. An unrestricted WASM migration admin can bypass all application-level protections; never treat that as compatible with guaranteed jackpot/principal isolation. A future separately governed cryptography transition would require explicit agreement and a fresh audit.

See also VDF-FUTURE-BLOCK-DESIGN.md for the target security requirements.
