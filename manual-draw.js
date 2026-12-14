/* Hunter Pass manual draw submission — development only.
 * Requires an independently reviewed Drand contract with the exact ABI below.
 * No admin role, no selectable round, no funds sent to contract.
 */
(function(root){
"use strict";
const RELEASE=Object.freeze({enabled:false,rpc:null,gasPrice:null,codeId:null,checksum:null});
const CHAIN_HASH="52db9ba70e0cc0f6eaf7803dd07447a1f5477735fd3f661792ba94600c84e971";
const RELAYS=["https://api.drand.sh","https://api2.drand.sh","https://api3.drand.sh"];
function assert(ok,msg){if(!ok)throw Error(msg)}
function safeInt(v){const n=Number(v);assert(Number.isSafeInteger(n)&&n>0,"Invalid on-chain round or time");return n}
function enabled(cfg){
  return RELEASE.enabled===true&&root.HunterChain.terraAddress(cfg.principal,true)&&
    typeof RELEASE.rpc==="string"&&RELEASE.rpc.startsWith("https://")&&
    typeof RELEASE.gasPrice==="string"&&/^\d+(\.\d+)?uluna$/.test(RELEASE.gasPrice)&&
    Number.isSafeInteger(RELEASE.codeId)&&RELEASE.codeId>0&&
    typeof RELEASE.checksum==="string"&&/^[a-f0-9]{64}$/.test(RELEASE.checksum);
}
async function signatureFor(round,fetcher){
  for(const base of RELAYS){
    try{
      const r=await fetcher(base+"/"+CHAIN_HASH+"/public/"+round,{signal:AbortSignal.timeout(10000),credentials:"omit",cache:"no-store",referrerPolicy:"no-referrer"});
      assert(r.ok,"Beacon unavailable");const b=await r.json();
      assert(safeInt(b.round)===round&&typeof b.signature==="string"&&/^[a-fA-F0-9]{96}$/.test(b.signature),"Wrong round or signature format");
      const bytes=Uint8Array.from(b.signature.match(/../g),v=>parseInt(v,16));
      // A relay's response is NOT trusted randomness. The contract verifies the BLS signature.
      return btoa(String.fromCharCode(...bytes));
    }catch(e){/* Try another transport for the SAME round, never a different round. */}
  }
  throw Error("The fixed Drand round is unavailable. No replacement round selected.");
}
function mount(doc){
  const button=doc.getElementById("manual-draw"),status=doc.getElementById("manual-draw-status");
  const cfg=root.HunterChain.DEPLOYMENT;
  if(!enabled(cfg)){button.disabled=true;status.textContent="Available after the reviewed Drand contract is deployed.";return;}
  button.disabled=false;status.textContent="Anyone may submit the fixed round for on-chain verification. Network fees apply.";
  button.onclick=async()=>{
    if(button.disabled)return;button.disabled=true;let client;
    try{
      const k=root.keplr;assert(k,"Connect Keplr first.");
      await k.enable(cfg.chainId);const account=(await k.getKey(cfg.chainId)).bech32Address;
      assert(root.HunterChain.terraAddress(account),"Invalid wallet");
      const signer=await k.getOfflineSignerAuto(cfg.chainId),accounts=await signer.getAccounts();
      assert(accounts.length===1&&accounts[0].address===account,"Wallet changed");
      const {openAdminSigner}=await import("./frontend/admin-signer.bundle.js");
      client=await openAdminSigner({rpc:RELEASE.rpc,signer,gasPrice:RELEASE.gasPrice});
      assert(await client.getChainId()===cfg.chainId,"Wrong chain");
      const ci=await client.getContract(cfg.principal),code=await client.getCodeDetails(ci.codeId);
      assert(!ci.admin&&ci.codeId===RELEASE.codeId&&String(code.checksum).toLowerCase()===RELEASE.checksum,"Unreviewed contract or migration admin present");
      const query=msg=>client.queryContractSmart(cfg.principal,msg);
      const [draw,payout,block]=await Promise.all([query({get_draw_status:{}}),query({get_payout_status:{}}),client.getBlock()]);
      const now=Date.parse(block.header.time)/1000;
      assert(Number.isFinite(now),"Invalid block time");
      let msg,label;
      if(payout){msg={process_payouts:{}};label="Process next payout batch";}
      else if(draw.pending_draw){
        const round=safeInt(draw.pending_draw.target_round);
        const sig=await signatureFor(round,root.fetch.bind(root));
        const latest=await query({get_draw_status:{}});
        assert(latest.pending_draw&&safeInt(latest.pending_draw.target_round)===round&&safeInt(latest.pending_draw.week)===safeInt(draw.pending_draw.week),"Draw changed; refresh and retry");
        msg={resolve_draw:{signature:sig}};label="Submit Drand round "+round+" for on-chain BLS verification";
      }else{
        assert(now>=safeInt(draw.next_draw_at),"No draw is due yet");
        msg={start_draw:{}};label="Start the scheduled draw";
      }
      assert((await k.getKey(cfg.chainId)).bech32Address===account,"Wallet changed");
      assert(root.confirm(label+"?\nYou will pay the network transaction fee. No LUNA is sent to the contract."),"Cancelled");
      status.textContent="Review the transaction in Keplr.";
      const tx=await client.execute(account,cfg.principal,msg,"auto",undefined,[]);
      assert(/^[a-fA-F0-9]{64}$/.test(tx.transactionHash||""),"No transaction hash returned");
      status.textContent="Confirmed: "+tx.transactionHash+". Refresh the draw status; another payout batch may be required.";
      doc.getElementById("chain-refresh").click();
    }catch(e){status.textContent="Not confirmed: "+String(e?.message||e).slice(0,200)+". Check chain status before retrying.";}
    finally{if(client)client.disconnect();button.disabled=!enabled(cfg)}
  };
}
root.HunterManualDraw=Object.freeze({mount,signatureFor});
})(window);
