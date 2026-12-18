// Permissionless keeper orchestration. No wallet imports, entropy choices or admin operations.
export const LONG_STEPS=4294967296;
export function assert(ok,msg){if(!ok)throw Error(msg)}
export function uint(x){assert((typeof x==="string"&&/^\d+$/.test(x))||(typeof x==="number"&&Number.isSafeInteger(x)&&x>=0),"Invalid unsigned integer");const n=Number(x);assert(Number.isSafeInteger(n)&&n>=0,"Unsafe integer");return n}
export function checkChallenge(c,week){
 assert(c&&uint(c.week)===week&&uint(c.steps)===LONG_STEPS&&Array.isArray(c.anchor?.blocks)&&c.anchor.blocks.length===3&&c.anchor.blocks.every(b=>typeof b.hash==="string"&&Buffer.from(b.hash,"base64").length===32),"Invalid fixed challenge");
 const b=Buffer.from(c.seed||"","base64");assert(b.length===32&&b.toString("base64")===c.seed,"Invalid seed");
 return c;
}
export function validateProof(p){assert(p&&typeof p.output==="string"&&Array.isArray(p.proof)&&p.proof.length===32,"Invalid proof structure");for(const x of [p.output,...p.proof]){assert(typeof x==="string","Invalid proof element");const b=Buffer.from(x,"base64");assert(b.length===256&&b.toString("base64")===x,"Invalid proof element")}return p}
export async function runKeeper({read,send,prove,mode="draw",log=()=>{}}){
 assert(["draw","daily"].includes(mode),"Invalid mode");
 const initial=await read(),week=uint(initial.state.week);
 let d=initial;
 if(mode==="daily"){
   await send({process_due_unstakes:{limit:50}},week);d=await read();
   if(uint(d.state.week)!==week)return "week advanced";
   if(!d.state.pending&&d.now<uint(d.state.cutoff)){
     await send({harvest_rewards:{}},week);d=await read();
     if(uint(d.state.week)!==week)return "week advanced";
     if(!d.state.pending&&d.now<uint(d.state.cutoff))await send({convert_rewards:{}},week);
     d=await read();
   }
 }
 if(uint(d.state.week)!==week)return "week advanced";
 if(!d.payout&&!d.challenge){
   if(d.state.pending)throw Error("Inconsistent pending state");
   return "waiting for chain anchor";
 }
 if(!d.payout){
   if(d.now<uint(d.state.scheduled_at))return "waiting for settlement time";
   const c=checkChallenge(d.challenge,week);
   log("Computing fixed VDF challenge for week "+week);
   const p=validateProof(await prove(c));
   d=await read();
   if(uint(d.state.week)!==week)return "already settled";
   if(!d.payout){
     const fresh=checkChallenge(d.challenge,week);
     assert(fresh.seed===c.seed&&fresh.steps===c.steps,"Challenge changed; refusing proof");
     await send({resolve_draw:{output:p.output,proof:p.proof}},week);d=await read();
   }
 }
 for(let i=0;i<20&&uint(d.state.week)===week&&d.payout;i++){
   assert(uint(d.payout.week)===week,"Payout week mismatch");
   await send({process_payouts:{}},week);d=await read();
 }
 if(uint(d.state.week)===week&&d.payout)return "payout batches remain; next run can resume";
 if(uint(d.state.week)===week&&d.state.pending)throw Error("Draw still pending");
 return "draw settled";
}
