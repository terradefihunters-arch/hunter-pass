import test from "node:test";
import assert from "node:assert/strict";
import {runKeeper,LONG_STEPS} from "./keeper-core.mjs";
const blocks=Array.from({length:3},(_,i)=>({height:10+i,time:100+i,hash:Buffer.alloc(32,77+i).toString("base64")}));
const c={week:1,seed:Buffer.alloc(32,7).toString("base64"),steps:LONG_STEPS,anchor:{blocks}};
const v=Buffer.alloc(256,8).toString("base64"),proof={output:v,proof:Array(32).fill(v)};
function fixture({now=7300,pending=false,payout=null}={}){
 let d={now,state:{week:1,cutoff:100,scheduled_at:7300,pending},challenge:pending?c:null,payout};
 const calls=[];
 const advance=()=>{d.state={...d.state,week:2,pending:false};d.challenge=null;d.payout=null};
 return {calls,advance,read:async()=>structuredClone(d),prove:async()=>{calls.push("prove");return proof},
 send:async(msg,week)=>{assert.equal(week,d.state.week);const k=Object.keys(msg)[0];calls.push(k);
 if(k==="resolve_draw")d.payout={week:1,processed:0};
 if(k==="process_payouts")advance();
 }};
}
test("waits for the native three-block anchor without a transaction",async()=>{const f=fixture();assert.equal(await runKeeper(f),"waiting for chain anchor");assert.deepEqual(f.calls,[])});
test("does not settle early even when anchored",async()=>{const f=fixture({now:7299,pending:true});assert.equal(await runKeeper(f),"waiting for settlement time");assert.deepEqual(f.calls,[])});
test("proof and payout on the same week",async()=>{const f=fixture({pending:true});assert.equal(await runKeeper(f),"draw settled");assert.deepEqual(f.calls,["prove","resolve_draw","process_payouts"])});
test("resumes payout without a new proof",async()=>{const f=fixture({pending:true,payout:{week:1}});await runKeeper(f);assert.deepEqual(f.calls,["process_payouts"])});
test("stops when the week advances during computation",async()=>{const f=fixture({pending:true});f.prove=async()=>{f.advance();return proof};assert.equal(await runKeeper(f),"already settled");assert.deepEqual(f.calls,[])});
test("invalid proof format is not submitted",async()=>{const f=fixture({pending:true});f.prove=async()=>({output:"bad",proof:[]});await assert.rejects(runKeeper(f));assert.deepEqual(f.calls,[])});
test("daily maintenance before cutoff",async()=>{const f=fixture({now:99});await runKeeper({...f,mode:"daily"});assert.deepEqual(f.calls,["process_due_unstakes","harvest_rewards","convert_rewards"])});
