import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { DirectSecp256k1HdWallet } from '@cosmjs/proto-signing';
import { SigningCosmWasmClient } from '@cosmjs/cosmwasm-stargate';
import { GasPrice } from '@cosmjs/stargate';
import { stringToPath } from '@cosmjs/crypto';

const { RPC_URL, CONTRACT_ADDRESS, BOT_MNEMONIC, CHAIN_ID, GAS_PRICE } = process.env;
if (![RPC_URL, CONTRACT_ADDRESS, BOT_MNEMONIC, CHAIN_ID, GAS_PRICE].every(Boolean)) {
  throw new Error('Missing required environment settings');
}
// Production target is Terra Phoenix-1. Do not sign or broadcast from
// this development branch before audit and explicit release.
const AUDITED_RELEASE = false;
if (CHAIN_ID !== 'phoenix-1' || !AUDITED_RELEASE) {
  throw new Error('Phoenix-1 keeper: production transactions disabled until audited release');
}
const wallet = await DirectSecp256k1HdWallet.fromMnemonic(BOT_MNEMONIC, { prefix: 'terra', hdPaths: [stringToPath("m/44'/330'/0'/0/0")] });
const [account] = await wallet.getAccounts();
const client = await SigningCosmWasmClient.connectWithSigner(RPC_URL, wallet, {
  gasPrice: GasPrice.fromString(GAS_PRICE)
});
if (await client.getChainId() !== CHAIN_ID) throw new Error('Wrong chain');
const query = msg => client.queryContractSmart(CONTRACT_ADDRESS, msg);
const mode = process.env.KEEPER_MODE || 'daily';
if (!['daily','draw'].includes(mode)) throw new Error('Invalid keeper mode');
const send = async msg => {
  const result = await client.execute(account.address, CONTRACT_ADDRESS, msg, 'auto');
  console.log(Object.keys(msg)[0], result.transactionHash);
};

// Compiled OpenSSL helper. No wallet secrets are passed to the child.
// 2^32 sequential steps; short proofs are rejected by deployed WASM.
const VDF_STEPS = 4294967296;
const prover = fileURLToPath(new URL('./hunter_vdf', import.meta.url));
function makeVdfProof(seed) {
  const b = Buffer.from(seed,'base64');
  if (b.length !== 32) throw Error('Invalid VDF seed');
  const result = execFileSync(prover,[b.toString('hex'),String(VDF_STEPS)],{
    encoding:'utf8', timeout:5*60*60*1000, maxBuffer:128*1024,
    env:{PATH:process.env.PATH||'/usr/bin:/bin'}
  }).trim().split(/\r?\n/);
  if(result.length!==33 || result.some(v=>!(/^[0-9a-f]{512}$/.test(v)))) throw Error('Invalid VDF prover output');
  const [output,...proof]=result.map(v=>Buffer.from(v,'hex').toString('base64'));
  return {output,proof};
}

// Experimental exact-height capture is not reliable with a periodic keeper.
// An authenticated historical block proof must replace it before mainnet release.
async function draw() {
  let status = await query({ get_draw_status: {} });
  const now = Date.parse((await client.getBlock()).header.time) / 1000;
  if (!Number.isFinite(now)) throw new Error('Invalid chain block time');
  if (!status.pending_draw) {
    const scheduled=Number(status.next_draw_at);
    const cutoff=scheduled-7200;
    let plan=await query({get_vdf_plan:{}});
    if (!plan && now>=cutoff && now<cutoff+1800) {
      await send({plan_draw:{}});
      plan=await query({get_vdf_plan:{}});
    }
    const height=Number(await client.getHeight());
    if (now>=scheduled+86400 ||
        (now>=scheduled && Number((await query({get_config:{}})).active_nft_count)===0) ||
        (plan && height===Number(plan.target_height))) {
      await send({start_draw:{}});
      status=await query({get_draw_status:{}});
    } else if (plan && height>Number(plan.target_height)) {
      console.error('Exact target capture missed; no replacement block allowed.');
    }
  }
  if (!status.pending_draw) return;
  let payout = await query({ get_payout_status: {} });
  if (!payout) {
    const challenge=await query({get_vdf_challenge:{}});
    if (!challenge || Number(challenge.week)!==Number(status.pending_draw.week) ||
        Number(challenge.steps)!==VDF_STEPS) throw Error('Invalid VDF challenge');
    if (now>=Number(challenge.expires_at)) { await send({expire_draw:{}}); return; }
    const height=Number(await client.getHeight());
    if (height<Number(challenge.ready_height)) return;
    await send({resolve_draw:makeVdfProof(challenge.seed)});
    payout = await query({ get_payout_status: {} });
  }
  // Bounded work per run. Each successful batch is committed independently.
  for (let i = 0; payout && i < 10; i++) {
    await send({ process_payouts: {} });
    payout = await query({ get_payout_status: {} });
  }
}
// Harvest and conversion are independent transactions. A failed Eris
// conversion never rolls back a successful staking reward collection.
async function harvest() {
  await send({ harvest_rewards: {} });
}
async function convert() {
  const status = await query({ get_draw_status: {} });
  const now = Date.parse((await client.getBlock()).header.time) / 1000;
  if (status.pending_draw || now >= Number(status.next_draw_at)) return;
  const reserve = await query({ get_reward_reserve: {} });
  if (BigInt(reserve) === 0n) return;
  // No token, recipient, fee, or amount supplied by the keeper.
  await send({ convert_rewards: {} });
}
async function unstake() {
  const config = await query({ get_config: {} });
  if (BigInt(config.pending_unstake_uluna) === 0n) return;
  const now = Date.parse((await client.getBlock()).header.time) / 1000;
  const raw = await client.queryContractRaw(CONTRACT_ADDRESS, Buffer.from('last_unstake_batch_at_v2'));
  if (raw && now < Number(JSON.parse(Buffer.from(raw).toString())) + 259200) return;
  // Contract enforces eligibility, batch spacing and maximum batch size.
  // If nothing is eligible, this call may be a paid no-op.
  await send({ process_due_unstakes: { limit: 50 } });
}
async function syncDonations() {
  const status = await query({ get_draw_status: {} });
  const now = Date.parse((await client.getBlock()).header.time) / 1000;
  if (status.pending_draw || now >= Number(status.next_draw_at)) return;
  const balance = await query({jackpot_balance:{}});
  if (balance.token !== 'terra1ecgazyd0waaj3g7l9cmy5gulhxkps2gmxu9ghducvuypjq68mq2s5lvsct' || balance.protocol_fee_bps !== 1000 || balance.protocol_fee_recipient !== 'terra1crqergz7hcqmtf7fltz07q73th9skzmdq3rs9y') throw new Error('Contract identity mismatch');
  if (BigInt(balance.unallocated_amp_luna) === 0n) return;
  await send({sync_donations:{}});
}
let failed = false;
try {
  for (const task of (mode === 'draw' ? [draw] : [unstake, draw, harvest, convert, syncDonations])) {
    try { await task(); } catch (error) {
      console.error(task.name, 'failed; retry next run');
      failed = true;
    }
  }
} finally { client.disconnect(); }
if (failed) process.exitCode = 1;
