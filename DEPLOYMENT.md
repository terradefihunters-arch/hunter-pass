# Hunter Pass — commit-reveal VDF with automatic keeper and manual fallback

## Active design
- Every wallet can commit one salted number per weekly draw before Sunday 16:00 UTC (19:00 Türkiye).
- Reveal the same number and backup salt from 16:00 UTC inclusive to 16:15 UTC exclusive. The browser derives a 64-byte secret locally and commits its address/chain/contract/week-bound hash. Store the number and salt privately.
- One valid reveal suffices if at least one active NFT exists. Zero reveals or zero NFTs: permissionlessly advance the week, no payout, jackpot rolls over.
- After the reveal deadline anyone may start the draw. A fixed-size XOR of domain-separated address-bound hashes and the reveal count define the seed; no caller timing, block hash, Drand, or external randomness is used. The seed is fixed once the window closes. Anyone may submit the fixed long VDF proof, and the contract derives six numbers and determines winners. Manual payout batches transfer only the recorded prize to eligible NFT owners. No timeout/reroll once there is a valid pending challenge.
- Harvest, convert, unstake processing, draw and proof/payout operations are permissionless. The optional automatic keeper signs with a dedicated low-balance gas wallet; all manual operations remain available. No keeper address is privileged in the contract. Gas is paid by the signer. Conversion retains native LUNA from the existing 10% protocol fee until the draw reward reserve reaches 10 LUNA. The first valid proof submitter receives up to 10 LUNA from this reserve, once per successful week; no reward for merely starting, invalid proofs or empty draws. Underfunded weeks pay less (or zero); jackpot and principal are not charged. Proof copying/front-running and fee accounting require review.
- Existing 100/90 LUNA principal terms, ampLUNA jackpot, 90/10 reward split, and validator-only internal admin remain. Phoenix deployment requires exactly three distinct verified validator operator addresses; instantiate with `validator` equal to the first address and `validators` equal to an array of all three. Deposits split by thirds, with integer rounding distributed over the nominal pool. Withdrawals are allocated across actual delegated balances proportionally; slashing can change actual weights and reduce available principal. Rewards from all three validators are tracked by separate atomic bank-delta replies. The manager can replace one selected slot via `update_validator_slot` (`slot`: 0, 1, or 2, `new_validator`: operator address); only that slot's actual bonded stake moves, subject to a global 21-day cooldown for nonzero redelegations. The legacy `update_validator` is restricted to single-validator local test fixtures and Phoenix requires the three-slot design. No arbitrary amounts or wallet destinations. No chain-level migration admin or arbitrary withdrawals.

## Automatic keeper setup (after independent review)
The GitHub Actions workflow `.github/workflows/hunter-pass-keeper.yml` is scheduled Sunday 16:17 UTC (19:17 Türkiye) and daily 05:17 UTC (08:17 Türkiye) for maintenance and retry. Scheduling is best-effort, not a consensus clock. The bot reads the chain time and fixed challenge, never selects entropy, and never uses the manager key. It resumes pending payouts or computes the same proof again if interrupted. It cannot reveal private contributions on behalf of users.

1. Review and commit `bot/package-lock.json` from the no-funds keeper check artifact `keeper-dependency-lock-for-review`; verify dependencies. The live workflow requires npm ci with that lock.
2. Deploy only the reviewed no-admin contract and establish a pinned source commit, contract address, code ID and SHA-256 code checksum. Ensure full-length proof and real gas tests pass.
3. Use a dedicated low-balance Terra gas wallet, not the validator-manager wallet; store its mnemonic only in the GitHub production environment secret `HUNTER_PASS_BOT_MNEMONIC`. Never post it in a chat, commit or log. Set the repository/environment variables below. Limit gas per transaction and run; fund the wallet with enough gas for verified operations.
4. Set repository variable `HUNTER_PASS_LIVE=true` only after explicit reviewed production approval. Configure the `hunter-pass-production` GitHub environment so only approved main releases may use the secret. If approvals are required, scheduled runs will wait for them.
5. Test a manual Actions run in draw mode and inspect on-chain transaction history; monitor daily runs and the fee balance. A public repository's scheduled workflows can be disabled after 60 days without repository activity; re-enable or move the same bot to another runner/server if needed. The bot is not a dependency of the contract.

