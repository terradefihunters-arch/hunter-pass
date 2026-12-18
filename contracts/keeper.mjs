// Hunter Pass automated keeper. Use a separate low-balance gas wallet, NEVER the admin wallet.
// No private contribution, validator change, withdrawal or arbitrary execution.
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { fileURLToPath } from "node:url";
import { setTimeout as wait } from "node:timers/promises";
import { pathToFileURL } from "node:url";
export const LONG_STEPS = 4294967296;
export function assert(ok, msg) {
  if (!ok) throw Error(msg);
}
export function uint(x) {
  assert(
    (typeof x === "string" && /^\d+$/.test(x)) ||
      (typeof x === "number" && Number.isSafeInteger(x) && x >= 0),
    "Invalid unsigned integer",
  );
  const n = Number(x);
  assert(Number.isSafeInteger(n) && n >= 0, "Unsafe integer");
  return n;
}
export function checkChallenge(c, cutoff) {
  assert(
    c &&
      uint(c.anchor?.scheduled_at) === cutoff + 7200 &&
      uint(c.steps) === LONG_STEPS &&
      Array.isArray(c.anchor?.blocks) &&
      c.anchor.blocks.length === 3 &&
      c.anchor.blocks.every((b) => typeof b.hash === "string" && Buffer.from(b.hash, "base64").length === 32),
    "Invalid fixed challenge",
  );
  const b = Buffer.from(c.seed || "", "base64");
  assert(b.length === 32 && b.toString("base64") === c.seed, "Invalid seed");
  return c;
}
export function validateProof(p) {
  assert(
    p && typeof p.output === "string" && Array.isArray(p.proof) && p.proof.length === 32,
    "Invalid proof structure",
  );
  for (const x of [p.output, ...p.proof]) {
    assert(typeof x === "string", "Invalid proof element");
    const b = Buffer.from(x, "base64");
    assert(b.length === 256 && b.toString("base64") === x, "Invalid proof element");
  }
  return p;
}
const PHOENIX = "phoenix-1";
const defaults = ["https://terra-rpc.polkachu.com", "https://terra-rpc.publicnode.com"];
const sec = (h) => {
  const t = Date.parse(h?.time);
  assert(Number.isFinite(t), "Invalid header time");
  return Math.floor(t / 1000);
};
const isoHeight = (h) => uint(h?.height);

