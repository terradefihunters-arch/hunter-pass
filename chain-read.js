/* Hunter Pass: public Phoenix-1 read-only adapter. No signing/broadcast.
 * Fill both addresses only after reviewed deployment. Never use URL parameters
 * or wallet-supplied contract addresses. No development balances on main site.
 */
(function(root){
"use strict";
const DEPLOYMENT=Object.freeze({
  chainId:"phoenix-1",
  lcd:"https://phoenix-lcd.terra.dev",
  principal:null,
  vault:null,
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
  function configured(){return terraAddress(config.principal,true)&&terraAddress(config.vault,true)&&config.principal!==config.vault}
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
    assert(configured(),"Deployment addresses not configured");
    const block=await get("/cosmos/base/tendermint/v1beta1/blocks/latest");
    const header=block?.block?.header||block?.sdk_block?.header;
    assert(header?.chain_id===config.chainId,"Incorrect Terra chain");
    const blockTime=Date.parse(header.time);assert(Number.isFinite(blockTime),"Invalid chain time");
    assert(Math.abs(Date.now()-blockTime)<300000,"Stale or future Terra block time");
    const [bound,vc]=await Promise.all([smart(config.principal,{get_jackpot_vault:{}}),smart(config.vault,{config:{}})]);
    assert(bound===config.vault&&vc?.principal_contract===config.principal&&vc?.amp_luna_token===config.ampToken&&vc?.protocol_fee_recipient===config.feeRecipient&&vc?.protocol_fee_bps===1000,"Contract pairing or fee config mismatch");
    return blockTime;
  }
  async function publicData(){
    const blockTime=await verify();
    const [cfg,counts,status,vault,history,payout]=await Promise.all([
      smart(config.principal,{get_config:{}}),smart(config.principal,{get_nft_counts:{}}),
      smart(config.principal,{get_draw_status:{}}),smart(config.vault,{jackpot_balance:{}}),
      smart(config.principal,{get_recent_number_draws:{limit:10}}),smart(config.principal,{get_payout_status:{}})
    ]);
    assert(cfg?.denom==="uluna"&&uint(cfg.entry_deposit_uluna)===100000000n&&uint(cfg.exit_return_uluna)===90000000n,"Unexpected principal terms");
    assert(vault?.token===config.ampToken&&vault.settlement_enabled===true,"Unexpected jackpot token or disabled settlement");
    const actual=uint(vault.amp_luna_balance),available=uint(vault.available_amp_luna),reserved=uint(vault.reserved_amp_luna),unallocated=uint(vault.unallocated_amp_luna);
    assert(actual===available+reserved+unallocated,"Vault accounting mismatch");
    assert(Array.isArray(history)&&history.length<=10,"Invalid history");
    for(const draw of history){numbers(draw.numbers);smallUint(draw.week);smallUint(draw.winner_count);smallUint(draw.target_round);uint(draw.share_amp);assert(uint(draw.pot_amp)>=uint(draw.paid_amp),"Invalid draw amounts")}
    if(payout){numbers(payout.numbers);assert(uint(payout.processed)<=uint(payout.winner_count),"Invalid payout progress")}
    assert(uint(counts.total_minted)===uint(counts.total_burned)+uint(counts.active),"NFT counter mismatch");
    uint(cfg.total_staked_uluna);smallUint(status.next_draw_at);
    return {cfg,counts,status,vault,history,payout,blockTime};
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
    const [tokens,exits,amp]=await Promise.all([
      smart(config.principal,{tokens:{owner,start_after:startAfter||null,limit:20}}),
      exitPage(owner),
      smart(config.ampToken,{balance:{address:owner}})
    ]);
    assert(Array.isArray(tokens?.tokens)&&tokens.tokens.length<=20&&Array.isArray(exits?.exits),"Invalid wallet response");
    const passes=await Promise.all(tokens.tokens.map(async id=>{
      assert(typeof id==="string"&&/^\d{1,16}$/.test(id)&&smallUint(id)>0,"Invalid NFT id");
      const [meta,current]=await Promise.all([smart(config.principal,{get_pass_metadata:{token_id:smallUint(id)}}),smart(config.principal,{owner_of:{token_id:id,include_expired:false}})]);
      assert(meta?.active===true&&String(meta.token_id)===id&&current?.owner===owner,"NFT ownership changed; refresh");
      return {id,numbers:numbers(meta.metadata.numbers)};
    }));
    uint(amp.balance);return {passes,exits:exits.exits,nextExit:exits.next,amp:amp.balance,next:tokens.tokens.length===20?tokens.tokens[19]:null};
  }
  return {configured,publicData,walletData,async redemptionData(owner,cursor){await verify();return exitPage(owner,cursor)}};
}
function mount(win,doc,reader=makeReader(DEPLOYMENT,win.fetch.bind(win))){
  const $=id=>doc.getElementById(id),set=(id,value)=>{$(id).textContent=String(value)};
  let owner=null,generation=0,loading=false,privateGeneration=0,clock=null,privateNext=null,exitNext=null,privateBusy=false;
  function node(tag,value,cls){const el=doc.createElement(tag);if(value!==undefined)el.textContent=String(value);if(cls)el.className=cls;return el}
  function balls(parent,nums){parent.replaceChildren();for(const n of nums)parent.append(node("span",n,"ball"+(n==="–"?" empty":"")))}
  function blankPublic(message){
    clock=null;for(const id of ["jackpot","vault-total","reserved-prizes","unallocated-prizes","stake","active-nfts","minted-count","burned-count","nextdraw","drawweek"])set(id,"—");
    set("outcome","No verified result");set("payout-status","");set("chain-status",message);balls($("winning"),Array(6).fill("–"));
    const row=node("tr"),cell=node("td","No verified results","muted");cell.colSpan=6;row.append(cell);$("history").replaceChildren(row);
  }
  function tick(){
    if(!clock)return;
    const now=clock.blockTime+Math.max(0,win.performance.now()-clock.observedAt);
    if(clock.pending){set("nextdraw","Settling draw");return}
    const remaining=Math.max(0,Math.floor((clock.next*1000-now)/1000));
    if(!remaining){set("nextdraw","Draw due");return}
    set("nextdraw",Math.floor(remaining/86400)+"d "+String(Math.floor(remaining%86400/3600)).padStart(2,"0")+"h "+String(Math.floor(remaining%3600/60)).padStart(2,"0")+"m");
  }
  function renderPublic(d){
    set("jackpot",units(d.vault.available_amp_luna));set("vault-total",units(d.vault.amp_luna_balance));
    set("reserved-prizes",units(d.vault.reserved_amp_luna));set("unallocated-prizes",units(d.vault.unallocated_amp_luna));
    set("stake",units(d.cfg.total_staked_uluna));set("active-nfts",uint(d.counts.active).toLocaleString("en-US"));
    set("minted-count",uint(d.counts.total_minted).toLocaleString("en-US"));set("burned-count",uint(d.counts.total_burned).toLocaleString("en-US"));
    clock={blockTime:d.blockTime,observedAt:win.performance.now(),next:smallUint(d.status.next_draw_at),pending:!!d.status.pending_draw};tick();
    const last=d.history[0];balls($("winning"),last?last.numbers:Array(6).fill("–"));
    set("drawweek",last?"Week "+last.week:"—");set("outcome",last?last.winner_count+" matching NFT(s)":"No settled number draw");
    set("payout-status",d.payout?"Automatic payouts: "+d.payout.processed+" / "+d.payout.winner_count:d.status.pending_draw?"Awaiting verified Drand result":"");
    const rows=d.history.map(draw=>{const tr=node("tr");for(const v of [draw.week,draw.numbers.join(" · "),draw.winner_count,units(draw.share_amp),units(uint(draw.pot_amp)-uint(draw.paid_amp)),draw.target_round])tr.append(node("td",v));return tr});
    if(!rows.length){const tr=node("tr"),td=node("td","No settled draws","muted");td.colSpan=6;tr.append(td);rows.push(tr)}
    $("history").replaceChildren(...rows);set("chain-status","Phoenix-1 · On-chain read-only · "+new Date(d.blockTime).toISOString().slice(11,19)+" UTC");
  }
  function clearPrivate(message){privateNext=null;exitNext=null;$("more-exits").hidden=true;$("more-passes").hidden=true;set("amp-wallet","—");$("passes").replaceChildren();$("exits").replaceChildren();set("nft-status",message)}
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
    if(!account){clearPrivate("Connect wallet to read your NFTs and redemptions.");return}
    if(!reader.configured()){clearPrivate("Waiting for verified contract deployment.");return}
    if(!append)clearPrivate("Reading wallet data…");
    privateBusy=true;$("more-passes").disabled=true;
    try{
      const data=await reader.walletData(account,append?privateNext:null);
      if(id!==privateGeneration||owner!==account)return;
      if(!append)$("passes").replaceChildren();
      for(const pass of data.passes){const div=node("div",undefined,"pass"),label=node("strong","Pass #"+pass.id),nums=node("div",undefined,"balls");balls(nums,pass.numbers);const btn=node("button","Burn");btn.disabled=true;div.append(label,nums,btn);$("passes").append(div)}
      set("amp-wallet",units(data.amp)+" ampLUNA");set("nft-status",data.passes.length||append?"Read-only NFT data":"No active NFTs");
      if(!append){renderExits(data.exits,false);exitNext=data.nextExit;$("more-exits").hidden=exitNext===null;}
      privateNext=data.next;$("more-passes").hidden=!privateNext;
    }catch(e){if(id===privateGeneration)clearPrivate("Wallet contract data unavailable. Refresh to retry.")}
    finally{if(id===privateGeneration){privateBusy=false;$("more-passes").disabled=false}}
  }
  async function refresh(){
    if(loading)return;loading=true;const id=++generation;
    try{if(!reader.configured()){blankPublic("Phoenix-1 · Awaiting verified contract addresses");return}const d=await reader.publicData();if(id===generation)renderPublic(d)}
    catch(e){if(id===generation)blankPublic("Phoenix-1 contract data unavailable · Refresh to retry")}
    finally{loading=false}
  }
  $("chain-refresh").onclick=()=>{refresh();if(!privateBusy)refreshPrivate()};
  $("more-passes").onclick=()=>{if(privateNext&&!privateBusy)refreshPrivate(true)};
  $("more-exits").onclick=moreExits;
  blankPublic("Phoenix-1 · Awaiting verified contract addresses");refresh();
  win.setInterval(refresh,30000);win.setInterval(tick,1000);
  return {setOwner(address){owner=address||null;privateBusy=false;refreshPrivate()},refresh};
}
root.HunterChain=Object.freeze({DEPLOYMENT,makeReader,mount,units,terraAddress,encode});
})(typeof window==="undefined"?globalThis:window);
