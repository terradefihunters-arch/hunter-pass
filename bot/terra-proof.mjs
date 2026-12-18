// Builds untrusted RPC payloads. No account, seed or signing logic here.
import {assert,uint} from "./keeper-core.mjs";

const PHOENIX="phoenix-1";
const defaults=["https://terra-rpc.polkachu.com","https://terra-rpc.publicnode.com"];
const sec=h=>{const t=Date.parse(h?.time);assert(Number.isFinite(t),"Invalid header time");return Math.floor(t/1000)};
const isoHeight=h=>uint(h?.height);

export function terraRpc(endpoints=defaults) {
 const hosts=[...new Set(endpoints)].map(x=>new URL(x));
 assert(hosts.length&&hosts.every(u=>u.protocol==="https:"&&!u.username&&!u.password),"Expected HTTPS Terra RPC endpoints");
 return async path=>{
   for(const host of hosts)try {
     const r=await fetch(new URL(path,host),{signal:AbortSignal.timeout(6000)});
     if(!r.ok)continue;
     const body=await r.json();
     if(body.result)return body.result;
   }catch{/* another endpoint may provide the identical signed blocks */}
   throw Error("No Terra RPC returned "+path);
 };
}
export function makeTerraProofReader(rpc) {
 const heightQuery=(path,h)=>path+"?height="+uint(h);
 async function header(h) {
   const {block}=await rpc(heightQuery("/block",h)), x=block?.header;
   assert(x?.chain_id===PHOENIX&&isoHeight(x)===h,"RPC returned wrong Terra header");
   return x;
 }
 async function validatorSet(h){
   const vals=[];
   let total;
   for(let page=1;page<=2;page++){
     const r=await rpc(heightQuery("/validators",h)+"&per_page=100&page="+page);
     const size=uint(r.total);
     assert(uint(r.block_height)===h&&size>0&&size<=150,"Unexpected validator set");
     assert((total??size)===size&&Array.isArray(r.validators)&&r.validators.length===uint(r.count),"Inconsistent validator pagination");
     total=size; vals.push(...r.validators);
     if(vals.length===total)break;
   }
   assert(vals.length===total,"Incomplete validator set");
   return {validators:vals,proposer:null,total_voting_power:vals.reduce((a,v)=>a+BigInt(v.voting_power),0n).toString()};
 }
 async function tip(){
   const r=await rpc("/status");
   assert(r.node_info?.network===PHOENIX&&!r.sync_info?.catching_up,"RPC is not synced to Phoenix-1");
   return uint(r.sync_info.latest_block_height);
 }
 async function proof(trusted,target){
   const from=isoHeight(trusted);
   assert(trusted.chain_id===PHOENIX&&target>from,"Invalid checkpoint/target");
   const [c,validators,trusted_next_validators]=await Promise.all([
     rpc(heightQuery("/commit",target)),validatorSet(target),validatorSet(from+1),
   ]);
   assert(c.canonical===true&&c.signed_header?.header?.chain_id===PHOENIX&&isoHeight(c.signed_header.header)===target,"Not a finalized Terra commit");
   return {signed_header:c.signed_header,validators,trusted_next_validators};
 }
 async function draw(trusted,cutoff){
   const top=(await tip())-1;
   let lo=isoHeight(trusted), hi=top;
   assert(sec(trusted)<cutoff&&hi>lo,"Checkpoint must precede draw cutoff");
   if(sec(await header(hi))<cutoff)return null;
   while(hi-lo>1){
     const mid=lo+Math.floor((hi-lo)/2);
     if(sec(await header(mid))<cutoff)lo=mid; else hi=mid;
   }
   const target=hi+2;
   if(target>top)return null;
   const [p,...predecessors]=await Promise.all([proof(trusted,target),header(lo),header(hi),header(hi+1)]);
   return {submit_draw_headers:{proof:p,predecessors}};
 }
 async function advance(trusted,cutoff){
   const target=(await tip())-1;
   if(target<=isoHeight(trusted)||sec(await header(target))>=cutoff)return null;
   return {advance_terra_header:{proof:await proof(trusted,target)}};
 }
 return {draw,advance};
}
