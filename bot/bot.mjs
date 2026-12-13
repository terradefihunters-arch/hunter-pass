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
// The keeper cannot select a round or recipients. It only relays the
// signature for the exact on-chain round, and triggers bounded payouts.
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
    const round = Number(status.pending_draw.target_round);
    if (!Number.isSafeInteger(round) || round < 1) throw new Error('Invalid fixed round');
    if (now < 1692803367 + (round - 1) * 3) return;
    const response = await fetch('https://api.drand.sh/v2/beacons/quicknet/rounds/' + round, {
      signal: AbortSignal.timeout(15000)
    });
    if (!response.ok) throw new Error('Drand round unavailable');
    const proof = await response.json();
    if (Number(proof.round) !== round || !/^[0-9a-fA-F]{96}$/.test(proof.signature)) {
      throw new Error('Invalid Quicknet response');
    }
    await send({ resolve_draw: { signature: Buffer.from(proof.signature, 'hex').toString('base64') } });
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
  const vault = await query({ get_jackpot_vault: {} });
  if (!vault) return;
  await send({ harvest_rewards: {} });
}
async function convert() {
  const status = await query({ get_draw_status: {} });
  const now = Date.parse((await client.getBlock()).header.time) / 1000;
  if (status.pending_draw || now >= Number(status.next_draw_at)) return;
  const vault = await query({ get_jackpot_vault: {} });
  if (!vault) return;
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
  const vault = await query({ get_jackpot_vault: {} });
  if (!vault) return;
  const vc = await client.queryContractSmart(vault, {config:{}});
  if (vc.principal_contract !== CONTRACT_ADDRESS || vc.amp_luna_token !== 'terra1ecgazyd0waaj3g7l9cmy5gulhxkps2gmxu9ghducvuypjq68mq2s5lvsct' || vc.protocol_fee_bps !== 1000 || vc.protocol_fee_recipient !== 'terra1crqergz7hcqmtf7fltz07q73th9skzmdq3rs9y') throw new Error('Vault identity mismatch');
  const balance = await client.queryContractSmart(vault,{jackpot_balance:{}});
  if (BigInt(balance.unallocated_amp_luna) === 0n) return;
  const result = await client.execute(account.address,vault,{sync_donations:{}},'auto');
  console.log('sync_donations',result.transactionHash);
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
