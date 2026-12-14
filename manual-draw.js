/* Commit–reveal + manual VDF. No oracle or automatic signing. */
(function(root){
"use strict";
const RELEASE=Object.freeze({enabled:false,rpc:null,gasPrice:null,codeId:null,checksum:null});
const $=id=>document.getElementById(id);
const enc=new TextEncoder();
const hex=a=>Array.from(a,v=>v.toString(16).padStart(2,"0")).join("");
const unhex=s=>{if(!/^[a-f0-9]{128}$/i.test(s))throw Error("Backup salt must be 128 hex characters.");return Uint8Array.from(s.match(/../g),v=>parseInt(v,16))};
const b64=a=>btoa(String.fromCharCode(...a));
const bytes=s=>Uint8Array.from(atob(s),c=>c.charCodeAt(0));
function assert(ok,msg){if(!ok)throw Error(msg)}
function concat(parts){const a=new Uint8Array(parts.reduce((n,p)=>n+p.length,0));let i=0;for(const p of parts){a.set(p,i);i+=p.length}return a}
function frame(parts){return concat(parts.flatMap(p=>{const len=new Uint8Array(4);new DataView(len.buffer).setUint32(0,p.length);return [len,p]}))}
function weekBytes(week){const a=new Uint8Array(8);new DataView(a.buffer).setBigUint64(0,BigInt(week));return a}
async function secretFor(number,salt){assert(/^\d{1,256}$/.test(number),"Enter a whole number (1–256 digits).");return new Uint8Array(await crypto.subtle.digest("SHA-512",frame([enc.encode("HunterPass/private-number/v1"),enc.encode(number),salt])))}
async function commitment(cfg,week,who,secret){return new Uint8Array(await crypto.subtle.digest("SHA-256",frame([enc.encode("HunterPass/commit/v1"),enc.encode(cfg.chainId),enc.encode(cfg.principal),weekBytes(week),enc.encode(who),secret])))}
function enabled(cfg){return RELEASE.enabled===true&&root.HunterChain.terraAddress(cfg.principal,true)&&typeof RELEASE.rpc==="string"&&RELEASE.rpc.startsWith("https://")&&typeof RELEASE.gasPrice==="string"&&/^\d+(\.\d+)?uluna$/.test(RELEASE.gasPrice)&&Number.isSafeInteger(RELEASE.codeId)&&RELEASE.codeId>0&&/^[a-f0-9]{64}$/.test(RELEASE.checksum||"")}
function mount(){
  const cfg=root.HunterChain.DEPLOYMENT;
  const status=msg=>{$("manual-draw-status").textContent=msg};
  const controls=["entropy-commit","entropy-reveal","manual-draw","proof-submit","manual-harvest","manual-convert","manual-unstake"];
  let busy=false, live=null;
  const key=(week,who)=>"hunter-pass:entropy:"+cfg.chainId+":"+cfg.principal+":"+week+":"+who;
  function update(){
    const e=enabled(cfg)&&!busy;
    for(const id of controls)$(id).disabled=!e;
    if(!e)return;
    if(live){const t=live.now,s=live.state;
      $("entropy-commit").disabled=s.pending||t>=Number(s.commit_end);
      $("entropy-reveal").disabled=s.pending||t<Number(s.commit_end)||t>=Number(s.reveal_end);
      $("manual-draw").disabled=!live.payout&&(s.pending||t<Number(s.reveal_end));
      $("proof-submit").disabled=!live.challenge||!!live.payout;
    }
  }
  async function query(client){const q=msg=>client.queryContractSmart(cfg.principal,msg);
    const [state,challenge,payout,block]=await Promise.all([q({get_randomness_status:{}}),q({get_vdf_challenge:{}}),q({get_payout_status:{}}),client.getBlock()]);
    const now=Date.parse(block.header.time)/1000;assert(Number.isFinite(now),"Invalid chain time");
    const commit=Number(state.commit_end),reveal=Number(state.reveal_end);assert(Number.isSafeInteger(commit)&&reveal-commit===900,"Invalid reveal window");
    return {state,challenge,payout,now};
  }
  function render(d){live=d;const s=d.state;
    $("entropy-phase").textContent="Week "+s.week+" · "+(s.pending?"VDF / payout pending":d.now<Number(s.commit_end)?"Commit open":d.now<Number(s.reveal_end)?"15-minute reveal window":"Ready to start or roll over");
    $("entropy-counts").textContent=s.committed+" committed · "+s.revealed+" revealed";
    $("entropy-deadline").textContent="Commit ends "+new Date(Number(s.commit_end)*1000).toISOString()+" · Reveal ends "+new Date(Number(s.reveal_end)*1000).toISOString();
    $("vdf-challenge").value=d.challenge?JSON.stringify(d.challenge,null,2):"";
    update();
  }
  async function run(action){
    if(busy||!enabled(cfg))return;busy=true;update();let client,submitted=false;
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
      let d=await query(client);render(d);const s=d.state;
      const backupKey=key(s.week,account);let msg,label;
      if(action==="refresh"){const stored=localStorage.getItem(backupKey);if(stored&&!$("entropy-salt").value)$("entropy-salt").value=stored;status("On-chain status refreshed.");return}
      if(action==="commit"){
        assert(!s.pending&&d.now<Number(s.commit_end),"Commit period closed");
        const prior=await client.queryContractSmart(cfg.principal,{get_contribution:{address:account}});
        assert(!prior||String(prior.week)!==String(s.week),"Already committed this week");
        let salt=$("entropy-salt").value.trim();
        // Preserve a previously generated salt on retries; never replace it after submission.
        if(!salt)salt=localStorage.getItem(backupKey)||hex(crypto.getRandomValues(new Uint8Array(64)));
        const secret=await secretFor($("entropy-number").value.trim(),unhex(salt));
        $("entropy-salt").value=salt;localStorage.setItem(backupKey,salt);
        msg={commit_entropy:{commitment:b64(await commitment(cfg,s.week,account,secret))}};
        label="Commit hidden number. Save your number AND backup salt. Neither can be recovered from the blockchain.";
      }else if(action==="reveal"){
        assert(!s.pending&&d.now>=Number(s.commit_end)&&d.now<Number(s.reveal_end),"Reveal window closed");
        const salt=$("entropy-salt").value.trim()||localStorage.getItem(backupKey)||"";
        const secret=await secretFor($("entropy-number").value.trim(),unhex(salt));
        const prior=await client.queryContractSmart(cfg.principal,{get_contribution:{address:account}});
        assert(prior&&String(prior.week)===String(s.week)&&!prior.revealed&&prior.commitment===b64(await commitment(cfg,s.week,account,secret)),"Number or backup salt does not match your commitment");
        msg={reveal_entropy:{secret:b64(secret)}};label="Reveal the contribution. It becomes public on-chain.";
      }else if(action==="start"){
        if(d.payout){msg={process_payouts:{}};label="Process next payout batch";}
        else{assert(!s.pending&&d.now>=Number(s.reveal_end),"Draw not ready");msg={start_draw:{}};label=Number(s.revealed)?"Freeze the revealed contributions and start VDF":"No reveals: roll over jackpot";}
      }else if(action==="proof"){
        assert(d.challenge&&!d.payout,"No pending VDF proof");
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
      const tx=await client.execute(account,cfg.principal,msg,"auto",undefined,[]);
      assert(/^[a-fA-F0-9]{64}$/.test(tx.transactionHash||""),"Transaction hash unavailable");
      $("entropy-number").value="";status("Confirmed: "+tx.transactionHash);
      render(await query(client));$("chain-refresh").click();
    }catch(e){status((submitted?"Check chain before retrying: ":"Not submitted: ")+String(e?.message||e).slice(0,300))}
    finally{if(client)client.disconnect();busy=false;update()}
  }
  $("entropy-generate").onclick=()=>{$("entropy-number").value=BigInt("0x"+hex(crypto.getRandomValues(new Uint8Array(32)))).toString();if(!$("entropy-salt").value)$("entropy-salt").value=hex(crypto.getRandomValues(new Uint8Array(64)));status("Save your number and backup salt privately before committing.");};
  $("entropy-show").onclick=()=>{$("entropy-number").type=$("entropy-number").type==="password"?"text":"password"};
  $("entropy-refresh").onclick=()=>run("refresh");
  for(const [id,a] of [["entropy-commit","commit"],["entropy-reveal","reveal"],["manual-draw","start"],["proof-submit","proof"],["manual-harvest","harvest"],["manual-convert","convert"],["manual-unstake","unstake"]])$(id).onclick=()=>run(a);
  $("entropy-refresh").disabled=!enabled(cfg);
  update();
  if(!enabled(cfg))status("Development preview. Wallet transactions remain disabled until reviewed deployment.");
}
root.HunterManualDraw=Object.freeze({mount,secretFor,commitment});
})(window);
