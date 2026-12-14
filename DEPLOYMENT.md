# Hunter Pass — manual commit-reveal VDF review and deployment

## Active design
- Every wallet can commit one salted number per weekly draw before Sunday 16:00 UTC (19:00 Türkiye).
- Reveal the same number and backup salt from 16:00 UTC inclusive to 16:15 UTC exclusive. The browser derives a 64-byte secret locally and commits its address/chain/contract/week-bound hash. Store the number and salt privately.
- One valid reveal suffices if at least one active NFT exists. Zero reveals or zero NFTs: permissionlessly advance the week, no payout, jackpot rolls over.
- After the reveal deadline anyone may start the draw. A fixed-size XOR of domain-separated address-bound hashes and the reveal count define the seed; no caller timing, block hash, Drand, or external randomness is used. The seed is fixed once the window closes. Anyone may submit the fixed long VDF proof, and the contract derives six numbers and determines winners. Manual payout batches transfer only the recorded prize to eligible NFT owners. No timeout/reroll once there is a valid pending challenge.
- Harvest, convert, unstake processing, draw and proof/payout operations are manual; no automatic keeper or mnemonic. Gas is paid by the signer. Conversion retains native LUNA from the existing 10% protocol fee until the draw reward reserve reaches 10 LUNA. The first valid proof submitter receives up to 10 LUNA from this reserve, once per successful week; no reward for merely starting, invalid proofs or empty draws. Underfunded weeks pay less (or zero); jackpot and principal are not charged. Proof copying/front-running and fee accounting require review.
- Existing 100/90 LUNA principal terms, ampLUNA jackpot, 90/10 reward split, and validator-only internal admin remain. No chain-level migration admin or arbitrary withdrawals.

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
3. Verify Eris addresses, balance conservation, all real chain staking and reward paths, frontend signing, and no-admin instantiation. Record approved source commit, artifact SHA256, code ID and contract address. Build the locally bundled reviewed CosmJS signer. Set the exact address in chain-read.js and release settings in manual-draw.js and admin.html only after review. No old ZIP or previous deployment is valid evidence.
4. Deploy a fresh reviewed contract with no initial funds and no migration admin; internal manager only redelegates. Production enabling requires explicit release approval and successful tests.

No chain transaction or deployment was performed by these source changes.
