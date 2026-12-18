import test from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {makeTerraProofReader} from "./terra-proof.mjs";
const f=JSON.parse(readFileSync(new URL("../contracts/testdata/phoenix1-sunday-2026-12-13.json",import.meta.url)));
const all=[...f.predecessors,f.proof.signed_header.header];
function fake(latest=24180487){
 return makeTerraProofReader(async path=>{
  const url=new URL(path,"https://test.invalid");
  const h=Number(url.searchParams.get("height"));
  if(url.pathname==="/status")return {node_info:{network:"phoenix-1"},sync_info:{catching_up:false,latest_block_height:latest}};
  if(url.pathname==="/block")return {block:{header:all.find(x=>Number(x.height)===h)}};
  if(url.pathname==="/commit"){assert.equal(h,24180486);return {canonical:true,signed_header:f.proof.signed_header};}
  if(url.pathname==="/validators"){
   const {validators}=h===24180486?f.proof.validators:f.proof.trusted_next_validators;
   return {block_height:String(h),total:String(validators.length),count:String(validators.length),validators};
  }
  throw Error(path);
 });
}
test("relays the exact three Phoenix-1 cutoff headers and independent signed commit",async()=>{
 const m=await fake().draw(f.predecessors[0],f.cutoff);
 assert.deepEqual(m.submit_draw_headers.predecessors,f.predecessors);
 assert.deepEqual(m.submit_draw_headers.proof,f.proof);
});
test("returns no substitute block when the third block is not yet confirmed by the relay policy",async()=>{
 assert.equal(await fake(24180486).draw(f.predecessors[0],f.cutoff),null);
});
