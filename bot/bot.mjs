// Hunter Pass automated keeper. Use a separate low-balance gas wallet, NEVER the admin wallet.
// No private contribution, validator change, withdrawal or arbitrary execution.
import {execFile} from "node:child_process";
import {promisify} from "node:util";
import {fileURLToPath} from "node:url";
import {runKeeper,assert,uint,validateProof} from "./keeper-core.mjs";
import {makeTerraProofReader,terraRpc} from "./terra-proof.mjs";
const exec=promisify(execFile);
const cfg=process.env;
const mode=cfg.KEEPER_MODE||"draw";
if(cfg.HUNTER_PASS_LIVE!=="true"){
 console.log("Keeper development mode: no wallet loaded or transactions signed.");
 process.exit(0);
}
const {RPC_URL,CONTRACT_ADDRESS,BOT_MNEMONIC,BOT_ADDRESS,CODE_ID,CODE_CHECKSUM,GAS_PRICE,MAX_TX_FEE_ULUNA,MAX_RUN_FEE_ULUNA}=cfg;
assert([RPC_URL,CONTRACT_ADDRESS,BOT_MNEMONIC,BOT_ADDRESS,CODE_ID,CODE_CHECKSUM,GAS_PRICE,MAX_TX_FEE_ULUNA,MAX_RUN_FEE_ULUNA].every(Boolean),"Missing reviewed keeper configuration");
assert(new URL(RPC_URL).protocol==="https:"&&/^terra1[qpzry9x8gf2tvdw0s3jn54khce6mua7l]{58}$/.test(CONTRACT_ADDRESS)&&/^terra1[qpzry9x8gf2tvdw0s3jn54khce6mua7l]{38}$/.test(BOT_ADDRESS),"Invalid configuration");
assert(/^[a-f0-9]{64}$/.test(CODE_CHECKSUM)&&/^\d+(\.\d+)?uluna$/.test(GAS_PRICE),"Invalid checksum or gas price");
assert(uint(CODE_ID)>0&&uint(MAX_TX_FEE_ULUNA)>0&&uint(MAX_RUN_FEE_ULUNA)>=uint(MAX_TX_FEE_ULUNA),"Invalid fee limits");
const {DirectSecp256k1HdWallet}=await import("@cosmjs/proto-signing");
const {SigningCosmWasmClient}=await import("@cosmjs/cosmwasm-stargate");
const {GasPrice,calculateFee}=await import("@cosmjs/stargate");
const {stringToPath}=await import("@cosmjs/crypto");
const wallet=await DirectSecp256k1HdWallet.fromMnemonic(BOT_MNEMONIC,{prefix:"terra",hdPaths:[stringToPath("m/44'/330'/0'/0/0")]});
const [account]=await wallet.getAccounts();assert(account.address===BOT_ADDRESS,"Wrong gas wallet");
const gasPrice=GasPrice.fromString(GAS_PRICE);
const client=await SigningCosmWasmClient.connectWithSigner(RPC_URL,wallet,{gasPrice});
const query=m=>client.queryContractSmart(CONTRACT_ADDRESS,m);
let spent=0n;
const reader=makeTerraProofReader(terraRpc(cfg.PROOF_RPC_URLS?.split(",").map(s=>s.trim()).filter(Boolean)));
const allowed=new Set(["advance_terra_header","submit_draw_headers","resolve_draw","process_payouts","process_due_unstakes","harvest_rewards","convert_rewards"]);
async function verify(){
 assert(await client.getChainId()==="phoenix-1","Wrong network");
 const ci=await client.getContract(CONTRACT_ADDRESS),code=await client.getCodeDetails(ci.codeId),config=await query({get_config:{}});
 assert(ci.codeId===uint(CODE_ID)&&String(code.checksum).toLowerCase()===CODE_CHECKSUM&&!ci.admin,"Deployment identity or immutable policy mismatch");
 assert(config.admin!==account.address,"Never use the validator-manager wallet as keeper");
}
async function read(){
 const [state,challenge,payout,block]=await Promise.all([query({get_randomness_status:{}}),query({get_vdf_challenge:{}}),query({get_payout_status:{}}),client.getBlock()]);
 const now=Math.floor(Date.parse(block.header.time)/1000);
 assert(Number.isSafeInteger(now)&&uint(state.scheduled_at)-uint(state.cutoff)===7200,"Invalid schedule");
 return {state,challenge,payout,now};
}
async function send(msg,week){
 const keys=Object.keys(msg);assert(keys.length===1&&allowed.has(keys[0]),"Operation is not allowlisted");
 await verify();const d=await read();
 assert(uint(d.state.week)===week,"Week changed");
 if(keys[0]==="submit_draw_headers")assert(!d.state.pending&&d.now>=uint(d.state.cutoff),"Draw is not open for headers");
 if(keys[0]==="convert_rewards")assert(!d.state.pending&&d.now<uint(d.state.cutoff),"Conversion cutoff passed");
 if(keys[0]==="resolve_draw")assert(d.challenge&&!d.payout&&uint(d.challenge.week)===week&&d.now>=uint(d.state.scheduled_at),"No matching challenge open for settlement");
 if(keys[0]==="process_payouts")assert(d.payout&&uint(d.payout.week)===week,"No matching payout");
 const encoded={typeUrl:"/cosmwasm.wasm.v1.MsgExecuteContract",value:{sender:account.address,contract:CONTRACT_ADDRESS,msg:Buffer.from(JSON.stringify(msg)),funds:[]}};
 const estimated=await client.simulate(account.address,[encoded],"");
 assert(Number.isSafeInteger(estimated)&&estimated>0,"Invalid gas simulation");
 const gas=Math.ceil(estimated*1.35);assert(Number.isSafeInteger(gas),"Gas overflow");
 const fee=calculateFee(gas,gasPrice);assert(fee.amount.length===1&&fee.amount[0].denom==="uluna","Unexpected fee denom");
 const cost=BigInt(fee.amount[0].amount);
 assert(cost<=BigInt(MAX_TX_FEE_ULUNA)&&spent+cost<=BigInt(MAX_RUN_FEE_ULUNA),"Fee budget exceeded; review settings");
 spent+=cost;
 const tx=await client.execute(account.address,CONTRACT_ADDRESS,msg,fee,undefined,[]);
 console.log(keys[0],"week",week,"tx",tx.transactionHash);
}
async function prove(c){
 const path=fileURLToPath(new URL("../manual/hunter_vdf",import.meta.url));
 const {stdout}=await exec(path,[Buffer.from(c.seed,"base64").toString("hex"),String(c.steps)],{timeout:5*60*60*1000,maxBuffer:128*1024,env:{PATH:"/usr/bin:/bin"}});
 const lines=stdout.trim().split(/\r?\n/);
 assert(lines.length===33&&lines.every(v=>/^[0-9a-f]{512}$/.test(v)),"Invalid native proof");
 const [output,...proof]=lines.map(v=>Buffer.from(v,"hex").toString("base64"));
 return validateProof({output,proof});
}
async function anchorOrRefresh(){
 const d=await read(), checkpoint=await query({get_trusted_terra_header:{}});
 assert(checkpoint,"No initial Terra checkpoint");
 if(d.now>=uint(d.state.cutoff)&&!d.state.pending&&!d.challenge){
   const m=await reader.draw(checkpoint,uint(d.state.cutoff));
   if(m)await send(m,uint(d.state.week));
 }else if(mode==="daily"&&d.now<uint(d.state.cutoff)){
   const m=await reader.advance(checkpoint,uint(d.state.cutoff));
   if(m)await send(m,uint(d.state.week));
 }
}
try{await verify();await anchorOrRefresh();console.log(await runKeeper({read,send,prove,mode,log:console.log}));}
catch(e){console.error("Keeper stopped:",String(e?.message||e).slice(0,300));process.exitCode=1;}
finally{client.disconnect();}
