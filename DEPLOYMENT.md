# Hunter Pass • experimental block-hash draw

This branch requires a fresh instantiation. Do not migrate a live contract. Phoenix-1 execution and wallet signing remain disabled. The hosted browser demo uses independent simulated draws.

## Chain integration required

- Sunday 16:00 UTC freezes eligible NFTs and owners. Minting and transfers resume at Sunday 22:00 UTC (Monday 01:00 in Türkiye), four hours after the scheduled draw, even if settlement is pending. Burn, unbond and claim stay independent of this window.
- At Sunday 18:00 UTC use the last finalized block **strictly before** the boundary. The consensus host must authenticate adjacent block headers H and H+1 with time(H) < scheduled_at <= time(H+1) and take H's canonical 32-byte block ID hash. No wallet or contract manager supplies entropy.
- A required native chain integration must invoke Wasm sudo with scheduled_at, prior_height, prior_time, next_time (times in integer UTC Unix seconds) and prior_hash (base64). It must retry the SAME historical anchor after failures. No such integration is provided or confirmed on Terra. A normal contract deployment cannot schedule this itself. Sudo is a privileged trust boundary. The contract checks schedule and shape, not header authenticity or adjacency. Privileged forgery or validator bias cannot be ruled out. Never expose an arbitrary sudo relay.
- The contract hashes the fixed domain HunterPass/block-vdf/v2, length-prefixed chain ID and contract address, week, scheduled time, prior height and hash. Lengths and integers are unsigned 64-bit big-endian. No caller or proof submission time enters the seed. The first accepted challenge stays fixed. No active entries means the pot rolls over. There is no commitment, reveal or public start message.
- Proof generation is external. A submitter still needs to deliver the proof and transactions must process any payout batches. No service is activated here. A missing callback or proof stalls settlement and future weekly draws. The VDF is experimental. It cannot guarantee unbiased randomness, quantum resistance, a particular delay or affordable verification gas.
- The contract verifies the proof, hashes the domain, seed and output, then samples six unique values from 1 through 53 without replacement. NFT picks are sorted and checked for duplicates. Different NFTs may have the same six numbers. Winners split equally. The draw record retains the challenge and draw seed.

## One-time fee wallet

Set the required protocol_fee_recipient field in the instantiate JSON to your own public 20-byte Terra account address. There is no fallback. Verify wallet control separately. A correct checksum does not prove ownership. No manager method can change the recipient. Before a reviewed release, pin the exact same address in chain-read.js as DEPLOYMENT.feeRecipient. Keep validator and admin configuration separate.

Only converted staking rewards fund the 10% fee. The fee first replenishes the native proof bounty up to 10 LUNA. The wallet receives the remainder in ampLUNA, which can be zero. Direct LUNA stake donations remain permanent principal.

## Reserve checks

The contract has one account. Native matured principal, verified native rewards and bounty are separately accounted. Claims require liquid coverage of all three. Conversion checks coverage and reconciles balance changes. Jackpot payments use accounted CW20 ampLUNA. A shortfall can block claims. Validator slashing or larger queues can delay or prevent withdrawals. Burns retain 10 LUNA and queue a nominal 90 LUNA. Wait at least four days for a batch, then 21 days from actual undelegation. At most 50 requests per batch and at least three days between batches. Processing needs transactions.

## Reproduce the checks

Run cargo test --lib --locked -- --nocapture and cargo build --locked --release --target wasm32-unknown-unknown under contracts. From the repository root run node block-vector.cjs and node stake-test.cjs.

The local cw-multi-test example uses a synthetic hash of 32 bytes each equal to 0x4d at height 12347. Week 1 is scheduled at Unix 1798999200. The short VDF uses 65,536 steps, producing 3, 12, 16, 26, 47, 51. The 4,294,967,296-step production parameter rejects the short fixture. No real Terra header, production proof, live staking, real Eris conversion or production gas was tested. The fee stress case deliberately exaggerates simulated yield to exercise nonzero forwarding.

Any older operational instructions, scheduled workflows or fixtures referring to contribution windows are obsolete for this experimental branch. No production release is authorized by the tests.