Required variables: `HUNTER_PASS_RELEASE_SHA`, `HUNTER_PASS_RPC_URL`, `HUNTER_PASS_CONTRACT_ADDRESS`, `HUNTER_PASS_BOT_ADDRESS`, `HUNTER_PASS_CODE_ID`, `HUNTER_PASS_CODE_CHECKSUM`, `HUNTER_PASS_GAS_PRICE` (uluna), `HUNTER_PASS_MAX_TX_FEE_ULUNA`, `HUNTER_PASS_MAX_RUN_FEE_ULUNA`. The source's mainnet release gate is still false, and no live secret or settings were changed by this code update.

For a replacement Linux/macOS server, compile the native prover per instructions below, install locked bot dependencies with `cd bot && npm ci --ignore-scripts`, then run `node bot/bot.mjs` from the repository root with the same reviewed configuration, `HUNTER_PASS_LIVE=true` and `KEEPER_MODE=draw` or `daily`. Protect environment secrets; set the schedule locally. No chain upgrade is needed just to replace the bot. A valid proof may be submitted by any wallet; if the bot submits it first, the gas wallet earns the available draw bounty. If all workers stop, a draw can remain pending and NFT operations can remain restricted.

## Manual proof
The Complete Draw button starts or resumes the draw, computes the proof in a browser worker, and requests wallet approvals for verification and payout batches. Computation may take hours or longer; the tab must remain open. Browser speed and live transaction gas are not yet verified. The offline fallback remains available under Advanced. From the website's fixed challenge JSON, save it as challenge.json.
Linux: install C compiler and OpenSSL development headers; compile with:
```sh
cc -O3 -Wall -Wextra manual/hunter_vdf.c -o manual/hunter_vdf -lcrypto
python3 manual/prove.py challenge.json > proof.json
```
macOS with Homebrew OpenSSL:
```sh
cc -O3 -Wall -Wextra manual/hunter_vdf.c -o manual/hunter_vdf -I"$(brew --prefix openssl@3)/include" -L"$(brew --prefix openssl@3)/lib" -lcrypto
python3 manual/prove.py challenge.json > proof.json
```
Paste proof.json in the site's Verify & Finalize Draw panel. The prover receives no keys and makes no transactions. Full proof computation can take hours; no verified full-duration measurement. Only the final fixed challenge may be used.

## Independent review required
This remains a development build. MAINNET_RELEASE_ENABLED and website transaction release settings remain false. The previous block-based entropy design is obsolete; historical research files are not the active contract.
1. Audit the VDF's group, Fiat-Shamir transcript, output uniqueness and sequentiality, reveal accumulator, Sybil/grinding/censorship and last-revealer resistance. A single valid reveal meets functional eligibility, NOT a guarantee of honest unpredictable entropy. The RSA VDF is not quantum-resistant. A malicious sole contributor may precompute/grind; short reveal windows do not guarantee fairness.
2. Test long 2^32-step prover performance and full proof verification gas on Phoenix-1; ensure the proof can fit a transaction and that payouts and burns remain usable. With valid reveals and no proof, mint/transfer/burn can remain blocked indefinitely. Decide whether this liveness tradeoff is acceptable before deploying.
3. Verify Eris addresses, balance conservation, all three-validator real chain staking, reward, proportional exit and redelegation paths (including slashing and unbonding limits), frontend signing, and no-admin instantiation. Record approved source commit, artifact SHA256, code ID and contract address. Build the locally bundled reviewed CosmJS signer. Set the exact address in chain-read.js and release settings in manual-draw.js and admin.html only after review. No old ZIP or previous deployment is valid evidence.
4. Deploy a fresh reviewed contract with no initial funds and no migration admin; internal manager only redelegates. Production enabling requires explicit release approval and successful tests.

No chain transaction or deployment was performed by these source changes.
