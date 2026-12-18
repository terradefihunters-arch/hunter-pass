/* Block-hash VDF settlement. No user-supplied block anchors. */
(function(root){
"use strict";
const RELEASE=Object.freeze({enabled:false,rpc:null,gasPrice:null,codeId:null,checksum:null});
const $=id=>document.getElementById(id);
const bytes=s=>Uint8Array.from(atob(s),c=>c.charCodeAt(0));
function assert(ok,msg){if(!ok)throw Error(msg)}
function enabled(cfg){return RELEASE.enabled===true&&root.HunterChain.terraAddress(cfg.principal,true)&&typeof RELEASE.rpc==="string"&&RELEASE.rpc.startsWith("https://")&&typeof RELEASE.gasPrice==="string"&&/^\d+(\.\d+)?uluna$/.test(RELEASE.gasPrice)&&Number.isSafeInteger(RELEASE.codeId)&&RELEASE.codeId>0&&/^[a-f0-9]{64}$/.test(RELEASE.checksum||"")}
function mount(){
  const cfg=root.HunterChain.DEPLOYMENT;
  let donationActive=false;
  const status=msg=>{$(donationActive?"stake-status":"manual-draw-status").textContent=msg};
  const controls=["manual-draw","proof-submit","manual-harvest","manual-convert","manual-unstake"];
  let busy=false, live=null, worker=null;
  function compute(challenge){return new Promise((resolve,reject)=>{
    worker=new Worker("./vdf-worker.js");
    $("cancel-vdf").hidden=false;
    const stop=()=>{worker?.terminate();worker=null;$("cancel-vdf").hidden=true;};
    $("cancel-vdf").onclick=()=>{stop();reject(Error("Calculation cancelled; anyone can resume the same draw."))};
    worker.onerror=()=>{stop();reject(Error("VDF worker failed; use the offline proof option."))};
    worker.onmessage=e=>{if(e.data.progress!==undefined)status("Calculating VDF: "+e.data.progress+"% · keep this tab open.");
      if(e.data.error){stop();reject(Error(e.data.error))}
      if(e.data.result){stop();resolve(e.data.result)}
    };
    worker.postMessage(challenge);
  })}
  function update(){
    const e=enabled(cfg)&&!busy;
    for(const id of controls)$(id).disabled=!e;
    $("stake-amount").disabled=$("stake-submit").disabled=!e;
    if(!e)return;
    if(live){const t=live.now,s=live.state;
      $("manual-draw").disabled=!live.payout&&!live.challenge;
      $("proof-submit").disabled=!live.challenge||!!live.payout||t<Number(s.scheduled_at);
    }
  }
  async function query(client){const q=msg=>client.queryContractSmart(cfg.principal,msg);
    const [state,challenge,payout,block,bounty]=await Promise.all([q({get_randomness_status:{}}),q({get_vdf_challenge:{}}),q({get_payout_status:{}}),client.getBlock(),q({get_draw_bounty:{}})]);
    const now=Date.parse(block.header.time)/1000;assert(Number.isFinite(now),"Invalid chain time");
    assert(Number(state.scheduled_at)-Number(state.cutoff)===7200,"Invalid schedule");
    return {state,challenge,payout,now,bounty};
  }
  function render(d){live=d;const s=d.state;
    $("entropy-phase").textContent="Week "+s.week+" · "+(s.pending?"Proof or payout pending":"Waiting for chain anchor");
    $("entropy-counts").textContent=d.challenge?"Blocks "+d.challenge.anchor.blocks[0].height+"–"+d.challenge.anchor.blocks[4].height:"Six distinct numbers";
    $("draw-bounty").textContent=root.HunterChain.units(d.bounty)+" LUNA available";
    $("entropy-deadline").textContent="Scheduled for "+new Date(Number(s.scheduled_at)*1000).toISOString();
    $("vdf-challenge").value=d.challenge?JSON.stringify(d.challenge,null,2):"";
    update();
  }
  async function run(action){
    if(busy||!enabled(cfg))return;busy=true;donationActive=action==="stakeDonation";update();let client,submitted=false;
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
      if(donationActive){
        const {transactionMessage}=await import("./frontend/transactions.mjs");
        const amount=$("stake-amount").value.trim();
        const request=transactionMessage("stakeDonation",{amount},cfg);
        await root.HunterChain.makeReader(cfg,root.fetch.bind(root)).publicData();
        assert(root.confirm("Permanently stake "+amount+" LUNA via "+cfg.principal+" on Terra phoenix-1? No NFT or refund. Network gas is separate."),"Cancelled");
        assert((await k.getKey(cfg.chainId)).bech32Address===account,"Wallet changed");
        status("Review the donation in Keplr.");submitted=true;
        const result=await client.execute(account,request.contract,request.msg,"auto",undefined,request.funds);
        assert(/^[a-fA-F0-9]{64}$/.test(result.transactionHash||""),"Transaction hash unavailable");
        $("stake-amount").value="";
        status("Staked "+amount+" LUNA. Transaction: "+result.transactionHash);
        $("chain-refresh").click();
        return;
      }
      let d=await query(client);render(d);const s=d.state;
      let msg,label;
      async function send(message){
        assert((await k.getKey(cfg.chainId)).bech32Address===account,"Wallet changed");
        status("Approve in Keplr.");submitted=true;
        const tx=await client.execute(account,cfg.principal,message,"auto",undefined,[]);
        assert(/^[a-fA-F0-9]{64}$/.test(tx.transactionHash||""),"Transaction hash unavailable");
        return tx;
      }
      if(action==="refresh"){status("On-chain status refreshed.");return}
      if(action==="start"){
        assert(d.payout||d.challenge,"Waiting for chain anchor");
        assert(root.confirm("Complete this weekly draw? Calculation can take hours; network fees and wallet approvals are required."),"Cancelled");
        const week=String(s.week);
        if(!d.payout&&d.challenge){
          const p=await compute(d.challenge);
          $("vdf-proof").value=JSON.stringify(p);
          // The same challenge must still be pending; do not settle another week.
          d=await query(client);
          if(String(d.state.week)!==week){status("Already completed by another participant.");return}
          if(!d.payout){
            assert(d.challenge&&d.challenge.seed===p.seed&&String(d.challenge.week)===week,"Challenge changed");
            if(d.now<Number(d.state.scheduled_at)){status("Proof ready. Submit it at or after 18:00 UTC.");return}
            await send({resolve_draw:{output:p.output,proof:p.proof}});
            d=await query(client);render(d);
          }
        }
        // Bounded loop; a later click can resume any remaining payout batches.
        for(let i=0;i<10&&d.payout&&String(d.state.week)===week;i++){
          await send({process_payouts:{}});d=await query(client);render(d);
        }
        status(d.payout?"More payouts remain. Click Complete Draw again.":"Draw completed. Check the result on-chain.");
        $("chain-refresh").click();return;
      }else if(action==="proof"){
        assert(d.challenge&&!d.payout,"No pending VDF proof");
        assert(d.now>=Number(s.scheduled_at),"Proof submission opens at 18:00 UTC.");
        const p=JSON.parse($("vdf-proof").value);
        assert(p.seed===d.challenge.seed&&String(p.week)===String(d.challenge.week)&&String(p.steps)===String(d.challenge.steps),"Proof is for another challenge");
        assert(typeof p.output==="string"&&bytes(p.output).length===256&&Array.isArray(p.proof)&&p.proof.length===Math.log2(Number(d.challenge.steps))&&p.proof.every(x=>typeof x==="string"&&bytes(x).length===256),"Invalid VDF proof format");
        msg={resolve_draw:{output:p.output,proof:p.proof}};label="Submit VDF proof for on-chain verification";
      }else if(action==="harvest"){msg={harvest_rewards:{}};label="Harvest recorded staking rewards";}
      else if(action==="convert"){msg={convert_rewards:{}};label="Convert staking rewards to ampLUNA";}
      else if(action==="unstake"){msg={process_due_unstakes:{limit:25}};label="Process due unbonding requests";}
      else throw Error("Unsupported action");
      assert((await k.getKey(cfg.chainId)).bech32Address===account,"Wallet changed");
      assert(root.confirm(label+"\nNetwork gas is paid by your wallet. No funds are attached."),"Cancelled");
      status("Review and approve in Keplr.");submitted=true;
      const tx=await send(msg);
      assert(/^[a-fA-F0-9]{64}$/.test(tx.transactionHash||""),"Transaction hash unavailable");
      status("Confirmed: "+tx.transactionHash);
      render(await query(client));$("chain-refresh").click();
    }catch(e){status((submitted?"Check chain before retrying: ":"Not submitted: ")+String(e?.message||e).slice(0,300))}
    finally{donationActive=false;busy=false;update();if(client)client.disconnect()}
  }
  $("donate-stake").onsubmit=event=>{event.preventDefault();return run("stakeDonation")};
  if(enabled(cfg))$("stake-status").textContent="Review and approve the permanent donation in Keplr.";
  $("entropy-refresh").onclick=()=>run("refresh");
  for(const [id,a] of [["manual-draw","start"],["proof-submit","proof"],["manual-harvest","harvest"],["manual-convert","convert"],["manual-unstake","unstake"]])$(id).onclick=()=>run(a);
  $("entropy-refresh").disabled=!enabled(cfg);
  update();
  if(!enabled(cfg))status("Preview · transactions disabled.");
}
root.HunterManualDraw=Object.freeze({mount});
})(window);
