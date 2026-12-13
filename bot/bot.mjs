import { DirectSecp256k1HdWallet } from '@cosmjs/proto-signing';
import { SigningCosmWasmClient } from '@cosmjs/cosmwasm-stargate';
import { GasPrice } from '@cosmjs/stargate';

const { RPC_URL, CONTRACT_ADDRESS, BOT_MNEMONIC, CHAIN_ID, GAS_PRICE } = process.env;
if (![RPC_URL, CONTRACT_ADDRESS, BOT_MNEMONIC, CHAIN_ID, GAS_PRICE].every(Boolean)) {
  throw new Error('Missing required environment settings');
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
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

async function draw() {
  for (let attempt = 0; attempt < 24; attempt++) {
  const status = await query({ get_draw_status: {} });
  const pending = status.pending_draw;
  if (pending) {
    const round = Number(pending.target_round);
    const response = await fetch('https://api.drand.sh/v2/beacons/quicknet/rounds/' + round, { signal: AbortSignal.timeout(15000) });
    if (response.status === 404) { await sleep(15000); continue; }
    if (!response.ok) throw new Error('Drand unavailable');
    const data = await response.json();
    if (data.round !== round || !/^[0-9a-f]{96}$/i.test(data.signature)) throw new Error('Invalid beacon response');
    await send({ resolve_draw: { signature: Buffer.from(data.signature, 'hex').toString('base64') } });
    return;
  } else {
    const config = await query({ get_config: {} });
    const now = Date.parse((await client.getBlock()).header.time) / 1000;
    if (config.active_nft_count > 0 && now >= status.next_draw_at) {
      await send({ start_draw: {} });
      await sleep(135000);
    } else return;
  }
  }
  throw new Error('Draw still pending; retry next run');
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
  for (const task of [unstake, draw]) {
    try { await task(); } catch (error) {
      console.error(task.name, 'failed; retry next run');
      failed = true;
    }
  }
} finally { client.disconnect(); }
if (failed) process.exitCode = 1;
