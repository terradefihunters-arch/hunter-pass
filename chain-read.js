/* Hunter Pass: public Phoenix-1 read-only adapter. No signing/broadcast.
 * Fill the single contract address only after reviewed deployment. Never use URL parameters
 * or wallet-supplied contract addresses. No development balances on main site.
 */
(function(root){
"use strict";
const DEPLOYMENT=Object.freeze({
  chainId:"phoenix-1",
  lcd:"https://phoenix-lcd.terra.dev",
  principal:null,
  ampToken:"terra1ecgazyd0waaj3g7l9cmy5gulhxkps2gmxu9ghducvuypjq68mq2s5lvsct",
  feeRecipient:"terra1crqergz7hcqmtf7fltz07q73th9skzmdq3rs9y"
});
function assert(ok,message){if(!ok)throw Error(message)}
function terraAddress(value,contract=false){
  if(typeof value!=="string"||!value.startsWith("terra1"))return false;
  const alphabet="qpzry9x8gf2tvdw0s3jn54khce6mua7l", words=[...value.slice(6)].map(c=>alphabet.indexOf(c));
  if(words.some(v=>v<0)||!(contract?words.length===58:[38,58].includes(words.length)))return false;
  let chk=1;const gen=[0x3b6a57b2,0x26508e6d,0x1ea119fa,0x3d4233dd,0x2a1462b3];
  for(const v of [..."terra"].map(c=>c.charCodeAt(0)>>5).concat([0],[..."terra"].map(c=>c.charCodeAt(0)&31),words)){
    const top=chk>>>25;chk=((chk&0x1ffffff)<<5)^v;
    for(let i=0;i<5;i++)if((top>>>i)&1)chk^=gen[i];
  }
  return chk===1;
}
function uint(v){
  assert((typeof v==="string"&&/^\d{1,39}$/.test(v))||(typeof v==="number"&&Number.isSafeInteger(v)&&v>=0),"Invalid unsigned integer");
  const n=BigInt(v);assert(n>=0n&&n<=(1n<<128n)-1n,"Integer outside Uint128");return n;
}
function smallUint(v){const n=uint(v);assert(n<=BigInt(Number.MAX_SAFE_INTEGER),"Unsafe integer");return Number(n)}
function units(v){const n=uint(v),u=1000000n,f=(n%u).toString().padStart(6,"0").replace(/0+$/,"");return (n/u).toLocaleString("en-US")+(f?"."+f:"")}
function numbers(v){assert(Array.isArray(v)&&v.length===6&&v.every((n,i)=>Number.isInteger(n)&&n>=1&&n<=53&&(!i||n>v[i-1])),"Invalid NFT numbers");return v}
function encode(msg){
  const s=JSON.stringify(msg);assert(/^[\x20-\x7e]+$/.test(s),"Non-ASCII query");
  const chars="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";let out="";
  for(let i=0;i<s.length;i+=3){const x=(s.charCodeAt(i)<<16)|((s.charCodeAt(i+1)||0)<<8)|(s.charCodeAt(i+2)||0);out+=chars[(x>>18)&63]+chars[(x>>12)&63]+(i+1<s.length?chars[(x>>6)&63]:"=")+(i+2<s.length?chars[x&63]:"=")}
  return encodeURIComponent(out);
}
function makeReader(config,fetcher){
  function configured(){return terraAddress(config.principal,true)}
  async function get(path){
    const response=await fetcher(config.lcd+path,{signal:AbortSignal.timeout(12000),cache:"no-store",credentials:"omit",referrerPolicy:"no-referrer"});
    assert(response.ok,"Terra LCD request failed");return response.json();
  }
  async function smart(address,msg){
    assert(terraAddress(address,true),"Invalid contract address");
    const data=await get("/cosmwasm/wasm/v1/contract/"+address+"/smart/"+encode(msg));
    assert(data&&Object.prototype.hasOwnProperty.call(data,"data"),"Missing smart query data");return data.data;
  }
  async function verify(){
    assert(configured(),"Contract address not configured");
    const block=await get("/cosmos/base/tendermint/v1beta1/blocks/latest");
    const header=block?.block?.header||block?.sdk_block?.header;
    assert(header?.chain_id===config.chainId,"Incorrect Terra chain");
    const blockTime=Date.parse(header.time);assert(Number.isFinite(blockTime),"Invalid chain time");
    assert(Math.abs(Date.now()-blockTime)<300000,"Stale or future Terra block time");
    const jp=await smart(config.principal,{jackpot_balance:{}});
    assert(jp?.token===config.ampToken&&jp?.protocol_fee_recipient===config.feeRecipient&&jp?.protocol_fee_bps===1000&&jp?.settlement_enabled===true,"Contract token or fee config mismatch");
    return blockTime;
  }
  async function publicData(){
    const blockTime=await verify();
    const [cfg,counts,status,vault,history,payout]=await Promise.all([
      smart(config.principal,{get_config:{}}),smart(config.principal,{get_nft_counts:{}}),
      smart(config.principal,{get_draw_status:{}}),smart(config.principal,{jackpot_balance:{}}),
      smart(config.principal,{get_recent_number_draws:{limit:10}}),smart(config.principal,{get_payout_status:{}})
    ]);
    assert(cfg?.denom==="uluna"&&uint(cfg.entry_deposit_uluna)===100000000n&&uint(cfg.exit_return_uluna)===90000000n,"Unexpected principal terms");
    assert(vault?.token===config.ampToken&&vault.settlement_enabled===true&&vault.protocol_fee_recipient===config.feeRecipient&&vault.protocol_fee_bps===1000,"Unexpected jackpot configuration");
    const actual=uint(vault.amp_luna_balance),available=uint(vault.available_amp_luna),reserved=uint(vault.reserved_amp_luna),unallocated=uint(vault.unallocated_amp_luna);
    assert(actual===available+reserved+unallocated,"Vault accounting mismatch");
    assert(Array.isArray(history)&&history.length<=10,"Invalid history");
    for(const draw of history){numbers(draw.numbers);smallUint(draw.week);smallUint(draw.winner_count);smallUint(draw.target_round);uint(draw.share_amp);assert(uint(draw.pot_amp)>=uint(draw.paid_amp),"Invalid draw amounts")}
    if(payout){numbers(payout.numbers);assert(uint(payout.processed)<=uint(payout.winner_count),"Invalid payout progress")}
    assert(uint(counts.total_minted)===uint(counts.total_burned)+uint(counts.active),"NFT counter mismatch");
    uint(cfg.total_staked_uluna);smallUint(status.next_draw_at);
    return {cfg,counts,status,vault,history,payout,blockTime};
  }
  function validateDraw(d){
    numbers(d.numbers);smallUint(d.week);smallUint(d.winner_count);smallUint(d.target_round);
    uint(d.share_amp);assert(uint(d.pot_amp)>=uint(d.paid_amp),"Invalid draw amounts");
    assert(smallUint(d.processed)===smallUint(d.winner_count),"Unsettled draw");
    return d;
  }
  async function drawPage(cursor=null){
    const p=await smart(config.principal,{get_number_draw_page:{start_before:cursor,limit:10}});
    assert(Array.isArray(p?.draws)&&p.draws.length<=10,"Invalid draw page");
    p.draws.forEach(validateDraw);
    assert(p.draws.every((d,i)=>i?smallUint(d.week)<smallUint(p.draws[i-1].week):cursor===null||smallUint(d.week)<cursor),"Invalid draw order");
    const next=p.next_cursor===null?null:smallUint(p.next_cursor);
    if(next!==null)assert(p.draws.length===10&&next===smallUint(p.draws[9].week),"Invalid draw cursor");
    return {draws:p.draws,next};
  }
  async function contractInfo(cfg,vault){
    const res=await get("/cosmwasm/wasm/v1/contract/"+config.principal);
    const c=res?.contract_info;
    assert(c&&(!res.address||res.address===config.principal)&&smallUint(c.code_id)>0,"Contract metadata unavailable");
    const code=await get("/cosmwasm/wasm/v1/code/"+c.code_id);
    const raw=code?.code_info?.data_hash;
    assert(typeof raw==="string","Code checksum unavailable");
    let hash=/^[a-fA-F0-9]{64}$/.test(raw)?raw.toUpperCase():Array.from(Uint8Array.from(atob(raw),x=>x.charCodeAt(0)),b=>b.toString(16).padStart(2,"0")).join("").toUpperCase();
    assert(/^[A-F0-9]{64}$/.test(hash),"Invalid code checksum");
    assert(!c.admin||terraAddress(c.admin),"Invalid migration admin");
    assert(typeof cfg.validator==="string"&&/^terravaloper1[0-9a-z]{38}$/.test(cfg.validator),"Invalid validator");
    return {address:config.principal,codeId:String(c.code_id),checksum:hash,admin:c.admin||null,validator:cfg.validator,fee:vault.protocol_fee_recipient,amp:vault.token};
  }
  async function winnerPage(week,cursor=null){
    const page=await smart(config.principal,{get_winner_receipts:{week:smallUint(week),start_after:cursor,limit:10}});
    assert(Array.isArray(page?.receipts)&&page.receipts.length<=10,"Invalid winner receipt page");
    for(const w of page.receipts){
      assert(smallUint(w.week)===week&&smallUint(w.token_id)>0&&terraAddress(w.recipient)&&uint(w.amount_amp)>0n&&smallUint(w.height)>0,"Invalid winner receipt");
      if(w.tx_index!==null)smallUint(w.tx_index);
    }
    assert(page.receipts.every((w,i)=>smallUint(w.token_id)>(i?smallUint(page.receipts[i-1].token_id):cursor||0)),"Invalid receipt ordering");
    const next=page.next_cursor===null?null:smallUint(page.next_cursor);
    if(next!==null)assert(page.receipts.length===10&&next===smallUint(page.receipts[9].token_id),"Invalid receipt cursor");
    return {receipts:page.receipts,next};
  }
  async function receiptTx(w){
    // The immutable receipt's block height and transaction index identify the
    // signed transaction. Derive its hash from raw bytes and verify the event.
    if(w.tx_index===null)return null;
    const height=smallUint(w.height),index=smallUint(w.tx_index);
    const block=await get("/cosmos/base/tendermint/v1beta1/blocks/"+height);
    assert((block.block?.header||block.sdk_block?.header)?.chain_id===config.chainId,"Wrong block chain");
    assert(String((block.block?.header||block.sdk_block?.header)?.height)===String(height),"Wrong block height");
    const raw=(block.block?.data?.txs||block.sdk_block?.data?.txs||[])[index];
    assert(typeof raw==="string"&&raw.length<4000000,"Transaction bytes unavailable");
    const bytes=Uint8Array.from(atob(raw),c=>c.charCodeAt(0));
    const hash=Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256",bytes)),b=>b.toString(16).padStart(2,"0")).join("").toUpperCase();
    const result=await get("/cosmos/tx/v1beta1/txs/"+hash);
    const tx=result.tx_response;
    assert(tx&&Number(tx.code||0)===0&&String(tx.height)===String(height)&&String(tx.txhash).toUpperCase()===hash,"Transaction not verified");
    const match=(tx.events||[]).some(e=>{
      if(e.type!=="wasm-hunter_payout")return false;
      const attrs=Object.fromEntries((e.attributes||[]).map(a=>[a.key,a.value]));
      return attrs._contract_address===config.principal&&attrs.week===String(w.week)&&attrs.token_id===String(w.token_id)&&attrs.recipient===w.recipient&&attrs.amount_amp===String(w.amount_amp);
    });
    assert(match,"Payout event unavailable or mismatched");
    return {hash,url:config.lcd+"/cosmos/tx/v1beta1/txs/"+hash};
  }
  async function exitPage(owner,cursor=null){
    assert(terraAddress(owner),"Invalid wallet address");
    const page=await smart(config.principal,{get_user_redemptions_page:{owner,start_after:cursor,limit:20}});
    assert(Array.isArray(page?.redemptions)&&page.redemptions.length<=20,"Invalid redemption page");
    for(const e of page.redemptions){assert(e.entry?.owner===owner&&!e.entry.claimed,"Invalid redemption owner");uint(e.entry.amount_uluna);smallUint(e.entry.token_id);smallUint(e.seconds_remaining)}
    const next=page.next_cursor===null?null:smallUint(page.next_cursor);
    if(next!==null)assert(page.redemptions.length===20&&next===smallUint(page.redemptions[19].entry.token_id)&&(cursor===null||next>cursor),"Invalid redemption cursor");
    return {exits:page.redemptions,next};
  }
  async function walletData(owner,startAfter){
    assert(terraAddress(owner),"Invalid wallet address");await verify();
    const [tokens,exits]=await Promise.all([
      smart(config.principal,{tokens:{owner,start_after:startAfter||null,limit:20}}),
      exitPage(owner)
    ]);
    assert(Array.isArray(tokens?.tokens)&&tokens.tokens.length<=20&&Array.isArray(exits?.exits),"Invalid wallet response");
    const passes=await Promise.all(tokens.tokens.map(async id=>{
      assert(typeof id==="string"&&/^\d{1,16}$/.test(id)&&smallUint(id)>0,"Invalid NFT id");
      const [meta,current]=await Promise.all([smart(config.principal,{get_pass_metadata:{token_id:smallUint(id)}}),smart(config.principal,{owner_of:{token_id:id,include_expired:false}})]);
      assert(meta?.active===true&&String(meta.token_id)===id&&current?.owner===owner,"NFT ownership changed; refresh");
      return {id,numbers:numbers(meta.metadata.numbers)};
    }));
    return {passes,exits:exits.exits,nextExit:exits.next,next:tokens.tokens.length===20?tokens.tokens[19]:null};
  }
  return {configured,publicData,walletData,winnerPage,receiptTx,drawPage,contractInfo,async redemptionData(owner,cursor){await verify();return exitPage(owner,cursor)}};
}
function mount(win,doc,reader=makeReader(DEPLOYMENT,win.fetch.bind(win))){
  const $=id=>doc.getElementById(id),set=(id,value)=>{$(id).textContent=String(value)};
  let owner=null,generation=0,loading=false,privateGeneration=0,clock=null,privateNext=null,exitNext=null,privateBusy=false;
  function node(tag,value,cls){const el=doc.createElement(tag);if(value!==undefined)el.textContent=String(value);if(cls)el.className=cls;return el}
  function balls(parent,nums){parent.replaceChildren();for(const n of nums)parent.append(node("span",n,"ball"+(n==="–"?" empty":"")))}
  let historyGeneration=0,historyHead=null,historyCursor=null,historyBusy=false;
  function clearHistory(message){historyGeneration++;historyHead=null;historyCursor=null;historyBusy=false;$("history").replaceChildren(node("p",message,"muted"));$("more-draws").hidden=true;}
  function clearContract(message){
    set("deployment-status",message);set("contract-address",reader.configured()?"Not verified":"Not deployed");
    for(const id of ["contract-code-id","contract-checksum","contract-admin","contract-validator","contract-fee","contract-amp"])set(id,"—");
  }
  function blankPublic(message){
    clearHistory("No completed on-chain draws");
    clearContract(reader.configured()?"Metadata unavailable":"Not deployed · mainnet disabled");
    clock=null;for(const id of ["jackpot","stake","active-nfts","nextdraw"])set(id,"—");
    set("payout-status","");set("chain-status",message);
  }
  function tick(){
    if(!clock)return;
    const now=clock.blockTime+Math.max(0,win.performance.now()-clock.observedAt);
    if(clock.pending){set("nextdraw","Settling draw");return}
    const remaining=Math.max(0,Math.floor((clock.next*1000-now)/1000));
    if(!remaining){set("nextdraw","Draw due");return}
    set("nextdraw",Math.floor(remaining/86400)+"d "+String(Math.floor(remaining%86400/3600)).padStart(2,"0")+"h "+String(Math.floor(remaining%3600/60)).padStart(2,"0")+"m");
  }
  function drawCard(draw,gen){
    const week=smallUint(draw.week),card=node("article",undefined,"draw-record"),head=node("div",undefined,"draw-record-head");
    const paid=uint(draw.paid_amp),winnerCount=smallUint(draw.winner_count);
    head.append(node("h3","Week #"+week),node("strong",paid>0n?"Paid · "+winnerCount+" matching NFT(s)":winnerCount?"No payout · Rollover":"No winner · Rollover"));
    const nums=node("div",undefined,"balls");balls(nums,draw.numbers);
    const meta=node("div",undefined,"draw-record-meta");
    for(const [label,val] of [["Draw ID",draw.target_round],["Jackpot",units(draw.pot_amp)+" ampLUNA"],["Total paid",units(draw.paid_amp)+" ampLUNA"],["Prize per matching NFT",units(draw.share_amp)+" ampLUNA"],["Matching NFTs",winnerCount],["Rollover",units(uint(draw.pot_amp)-paid)+" ampLUNA"]]){
      const item=node("div");item.append(node("small",label),node("strong",val));meta.append(item);
    }
    card.append(head,nums,meta);
    if(paid===0n){card.append(node("p","No payout transaction for this week.","muted"));return card;}
    const details=node("details"),summary=node("summary","Winning NFTs · Wallets · TX"),box=node("div"),more=node("button","Load more winners");more.type="button";more.hidden=true;
    details.append(summary,box,more);card.append(details);
    let cursor=null,busy=false,loaded=false;
    async function load(append){
      if(busy||gen!==historyGeneration)return;busy=true;more.disabled=true;
      if(!append)box.replaceChildren(node("p","Loading verified payout records…","muted"));
      try{
        const p=await reader.winnerPage(week,append?cursor:null);
        if(gen!==historyGeneration)return;
        if(!append)box.replaceChildren();
        if(!p.receipts.length&&!append)box.append(node("p","No verified paid NFT receipts","muted"));
        for(const w of p.receipts){
          const receipt=node("div",undefined,"winner-receipt"),title=node("div",undefined,"winner-receipt-head"),tx=node("div","Checking transaction…","muted");
          title.append(node("strong","Hunter Pass #"+w.token_id),node("strong",units(w.amount_amp)+" ampLUNA"));
          receipt.append(title,node("small","Winner wallet"),node("div",w.recipient,"receipt-wallet"),node("small","Payment transaction · Block "+w.height),tx);box.append(receipt);
          Promise.resolve().then(()=>reader.receiptTx(w)).then(data=>{
            if(gen!==historyGeneration)return;
            if(!data){tx.textContent="TX hash unavailable";return;}
            const link=node("a",data.hash);link.href=data.url;link.target="_blank";link.rel="noopener noreferrer";tx.replaceChildren(link);
          }).catch(()=>{if(gen===historyGeneration)tx.textContent="TX unavailable · archival data or event not verified";});
        }
        cursor=p.next;more.hidden=cursor===null;loaded=true;
      }catch(e){if(gen===historyGeneration){if(!append)box.replaceChildren(node("p","Payout data unavailable · reopen to retry","muted"));else box.append(node("p","More receipts unavailable · retry","muted"));}}
      finally{busy=false;more.disabled=false;}
    }
    details.addEventListener("toggle",()=>{if(details.open&&!loaded)load(false);});
    more.onclick=()=>{if(cursor!==null)load(true);};
    if(week===historyHead)details.open=true;
    return card;
  }
  async function loadHistory(append=false){
    if(historyBusy)return;
    const gen=historyGeneration;historyBusy=true;const box=$("history"),more=$("more-draws");more.disabled=true;
    try{
      const p=await reader.drawPage(append?historyCursor:null);
      if(gen!==historyGeneration)return;
      if(!append){box.replaceChildren();historyHead=p.draws.length?smallUint(p.draws[0].week):0;}
      if(!p.draws.length&&!append)box.append(node("p","No completed on-chain draws","muted"));
      for(const draw of p.draws)box.append(drawCard(draw,gen));
      historyCursor=p.next;more.hidden=historyCursor===null;
    }catch(e){if(gen===historyGeneration){if(!append){box.replaceChildren(node("p","Draw history unavailable · refresh to retry","muted"));historyHead=null;}else box.append(node("p","Older draws unavailable · retry","muted"));}}
    finally{if(gen===historyGeneration){historyBusy=false;more.disabled=false;}}
  }
  function renderPublic(d){
    set("jackpot",units(uint(d.vault.available_amp_luna)+uint(d.vault.reserved_amp_luna)));
    set("stake",units(d.cfg.total_staked_uluna));set("active-nfts",uint(d.counts.active).toLocaleString("en-US"));
    clock={blockTime:d.blockTime,observedAt:win.performance.now(),next:smallUint(d.status.next_draw_at),pending:!!d.status.pending_draw};tick();
    set("payout-status",d.payout?"Payout batches: "+d.payout.processed+" / "+d.payout.winner_count:d.status.pending_draw?"Awaiting commit-reveal VDF proof":"");
    const newest=d.history.length?smallUint(d.history[0].week):0;
    if(historyHead!==newest&&!historyBusy){historyGeneration++;historyCursor=null;loadHistory(false);}
    const gen=generation;
    reader.contractInfo(d.cfg,d.vault).then(info=>{
      if(gen!==generation)return;set("deployment-status","On-chain metadata · Phoenix-1");
      set("contract-address",info.address);set("contract-code-id",info.codeId);set("contract-checksum",info.checksum);
      set("contract-admin",info.admin||"None · no migration admin");set("contract-validator",info.validator);set("contract-fee",info.fee);set("contract-amp",info.amp);
    }).catch(()=>{if(gen===generation)clearContract("Metadata unavailable");});
    set("chain-status","Phoenix-1 · On-chain read-only · "+new Date(d.blockTime).toISOString().slice(11,19)+" UTC");
  }
  function clearPrivate(message){privateNext=null;exitNext=null;$("more-exits").hidden=true;$("more-passes").hidden=true;$("passes").replaceChildren();$("exits").replaceChildren();set("nft-status",message)}
  function renderExits(exits,append){
    if(!append)$("exits").replaceChildren();
    for(const r of exits){const div=node("div",undefined,"pass"),btn=node("button","Claim");btn.disabled=true;div.append(node("span","Pass #"+r.entry.token_id+" · "+units(r.entry.amount_uluna)+" LUNA · "+(r.is_matured?"Matured":String(r.stage||"Pending"))),btn);$("exits").append(div)}
    if(!append&&!exits.length)$("exits").append(node("p","No pending redemptions","muted"));
  }
  async function moreExits(){
    if(privateBusy||exitNext===null||!owner)return;
    const account=owner,id=++privateGeneration;privateBusy=true;$("more-exits").disabled=true;
    try{const data=await reader.redemptionData(account,exitNext);if(id!==privateGeneration||owner!==account)return;
      renderExits(data.exits,true);exitNext=data.next;$("more-exits").hidden=exitNext===null;
    }catch(e){if(id===privateGeneration)set("nft-status","Redemption page unavailable; refresh to retry.")}
    finally{if(id===privateGeneration){privateBusy=false;$("more-exits").disabled=false}}
  }
  async function refreshPrivate(append=false){
    const id=++privateGeneration,account=owner;
    if(!account){clearPrivate("Connect Keplr");return}
    if(!reader.configured()){clearPrivate("");return}
    if(!append)clearPrivate("Reading wallet data…");
    privateBusy=true;$("more-passes").disabled=true;
    try{
      const data=await reader.walletData(account,append?privateNext:null);
      if(id!==privateGeneration||owner!==account)return;
      if(!append)$("passes").replaceChildren();
      for(const pass of data.passes){const div=node("div",undefined,"pass"),label=node("strong","Pass #"+pass.id),nums=node("div",undefined,"balls");balls(nums,pass.numbers);const btn=node("button","Burn");btn.disabled=true;div.append(label,nums,btn);$("passes").append(div)}
      set("nft-status",data.passes.length||append?"":"No active NFTs");
      if(!append){renderExits(data.exits,false);exitNext=data.nextExit;$("more-exits").hidden=exitNext===null;}
      privateNext=data.next;$("more-passes").hidden=!privateNext;
    }catch(e){if(id===privateGeneration)clearPrivate("Wallet contract data unavailable. Refresh to retry.")}
    finally{if(id===privateGeneration){privateBusy=false;$("more-passes").disabled=false}}
  }
  async function refresh(){
    if(loading)return;loading=true;const id=++generation;
    try{if(!reader.configured()){blankPublic("Development preview");return}const d=await reader.publicData();if(id===generation)renderPublic(d)}
    catch(e){if(id===generation)blankPublic("Phoenix-1 contract data unavailable · Refresh to retry")}
    finally{loading=false}
  }
  $("more-draws").onclick=()=>{if(historyCursor!==null)loadHistory(true)};
  $("chain-refresh").onclick=()=>{refresh();if(!privateBusy)refreshPrivate()};
  $("more-passes").onclick=()=>{if(privateNext&&!privateBusy)refreshPrivate(true)};
  $("more-exits").onclick=moreExits;
  blankPublic("Development preview");refresh();
  win.setInterval(refresh,30000);win.setInterval(tick,1000);
  return {setOwner(address){owner=address||null;privateBusy=false;refreshPrivate()},refresh};
}
root.HunterChain=Object.freeze({DEPLOYMENT,makeReader,mount,units,terraAddress,encode});
})(typeof window==="undefined"?globalThis:window);
