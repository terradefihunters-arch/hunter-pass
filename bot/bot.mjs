import { DirectSecp256k1HdWallet } from '@cosmjs/proto-signing';
import { SigningCosmWasmClient } from '@cosmjs/cosmwasm-stargate';
import { GasPrice } from '@cosmjs/stargate';

const { RPC_URL, CONTRACT_ADDRESS, BOT_MNEMONIC, CHAIN_ID, GAS_PRICE } = process.env;
if (![RPC_URL, CONTRACT_ADDRESS, BOT_MNEMONIC, CHAIN_ID, GAS_PRICE].every(Boolean)) {
  throw new Error('Missing required environment settings');
}
// This branch does not yet contain audited ampLUNA settlement.
if (CHAIN_ID === 'phoenix-1' || CHAIN_ID === 'columbus-5') {
  throw new Error('Development keeper: Terra mainnet transactions disabled');
}
const wallet = await DirectSecp256k1HdWallet.fromMnemonic(BOT_MNEMONIC, { prefix: 'terra' });
const [account] = await wallet.getAccounts();
const client = await SigningCosmWasmClient.connectWithSigner(RPC_URL, wallet, {
  gasPrice: GasPrice.fromString(GAS_PRICE)
});
if (await client.getChainId() !== CHAIN_ID) throw new Error('Wrong chain');
const query = msg => client.queryContractSmart(CONTRACT_ADDRESS, msg);
const send = async msg => {
  const result = await client.execute(account.address, CONTRACT_ADDRESS, msg, 'auto');
  console.log(Object.keys(msg)[0], result.transactionHash);
};
// Only empty scheduled weeks can be advanced by the development contract.
async function draw() {
  const status = await query({ get_draw_status: {} });
  if (status.pending_draw) throw new Error('Unresolved draw: audited settlement engine required');
  const now = Date.parse((await client.getBlock()).header.time) / 1000;
  if (!Number.isFinite(now)) throw new Error('Invalid chain block time');
  if (now < Number(status.next_draw_at)) return;
  const config = await query({ get_config: {} });
  if (Number(config.active_nft_count) !== 0) {
    throw new Error('6/53 ampLUNA settlement is not yet implemented; no payout attempted');
  }
  await send({ start_draw: {} });
}
// Harvest and conversion are independent transactions. A failed Eris
// conversion never rolls back a successful staking reward collection.
async function harvest() {
  if (CHAIN_ID !== 'pisco-1') return;
  const vault = await query({ get_jackpot_vault: {} });
  if (!vault) return;
  await send({ harvest_rewards: {} });
}
async function convert() {
  if (CHAIN_ID !== 'pisco-1') return;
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
let failed = false;
try {
  for (const task of [unstake, harvest, convert, draw]) {
    try { await task(); } catch (error) {
      console.error(task.name, 'failed; retry next run');
      failed = true;
    }
  }
} finally { client.disconnect(); }
if (failed) process.exitCode = 1;
