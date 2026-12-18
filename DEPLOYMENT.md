# Hunter Pass • experimental five-block draw

This branch requires a fresh instantiation. Do not migrate a live contract. Phoenix-1 execution and wallet signing remain disabled. The hosted browser demo uses independent simulated draws.

## Chain integration required

- Sunday 16:00 UTC freezes eligible NFTs and owners. Minting and transfers resume at Sunday 22:00 UTC (Monday 01:00 in Türkiye), four hours after the scheduled draw, even if settlement is pending. Burn, unbond and claim stay independent of this window.
- The VDF input uses the first five consecutive finalized blocks whose chain timestamps are at or after Sunday 16:00 UTC. Authenticate the predecessor strictly before 16:00 UTC and all five following consecutive headers. There is no user choice of the block range. Calculation can start after the fifth block is finalized; the contract does not verify a proof or settle results before 18:00 UTC. A proof calculated off-chain can reveal the result to its calculator earlier.
- A required native chain integration must invoke Wasm sudo with scheduled_at, prior_height, prior_time, and exactly five blocks in height order (each with height, time in integer UTC Unix seconds and a canonical 32-byte block ID hash encoded as base64). Verify consensus finality, header linkage and the actual block IDs on the host, and retry the same historical range. The contract checks shape, ordering, cutoff and host height/time, but cannot prove that the supplied headers are canonical. This integration is not provided or confirmed on Terra. Do not add a wallet/admin relay.
- The seed is SHA-256 over the fixed domain HunterPass/block-vdf/v3, length-prefixed chain ID and contract address, week, scheduled time, predecessor height and the five ordered pairs of block height and raw block ID hash. Lengths and numbers are unsigned 64-bit big-endian. No caller or proof submission time enters the seed. The first accepted batch stays fixed. An empty ticket snapshot rolls over. There is no commitment, reveal or public anchor submission.
- Proof generation is external. A submitter still needs to deliver the proof and transactions must process any payout batches. No service is activated here. A missing callback or proof stalls settlement and future weekly draws. The VDF is experimental. It cannot guarantee unbiased randomness, quantum resistance, a particular delay or affordable verification gas. The sample scheduled keeper starts its draw run at 18:01 UTC and remains opt-in behind the new five-block live gate; external preparation can begin earlier.
- The contract verifies the proof, hashes the domain, seed and output, then samples six unique values from 1 through 53 without replacement. NFT picks are sorted and checked for duplicates. Different NFTs may have the same six numbers. Winners split equally. The draw record retains the challenge and draw seed.

## One-time fee wallet

Set the required protocol_fee_recipient field in the instantiate JSON to your own public 20-byte Terra account address. There is no fallback. Verify wallet control separately. A correct checksum does not prove ownership. No manager method can change the recipient. Before a reviewed release, pin the exact same address in chain-read.js as DEPLOYMENT.feeRecipient. Keep validator and admin configuration separate.

After converting verified staking rewards, 10% of the resulting ampLUNA (rounded down to whole micro-units) goes to the protocol wallet and the remainder to the jackpot. No proof submission reward or native reserve is retained. The submitter pays normal network gas. Direct LUNA stake donations remain permanent principal.

## Reserve checks

The contract has one account. Native matured principal and verified native rewards are separately accounted. Claims require liquid coverage of both. Conversion checks coverage and reconciles balance changes. Jackpot payments use accounted CW20 ampLUNA. A shortfall can block claims. Validator slashing or larger queues can delay or prevent withdrawals. Burns retain 10 LUNA and queue a nominal 90 LUNA. Wait at least four days for a batch, then 21 days from actual undelegation. At most 50 requests per batch and at least three days between batches. Processing needs transactions.

## Reproduce the checks

Run cargo test --lib --locked -- --nocapture and cargo build --locked --release --target wasm32-unknown-unknown under contracts. From the repository root run node block-vector.cjs and node stake-test.cjs.

The local cw-multi-test example uses five synthetic block IDs with bytes 0x4d through 0x51, one repeated byte value per 32-byte hash. The local 65,536-step VDF tests do not verify a real Terra header, production proof, live staking, real Eris conversion or production gas. The fee stress case deliberately exaggerates simulated yield.

Any older operational instructions, scheduled workflows or fixtures referring to contribution windows are obsolete for this experimental branch. No production release is authorized by the tests.
