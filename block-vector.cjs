const assert=require("node:assert/strict");
const {createHash}=require("node:crypto");
const {prove}=require("./vdf-worker.js");
(async()=>{
 const seed=Buffer.from("f400aab1f4bdc1e7c741204d5d4b786b23038c770da160b38cd8ccdb2a733d1e","hex").toString("base64");
 const fixture={week:1,seed,steps:65536,anchor:{blocks:Array.from({length:3},(_,i)=>({hash:Buffer.alloc(32,77+i).toString('base64')}))}};
 await assert.rejects(prove(fixture));
 const p=await prove(fixture,()=>{},true);
 assert.equal(p.proof.length,16);
 const digest=createHash("sha256").update(Buffer.from(p.output,"base64")).digest("hex");
 assert.equal(digest,"0bf5fe0f39f9804ecbdb4825384cdb1eba898008a2dc5153cd49bce67e97a2a5");
 const drawSeed=createHash("sha256").update("HunterPass/experimental-vdf/output/v1").update(Buffer.from(seed,"base64")).update(Buffer.from(p.output,"base64")).digest("hex");
 assert.equal(drawSeed,"4f5066c7da7d6896ef90412231060ce4be713b627247d3db0a231056ed9c00e1");
 console.log("Browser worker matches Rust test VDF digest",digest);
})();
