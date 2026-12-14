import test from "node:test";
import assert from "node:assert/strict";
import {runKeeper,LONG_STEPS} from "./keeper-core.mjs";
const c={week:1,seed:Buffer.alloc(32,7).toString("base64"),steps:LONG_STEPS,revealed:1};
const v=Buffer.alloc(256,8).toString("base64"),proof={output:v,proof:Array(32).fill(v)};
function fixture({now=1000,revealed=1,pending=false,payout=null}={}){
 let d={now,state:{week:1,commit_end:0,reveal_end:900,pending},challenge:pending?c:null,payout};
 const calls=[];
 const advance=()=>{d.state={...d.state,week:2,pending:false};d.challenge=null;d.payout=null};
 return {calls,get d(){return d},advance,read:async()=>structuredClone(d),prove:async()=>{calls.push("prove");return proof},
 send:async(msg,week)=>{assert.equal(week,d.state.week);const k=Object.keys(msg)[0];calls.push(k);
 if(k==="start_draw"){if(!revealed)advance();else{d.state.pending=true;d.challenge=c}}
 if(k==="resolve_draw")d.payout={week:1,processed:0};
 if(k==="process_payouts")advance();
 }};
}
test("does not start before reveal end",async()=>{const f=fixture({now:899});assert.equal(await runKeeper(f),"waiting for reveal deadline");assert.deepEqual(f.calls,[])});
test("one reveal: fixed proof, payout, no next week execution",async()=>{const f=fixture();assert.equal(await runKeeper(f),"draw settled");assert.deepEqual(f.calls,["start_draw","prove","resolve_draw","process_payouts"])});
test("no reveals: rolls over without proof",async()=>{const f=fixture({revealed:0});assert.match(await runKeeper(f),/week advanced/);assert.deepEqual(f.calls,["start_draw"])});
test("restart after start",async()=>{const f=fixture({pending:true});await runKeeper(f);assert.deepEqual(f.calls,["prove","resolve_draw","process_payouts"])});
test("restart after proof",async()=>{const f=fixture({pending:true,payout:{week:1}});await runKeeper(f);assert.deepEqual(f.calls,["process_payouts"])});
test("someone else completes while computing",async()=>{const f=fixture({pending:true});f.prove=async()=>{f.advance();return proof};assert.equal(await runKeeper(f),"already settled");assert.deepEqual(f.calls,[])});
test("bad proof never submitted",async()=>{const f=fixture({pending:true});f.prove=async()=>({output:"bad",proof:[]});await assert.rejects(runKeeper(f));assert.deepEqual(f.calls,[])});
test("daily maintenance before cutoff",async()=>{const f=fixture({now:-1});await runKeeper({...f,mode:"daily"});assert.deepEqual(f.calls,["process_due_unstakes","harvest_rewards","convert_rewards"])});