export function terraRpc(endpoints = defaults) {
  const hosts = [...new Set(endpoints)].map((x) => new URL(x));
  assert(
    hosts.length && hosts.every((u) => u.protocol === "https:" && !u.username && !u.password),
    "Expected HTTPS Terra RPC endpoints",
  );
  return async (path) => {
    for (const host of hosts)
      try {
        const r = await fetch(new URL(path, host), { signal: AbortSignal.timeout(6000) });
        if (!r.ok) continue;
        const body = await r.json();
        if (body.result) return body.result;
      } catch {
        /* another endpoint may provide the identical signed blocks */
      }
    throw Error("No Terra RPC returned " + path);
  };
}
export function makeTerraProofReader(rpc) {
  const heightQuery = (path, h) => path + "?height=" + uint(h);
  async function header(h) {
    const { block } = await rpc(heightQuery("/block", h)),
      x = block?.header;
    assert(x?.chain_id === PHOENIX && isoHeight(x) === h, "RPC returned wrong Terra header");
    return x;
  }
  async function validatorSet(h) {
    const vals = [];
    let total;
    for (let page = 1; page <= 2; page++) {
      const r = await rpc(heightQuery("/validators", h) + "&per_page=100&page=" + page);
      const size = uint(r.total);
      assert(uint(r.block_height) === h && size > 0 && size <= 150, "Unexpected validator set");
      assert(
        (total ?? size) === size && Array.isArray(r.validators) && r.validators.length === uint(r.count),
        "Inconsistent validator pagination",
      );
      total = size;
      vals.push(...r.validators);
      if (vals.length === total) break;
    }
    assert(vals.length === total, "Incomplete validator set");
    return {
      validators: vals,
      proposer: null,
      total_voting_power: vals.reduce((a, v) => a + BigInt(v.voting_power), 0n).toString(),
    };
  }
  async function tip() {
    const r = await rpc("/status");
    assert(r.node_info?.network === PHOENIX && !r.sync_info?.catching_up, "RPC is not synced to Phoenix-1");
    return uint(r.sync_info.latest_block_height);
  }
  async function proof(trusted, target) {
    const from = isoHeight(trusted);
    assert(trusted.chain_id === PHOENIX && target > from, "Invalid checkpoint/target");
    const [c, validators, trusted_next_validators] = await Promise.all([
      rpc(heightQuery("/commit", target)),
      validatorSet(target),
      validatorSet(from + 1),
    ]);
    assert(
      c.canonical === true &&
        c.signed_header?.header?.chain_id === PHOENIX &&
        isoHeight(c.signed_header.header) === target,
      "Not a finalized Terra commit",
    );
    return { signed_header: c.signed_header, validators, trusted_next_validators };
  }
  async function draw(trusted, cutoff) {
    const top = (await tip()) - 1;
    let lo = isoHeight(trusted),
      hi = top;
    assert(sec(trusted) < cutoff && hi > lo, "Checkpoint must precede draw cutoff");
    if (sec(await header(hi)) < cutoff) return null;
    while (hi - lo > 1) {
      const mid = lo + Math.floor((hi - lo) / 2);
      if (sec(await header(mid)) < cutoff) lo = mid;
      else hi = mid;
    }
    const target = hi + 2;
    if (target > top) return null;
    const [p, ...predecessors] = await Promise.all([
      proof(trusted, target),
      header(lo),
      header(hi),
      header(hi + 1),
    ]);
    return { anchor: { proof: p, predecessors } };
  }
  async function advance(trusted, cutoff) {
    const target = (await tip()) - 1;
    if (target <= isoHeight(trusted) || sec(await header(target)) >= cutoff) return null;
    return { advance_header: { proof: await proof(trusted, target) } };
  }
  return { draw, advance };
}

