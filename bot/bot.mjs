import { createHash } from 'node:crypto';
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

// Experimental proof producer matching contracts/src/vdf.rs; NOT production-ready.
const VDF_N = 25195908475657893494027183240048398571429282126204032027777137836043662020707595556264018525880784406918290641249515082189298559149176184502808489120072844992687392807287776735971418347270261896375014971824691165077613379859095700097330459748808428401797429100642458691817195118746121515172654632282216869987549182422433637259085141865462043576798423387184774447920739934236584823824281198163815010674810451660377306056201619676256133844143603833904414952634432190114657544454178424020924616515723350778707749817125772467962926386356373289912154831438167899885040445364023527381951378636564391212010397122822120720357n;
const VDF_STEPS = 65536;
const width = 256;
const enc = x => Buffer.from(x.toString(16).padStart(width*2,'0'),'hex');
const int = b => BigInt('0x'+Buffer.from(b).toString('hex'));
const sha = b => createHash('sha256').update(b).digest();
function square(x,steps) { for(let i=0;i<steps;i++) x=x*x%VDF_N; return x; }
function modpow(x,e) { let r=1n; while(e>0n){if(e&1n)r=r*x%VDF_N;x=x*x%VDF_N;e>>=1n;} return r; }
function challenge(x,y,v,t) {
  const time=Buffer.alloc(8);time.writeBigUInt64BE(BigInt(t));
  return int(sha(Buffer.concat([Buffer.from('HunterPass/VDF/research/v1'),enc(VDF_N),time,enc(x),enc(y),enc(v)])).subarray(0,16));
}
function makeVdfProof(seed) {
  const b=Buffer.from(seed,'base64');
  if(b.length!==32)throw Error('Invalid VDF seed');
  let x=int(b);x=x*x%VDF_N;
  let y=square(x,VDF_STEPS), t=VDF_STEPS;
  const output=enc(y).toString('base64'),proof=[];
  while(t>1) {
    const v=square(x,t/2), r=challenge(x,y,v,t);
    proof.push(enc(v).toString('base64'));
    x=modpow(x,r)*v%VDF_N; y=modpow(v,r)*y%VDF_N; t/=2;
  }
  if(x*x%VDF_N!==y)throw Error('VDF transcript failed');
  return {output,proof};
}

// The experimental VDF seed is stored by StartDraw. The keeper submits a proof.
// Start block selection is not unbiased entropy: production remains disabled.
async function draw() {
  let status = await query({ get_draw_status: {} });
  const now = Date.parse((await client.getBlock()).header.time) / 1000;
  if (!Number.isFinite(now)) throw new Error('Invalid chain block time');
  if (!status.pending_draw && now >= Number(status.next_draw_at)) {
    await send({ start_draw: {} });
    status = await query({ get_draw_status: {} });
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