const allowed = new Set(["advance_header", "anchor", "settle", "harvest", "convert", "unbond"]);
export async function runKeeper({ read, send, query, reader, prove, mode, sleep = wait }) {
  assert(["daily", "draw"].includes(mode), "Unknown mode");
  let { state, challenge, now } = await read();
  const week = uint(state.week),
    cutoff = uint(state.cutoff);
  const checkpoint = await query({ checkpoint: {} });
  const age = now - sec(checkpoint);
  if (age >= 7 * 86400) console.warn("Checkpoint age in days", age / 86400);
  const errors = [];
  async function attempt(name, operation) {
    try {
      await operation();
    } catch (e) {
      errors.push(name);
      console.error(name, "failed", String(e.message).slice(0, 180));
    }
  }
  if (mode === "daily") {
    await attempt("unbond", async () => {
      if (state.last_batch != null && now < uint(state.last_batch) + 3 * 86400) return;
      for (let id = 1; id <= uint(state.last_id); id++) {
        const x = await query({ exit: { id } });
        if (x && x.due == null && now >= uint(x.queued) + 4 * 86400) {
          await send({ unbond: {} }, week);
          break;
        }
      }
    });
    if (!challenge && now < cutoff) {
      if (age >= 72000)
        await attempt("advance_header", async () => {
          const m = await reader.advance(checkpoint, cutoff);
          if (m) await send(m, week);
        });
      await attempt("harvest", async () => {
        try {
          await send({ harvest: {} }, week);
        } catch (e) {
          if (!String(e.message).includes("No delegation")) throw e;
        }
      });
      await attempt("convert", async () => {
        if (BigInt((await read()).state.rewards) > 0n) await send({ convert: {} }, week);
      });
    }
  }
  if (!challenge && now >= cutoff) {
    const m = await reader.draw(checkpoint, cutoff);
    assert(m, "Waiting for three finalized blocks");
    await send(m, week);
    const fresh = await read();
    if (uint(fresh.state.week) !== week) return "already settled";
    challenge = fresh.challenge;
    assert(challenge, "Anchor not visible yet");
  }
  if (challenge) {
    checkChallenge(challenge, cutoff);
    console.log("Computing VDF for week", week);
    const proof = validateProof(await prove(challenge));
    for (let i = 0; i <= 250; i++) {
      const d = await read();
      if (uint(d.state.week) !== week) return "already settled";
      assert(d.challenge?.seed === challenge.seed, "Challenge changed");
      if (d.now >= cutoff + 7200) {
        await send({ settle: proof }, week, challenge.seed);
        assert(uint((await read()).state.week) > week, "Settlement not confirmed");
        break;
      }
      assert(i < 250, "Chain clock stalled");
      await sleep(30000);
    }
  }
  assert(!errors.length, "Maintenance incomplete: " + errors.join(", "));
  return challenge ? "settled" : "waiting for cutoff";
}
const exec = promisify(execFile);
async function main() {
  const cfg = process.env;
  const mode = cfg.KEEPER_MODE || "draw";
  if (cfg.HUNTER_PASS_LIVE !== "true") {
    throw Error("Keeper not enabled");
  }
  const {
    RPC_URL,
    CONTRACT_ADDRESS,
    BOT_MNEMONIC,
    BOT_ADDRESS,
    CODE_ID,
    CODE_CHECKSUM,
    GAS_PRICE,
    MAX_TX_FEE_ULUNA,
    MAX_RUN_FEE_ULUNA,
  } = cfg;
  assert(
    [
      RPC_URL,
      CONTRACT_ADDRESS,
      BOT_MNEMONIC,
      BOT_ADDRESS,
      CODE_ID,
      CODE_CHECKSUM,
      GAS_PRICE,
      MAX_TX_FEE_ULUNA,
      MAX_RUN_FEE_ULUNA,
    ].every(Boolean),
    "Missing reviewed keeper configuration",
  );
  assert(
    new URL(RPC_URL).protocol === "https:" &&
      /^terra1[qpzry9x8gf2tvdw0s3jn54khce6mua7l]{58}$/.test(CONTRACT_ADDRESS) &&
      /^terra1[qpzry9x8gf2tvdw0s3jn54khce6mua7l]{38}$/.test(BOT_ADDRESS),
    "Invalid configuration",
  );
  assert(
    /^[a-f0-9]{64}$/.test(CODE_CHECKSUM) && /^\d+(\.\d+)?uluna$/.test(GAS_PRICE),
    "Invalid checksum or gas price",
  );
  assert(
    uint(CODE_ID) > 0 && uint(MAX_TX_FEE_ULUNA) > 0 && uint(MAX_RUN_FEE_ULUNA) >= uint(MAX_TX_FEE_ULUNA),
    "Invalid fee limits",
  );
  const { DirectSecp256k1HdWallet } = await import("@cosmjs/proto-signing");
  const { SigningCosmWasmClient } = await import("@cosmjs/cosmwasm-stargate");
  const { GasPrice, calculateFee } = await import("@cosmjs/stargate");
  const { stringToPath } = await import("@cosmjs/crypto");
  delete process.env.BOT_MNEMONIC;
  const wallet = await DirectSecp256k1HdWallet.fromMnemonic(BOT_MNEMONIC, {
    prefix: "terra",
    hdPaths: [stringToPath("m/44'/330'/0'/0/0")],
  });
  const [account] = await wallet.getAccounts();
  assert(account.address === BOT_ADDRESS, "Wrong gas wallet");
  const gasPrice = GasPrice.fromString(GAS_PRICE);
  const client = await SigningCosmWasmClient.connectWithSigner(RPC_URL, wallet, { gasPrice });
  const query = (m) => client.queryContractSmart(CONTRACT_ADDRESS, m);
  let spent = 0n;
  const reader = makeTerraProofReader(
    terraRpc(
      (cfg.PROOF_RPC_URLS || RPC_URL)
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean),
    ),
  );
  async function verify() {
    assert((await client.getChainId()) === "phoenix-1", "Wrong network");
    const ci = await client.getContract(CONTRACT_ADDRESS),
      code = await client.getCodeDetails(ci.codeId),
      config = await query({ config: {} });
    assert(
      ci.codeId === uint(CODE_ID) && String(code.checksum).toLowerCase() === CODE_CHECKSUM && !ci.admin,
      "Deployment identity or immutable policy mismatch",
    );
    assert(
      config.admin !== account.address && config.fee_wallet !== account.address,
      "Never use the validator-manager wallet as keeper",
    );
  }

  async function read() {
    const [[state, challenge], block] = await Promise.all([query({ status: {} }), client.getBlock()]);
    const now = sec(block.header);
    assert(uint(state.week) > 0 && uint(state.cutoff) > 0, "Invalid state");
    return { state, challenge, now };
  }
  async function send(msg, week, seed) {
    const keys = Object.keys(msg);
    assert(keys.length === 1 && allowed.has(keys[0]), "Forbidden operation");
    await verify();
    const d = await read();
    assert(uint(d.state.week) === week, "Week changed");
    const cutoff = uint(d.state.cutoff);
    if (keys[0] === "anchor") assert(!d.challenge && d.now >= cutoff, "Anchor not due");
    if (["harvest", "convert", "advance_header"].includes(keys[0]))
      assert(!d.challenge && d.now < cutoff, "Cutoff passed");
    if (keys[0] === "settle")
      assert(seed && d.challenge?.seed === seed && d.now >= cutoff + 7200, "Settlement not due");
    const encoded = {
      typeUrl: "/cosmwasm.wasm.v1.MsgExecuteContract",
      value: {
        sender: account.address,
        contract: CONTRACT_ADDRESS,
        msg: Buffer.from(JSON.stringify(msg)),
        funds: [],
      },
    };
    const estimated = await client.simulate(account.address, [encoded], "");
    assert(Number.isSafeInteger(estimated) && estimated > 0, "Invalid gas simulation");
    const gas = Math.ceil(estimated * 1.35);
    assert(Number.isSafeInteger(gas), "Gas overflow");
    const fee = calculateFee(gas, gasPrice);
    assert(fee.amount.length === 1 && fee.amount[0].denom === "uluna", "Unexpected fee denom");
    const cost = BigInt(fee.amount[0].amount);
    assert(
      cost <= BigInt(MAX_TX_FEE_ULUNA) && spent + cost <= BigInt(MAX_RUN_FEE_ULUNA),
      "Fee budget exceeded; review settings",
    );
    spent += cost;
    const tx = await client.execute(account.address, CONTRACT_ADDRESS, msg, fee, undefined, []);
    console.log(keys[0], "week", week, "tx", tx.transactionHash);
  }
  async function prove(c) {
    const path = fileURLToPath(new URL("./hunter_vdf", import.meta.url));
    const { stdout } = await exec(path, [Buffer.from(c.seed, "base64").toString("hex"), String(c.steps)], {
      timeout: 5 * 60 * 60 * 1000,
      maxBuffer: 128 * 1024,
      env: { PATH: "/usr/bin:/bin" },
    });
    const lines = stdout.trim().split(/\r?\n/);
    assert(lines.length === 33 && lines.every((v) => /^[0-9a-f]{512}$/.test(v)), "Invalid native proof");
    const [output, ...proof] = lines.map((v) => Buffer.from(v, "hex").toString("base64"));
    return validateProof({ output, proof });
  }

  try {
    await verify();
    console.log(await runKeeper({ read, send, query, reader, prove, mode }));
  } finally {
    client.disconnect();
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch((e) => {
    console.error("Keeper stopped:", String(e.message).slice(0, 220));
    process.exitCode = 1;
  });
}
