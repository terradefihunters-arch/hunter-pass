//! Hunter Pass — a from-scratch, no-real-funds review contract.
//! The existing header and VDF verifiers are deliberately reused, not replaced
//! by an admin, an RPC response, a test proof, or a caller-chosen hash.
use cosmwasm_std::{
    coin, entry_point, from_json, to_json_binary, Addr, BankMsg, Binary, CosmosMsg,
    Deps, DepsMut, DistributionMsg, Empty, Env, MessageInfo, Order, Reply, Response,
    StakingMsg, StdError, StdResult, SubMsg, Uint128, WasmMsg,
};
use cw721::Cw721Query;
use cw721_base::{Cw721Contract, ExecuteMsg as NftMsg};
use cw_storage_plus::{Bound, Item, Map};
use serde::{Deserialize, Serialize};
use tendermint::block::Header;

mod terra_headers;
mod vdf;
use terra_headers::HeaderProof;

const DAY: u64 = 86_400;
const WEEK: u64 = 7 * DAY;
const BEFORE: u64 = 7_200;
const AFTER: u64 = 14_400;
const ENTRY: u128 = 100_000_000;
const EXIT: u128 = 90_000_000;
const DENOM: &str = "uluna";
// This first review version bounds full-table snapshots and payouts.
pub const MAX_PASSES: u64 = 16;

fn err(text: &str) -> StdError { StdError::generic_err(text) }
fn require(ok: bool, text: &str) -> StdResult<()> {
    if ok { Ok(()) } else { Err(err(text)) }
}
fn sunday(now: u64) -> u64 {
    let day = now / DAY;
    (day + (7 - (day + 4) % 7) % 7) * DAY + 18 * 3600
}
fn next_cutoff(now: u64) -> u64 {
    let cutoff = sunday(now) - BEFORE;
    if now < cutoff { cutoff } else { cutoff + WEEK }
}
fn entries_open(now: u64) -> StdResult<()> {
    let today = now / DAY;
    require((today + 4) % 7 != 0 || !(18 * 3600 - BEFORE..18 * 3600 + AFTER).contains(&(now % DAY)),
        "Mint and transfers closed Sunday 16:00–22:00 UTC")
}
fn numbers(mut n: [u8; 6]) -> StdResult<[u8; 6]> {
    n.sort_unstable();
    require(n[0] >= 1 && n[5] <= 53 && n.windows(2).all(|x| x[0] != x[1]),
        "Choose six distinct numbers from 1 to 53")?;
    Ok(n)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnchorBlock { pub height: u64, pub time: u64, pub hash: Binary }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrawAnchor { pub scheduled_at: u64, pub prior_height: u64, pub prior_time: u64, pub blocks: [AnchorBlock; 3] }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Init {
    pub validator: String, pub fee_wallet: String,
    pub eris_hub: String, pub amp_token: String,
    pub trusted_header: Header,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Execute {
    Mint { numbers: [u8; 6] },
    TransferNft { token_id: String, recipient: String },
    DonateAndStake {},
    Burn { id: u64 },
    Unbond {},
    Claim { id: u64 },
    Harvest {},
    Convert {},
    Receive(cw20::Cw20ReceiveMsg),
    AdvanceHeader { proof: Box<HeaderProof> },
    Anchor { proof: Box<HeaderProof>, predecessors: Box<[Header; 3]> },
    Settle { output: Binary, proof: Vec<Binary> },
    UpdateFeeWallet { fee_wallet: String },
    Redelegate { validator: String },
    CheckImmutable {},
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Query {
    Status {}, Config {}, Draw { week: u64 }, Pass { id: u64 }, Exit { id: u64 }, Checkpoint {},
    OwnerOf { token_id: String, include_expired: Option<bool> },
    NftInfo { token_id: String },
    Tokens { owner: String, start_after: Option<String>, limit: Option<u32> },
    NumTokens {}, ContractInfo {},
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Config { admin: Addr, validator: String, fee_wallet: Addr, eris_hub: Addr, amp_token: Addr }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Ledger { last_id: u64, week: u64, cutoff: u64, rewards: Uint128, jackpot: Uint128, due_principal: Uint128, last_batch: Option<u64> }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Pass { numbers: [u8; 6], owner: Option<Addr> }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Exit { owner: Addr, queued: u64, due: Option<u64> }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Challenge { anchor: DrawAnchor, seed: Binary, steps: u64, pot: Uint128 }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ResultRow { numbers: [u8; 6], winners: Vec<(u64, Addr)>, share: Uint128, height: u64 }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Eris { Bond { receiver: Option<String> } }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Donation { DonateJackpot {} }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum Callback {
    Stake { balance_after_spend: Uint128 },
    Bond { native_after: Uint128, token_before: Uint128 },
}
const CFG: Item<Config> = Item::new("config");
const STATE: Item<Ledger> = Item::new("ledger");
const CHECKPOINT: Item<Header> = Item::new("header");
const CHALLENGE: Item<Challenge> = Item::new("challenge");
const PASS: Map<u64, Pass> = Map::new("pass");
const OWNER_HISTORY: Map<(u64, u64), Option<Addr>> = Map::new("owner_at");
const EXITS: Map<u64, Exit> = Map::new("exit");
const BATCHES: Map<u64, ()> = Map::new("batches");
const DRAWS: Map<u64, ResultRow> = Map::new("draw");
const CALLBACK: Item<Callback> = Item::new("callback");

type Nfts = Cw721Contract<'static, Option<[u8; 6]>, Empty, Empty, Empty>;
fn nft() -> Nfts { Nfts::default() }
fn native(d: Deps, e: &Env) -> StdResult<Uint128> { Ok(d.querier.query_balance(&e.contract.address, DENOM)?.amount) }
fn amp(d: Deps, e: &Env, c: &Config) -> StdResult<Uint128> {
    let r: cw20::BalanceResponse = d.querier.query_wasm_smart(&c.amp_token, &cw20::Cw20QueryMsg::Balance { address: e.contract.address.to_string() })?;
    Ok(r.balance)
}
fn send_amp(c: &Config, to: &Addr, amount: Uint128) -> StdResult<WasmMsg> {
    Ok(WasmMsg::Execute { contract_addr: c.amp_token.to_string(),
        msg: to_json_binary(&cw20::Cw20ExecuteMsg::Transfer { recipient: to.to_string(), amount })?, funds: vec![] })
}
fn validate_validator(d: Deps, value: &str) -> StdResult<()> {
    require(d.querier.query_validator(value)?.is_some(), "Unknown staking validator")
}
// At the point a batch is sent, it is not yet liquid. Matured principal is
// protected from conversion and spending even if the chain delivered less.
fn mature(d: &mut dyn cosmwasm_std::Storage, l: &mut Ledger, now: u64) -> StdResult<()> {
    let dates: Vec<_> = BATCHES.keys(d, None, Some(Bound::inclusive(now)), Order::Ascending).collect::<StdResult<_>>()?;
    let exits: Vec<_> = EXITS.range(d, None, None, Order::Ascending).collect::<StdResult<_>>()?;
    for date in dates {
        let count = exits.iter().filter(|(_, x)| x.due == Some(date)).count() as u128;
        l.due_principal = l.due_principal.checked_add(Uint128::new(count * EXIT))?;
        BATCHES.remove(d, date);
    }
    Ok(())
}
fn stake_action(d: DepsMut, e: &Env, l: &Ledger, fee: u128, action: CosmosMsg) -> StdResult<Response> {
    let balance = native(d.as_ref(), e)?.checked_sub(Uint128::new(fee))?;
    require(balance >= l.rewards.checked_add(l.due_principal)?, "Principal or reward reserve is short")?;
    CALLBACK.save(d.storage, &Callback::Stake { balance_after_spend: balance })?;
    // The staking module can pay rewards implicitly during staking mutations.
    // Only the net positive change within this atomic submessage is booked.
    Ok(Response::new().add_submessage(SubMsg::reply_on_success(action, 1)))
}

#[entry_point]
pub fn instantiate(mut d: DepsMut, e: Env, i: MessageInfo, m: Init) -> StdResult<Response> {
    require(e.block.chain_id == "hunter-pass-local", "Review build: local chain only")?;
    require(i.funds.is_empty(), "No instantiate funds")?;
    validate_validator(d.as_ref(), &m.validator)?;
    let c = Config { admin: i.sender.clone(), validator: m.validator,
        fee_wallet: d.api.addr_validate(&m.fee_wallet)?,
        eris_hub: d.api.addr_validate(&m.eris_hub)?, amp_token: d.api.addr_validate(&m.amp_token)? };
    require(c.fee_wallet != e.contract.address && c.eris_hub != e.contract.address && c.amp_token != e.contract.address
        && c.eris_hub != c.amp_token, "Invalid external addresses")?;
    let minter: Option<cw20::MinterResponse> = d.querier.query_wasm_smart(&c.amp_token, &cw20::Cw20QueryMsg::Minter {})?;
    require(minter.map(|m| m.minter).as_deref() == Some(c.eris_hub.as_str()), "Hub must be amp token minter")?;
    let cutoff = next_cutoff(e.block.time.seconds());
    terra_headers::check_checkpoint(&e, &m.trusted_header, cutoff)?;
    CFG.save(d.storage, &c)?;
    CHECKPOINT.save(d.storage, &m.trusted_header)?;
    STATE.save(d.storage, &Ledger { last_id: 0, week: 1, cutoff, rewards: Uint128::zero(),
        jackpot: Uint128::zero(), due_principal: Uint128::zero(), last_batch: None })?;
    nft().instantiate(d.branch(), e.clone(), i, cw721_base::InstantiateMsg {
        name: "Hunter Pass".into(), symbol: "HPASS".into(), minter: e.contract.address.to_string(),
    }).map_err(|x| err(&x.to_string()))?;
    Ok(Response::new().add_message(WasmMsg::Execute { contract_addr: e.contract.address.to_string(),
        msg: to_json_binary(&Execute::CheckImmutable {})?, funds: vec![] }))
}

#[entry_point]
pub fn execute(mut d: DepsMut, e: Env, i: MessageInfo, m: Execute) -> StdResult<Response> {
    require(e.block.chain_id == "hunter-pass-local", "Review build: local chain only")?;
    require(!CALLBACK.exists(d.storage), "Nested operation is forbidden")?;
    let now = e.block.time.seconds();
    let mut l = STATE.load(d.storage)?;
    let mut c = CFG.load(d.storage)?;
    if !matches!(m, Execute::Mint { .. } | Execute::DonateAndStake {}) { require(i.funds.is_empty(), "Unexpected native funds")?; }
    let r = match m {
        Execute::CheckImmutable {} => {
            require(i.sender == e.contract.address, "Self-check only")?;
            require(d.querier.query_wasm_contract_info(&e.contract.address)?.admin.is_none(), "No migration admin allowed")?;
            Response::new()
        }
        Execute::Mint { numbers: chosen } => {
            entries_open(now)?;
            require(i.funds == [coin(ENTRY, DENOM)], "Mint requires exactly 100 LUNA")?;
            require(l.last_id < MAX_PASSES, "Review NFT cap reached")?;
            let chosen = numbers(chosen)?;
            l.last_id += 1;
            PASS.save(d.storage, l.last_id, &Pass { numbers: chosen, owner: Some(i.sender.clone()) })?;
            OWNER_HISTORY.save(d.storage, (l.last_id, now), &Some(i.sender.clone()))?;
            nft().mint(d.branch(), MessageInfo { sender: e.contract.address.clone(), funds: vec![] },
                l.last_id.to_string(), i.sender.to_string(), None, Some(chosen)).map_err(|x| err(&x.to_string()))?;
            mature(d.storage, &mut l, now)?;
            STATE.save(d.storage, &l)?;
            return stake_action(d, &e, &l, ENTRY, StakingMsg::Delegate { validator: c.validator.clone(), amount: coin(ENTRY, DENOM) }.into())
                .map(|r| r.add_attribute("action", "mint").add_attribute("id", l.last_id.to_string()));
        }
        Execute::DonateAndStake {} => {
            require(i.funds.len() == 1 && i.funds[0].denom == DENOM && !i.funds[0].amount.is_zero(), "Send only a positive LUNA donation")?;
            let amount = i.funds[0].clone();
            mature(d.storage, &mut l, now)?;
            STATE.save(d.storage, &l)?;
            return stake_action(d, &e, &l, amount.amount.u128(), StakingMsg::Delegate { validator: c.validator.clone(), amount }.into())
                .map(|r| r.add_attribute("action", "donate_and_stake"));
        }
        Execute::TransferNft { token_id, recipient } => {
            entries_open(now)?;
            let id = token_id.parse::<u64>().map_err(|_| err("Invalid NFT ID"))?;
            require(id.to_string() == token_id, "Noncanonical NFT ID")?;
            let to = d.api.addr_validate(&recipient)?;
            require(to != e.contract.address, "Cannot transfer to the protocol")?;
            let mut pass = PASS.load(d.storage, id)?;
            require(pass.owner.as_ref() == Some(&i.sender), "Not pass owner")?;
            nft().execute(d.branch(), e.clone(), i, NftMsg::TransferNft { recipient: to.to_string(), token_id: id.to_string() }).map_err(|x| err(&x.to_string()))?;
            pass.owner = Some(to.clone());
            PASS.save(d.storage, id, &pass)?;
            OWNER_HISTORY.save(d.storage, (id, now), &Some(to))?;
            Response::new().add_attribute("action", "transfer")
        }
        Execute::Burn { id } => {
            let mut pass = PASS.load(d.storage, id)?;
            require(pass.owner.as_ref() == Some(&i.sender), "Not pass owner")?;
            nft().execute(d.branch(), e.clone(), i.clone(), NftMsg::Burn { token_id: id.to_string() }).map_err(|x| err(&x.to_string()))?;
            pass.owner = None;
            PASS.save(d.storage, id, &pass)?;
            OWNER_HISTORY.save(d.storage, (id, now), &None)?;
            EXITS.save(d.storage, id, &Exit { owner: i.sender, queued: now, due: None })?;
            Response::new().add_attribute("action", "burn")
        }
        Execute::Unbond {} => {
            mature(d.storage, &mut l, now)?;
            require(l.last_batch.map_or(true, |t| now >= t + 3 * DAY), "Minimum three days between batches")?;
            require(BATCHES.keys(d.storage, None, None, Order::Ascending).take(7).count() < 7, "Too many unbonding batches")?;
            let exits = EXITS.range(d.storage, None, None, Order::Ascending).collect::<StdResult<Vec<_>>>()?;
            let due = now + 21 * DAY;
            let mut count = 0;
            for (id, mut x) in exits {
                if x.due.is_none() && now >= x.queued + 4 * DAY {
                    count += 1;
                    x.due = Some(due);
                    EXITS.save(d.storage, id, &x)?;
                }
            }
            require(count > 0, "No due exits")?;
            BATCHES.save(d.storage, due, &())?;
            l.last_batch = Some(now);
            STATE.save(d.storage, &l)?;
            return stake_action(d, &e, &l, 0, StakingMsg::Undelegate { validator: c.validator.clone(), amount: coin(EXIT * count, DENOM) }.into())
                .map(|r| r.add_attribute("action", "unbond"));
        }
        Execute::Claim { id } => {
            let x = EXITS.load(d.storage, id)?;
            require(x.owner == i.sender && x.due.is_some_and(|due| now >= due), "Exit is not claimable by sender")?;
            mature(d.storage, &mut l, now)?;
            require(native(d.as_ref(), &e)? >= l.due_principal.checked_add(l.rewards)?, "Principal or reward reserve is short")?;
            l.due_principal = l.due_principal.checked_sub(Uint128::new(EXIT))?;
            EXITS.remove(d.storage, id);
            Response::new().add_message(BankMsg::Send { to_address: i.sender.to_string(), amount: vec![coin(EXIT, DENOM)] })
        }
        Execute::UpdateFeeWallet { fee_wallet } => {
            require(i.sender == c.admin, "Only admin may change fee wallet")?;
            let wallet = d.api.addr_validate(&fee_wallet)?;
            require(wallet != e.contract.address, "Invalid fee wallet")?;
            let old = std::mem::replace(&mut c.fee_wallet, wallet);
            CFG.save(d.storage, &c)?;
            Response::new().add_attribute("action", "update_fee_wallet")
                .add_attribute("old_fee_wallet", old).add_attribute("new_fee_wallet", c.fee_wallet)
        }
        Execute::Redelegate { validator } => {
            require(i.sender == c.admin && validator != c.validator, "Only admin may change validator")?;
            validate_validator(d.as_ref(), &validator)?;
            let amount = d.querier.query_delegation(&e.contract.address, &c.validator)?
                .ok_or_else(|| err("No bonded stake"))?.amount;
            let old = c.validator;
            c.validator = validator.clone();
            CFG.save(d.storage, &c)?;
            mature(d.storage, &mut l, now)?;
            STATE.save(d.storage, &l)?;
            return stake_action(d, &e, &l, 0, StakingMsg::Redelegate { src_validator: old, dst_validator: validator, amount }.into());
        }
        Execute::Harvest {} => {
            mature(d.storage, &mut l, now)?;
            STATE.save(d.storage, &l)?;
            require(d.querier.query_delegation(&e.contract.address, &c.validator)?.is_some(), "No delegation")?;
            return stake_action(d, &e, &l, 0, DistributionMsg::WithdrawDelegatorReward { validator: c.validator.clone() }.into());
        }
        Execute::Convert {} => {
            require(!l.rewards.is_zero(), "No verified rewards")?;
            mature(d.storage, &mut l, now)?;
            let before = native(d.as_ref(), &e)?;
            let after = before.checked_sub(l.rewards)?;
            require(after >= l.due_principal, "Matured principal is protected")?;
            let token_before = amp(d.as_ref(), &e, &c)?;
            CALLBACK.save(d.storage, &Callback::Bond { native_after: after, token_before })?;
            Response::new().add_submessage(SubMsg::reply_on_success(WasmMsg::Execute {
                contract_addr: c.eris_hub.to_string(),
                msg: to_json_binary(&Eris::Bond { receiver: Some(e.contract.address.to_string()) })?,
                funds: vec![coin(l.rewards.u128(), DENOM)],
            }, 2))
        }
        Execute::Receive(data) => {
            require(i.sender == c.amp_token && !data.amount.is_zero(), "Only the configured ampLUNA token can donate")?;
            let Donation::DonateJackpot {} = from_json(data.msg)?;
            l.jackpot = l.jackpot.checked_add(data.amount)?;
            require(amp(d.as_ref(), &e, &c)? >= l.jackpot, "Unfunded donation")?;
            Response::new().add_attribute("action", "donate_jackpot")
        }
        Execute::AdvanceHeader { proof } => {
            let h = &proof.signed_header.header;
            let boundary = if CHALLENGE.exists(d.storage) { l.cutoff + WEEK } else { l.cutoff };
            require(terra_headers::seconds(h)? < boundary, "Checkpoint cannot overtake next draw")?;
            terra_headers::verify_update(&e, &CHECKPOINT.load(d.storage)?, &proof)?;
            CHECKPOINT.save(d.storage, h)?;
            Response::new().add_attribute("action", "advance_header")
        }
        Execute::Anchor { proof, predecessors } => {
            require(!CHALLENGE.exists(d.storage), "Draw already anchored")?;
            let h = &proof.signed_header.header;
            let anchor = terra_headers::draw_anchor(&e, l.cutoff, l.cutoff + BEFORE, &predecessors, h)?;
            terra_headers::verify_update(&e, &CHECKPOINT.load(d.storage)?, &proof)?;
            CHECKPOINT.save(d.storage, h)?;
            let seed = Binary::from(block_seed(&e, l.week, &anchor).to_vec());
            CHALLENGE.save(d.storage, &Challenge { anchor, seed, steps: vdf::STEPS, pot: l.jackpot })?;
            Response::new().add_attribute("action", "anchor")
        }
        Execute::Settle { output, proof } => {
            let challenge = CHALLENGE.load(d.storage)?;
            require(now >= l.cutoff + BEFORE, "Settlement opens at 18:00 UTC")?;
            let seed = vdf::verify(challenge.seed.as_slice(), &output, &proof)?;
            let selected = sample_six(seed)?;
            let out = pay(d.as_ref(), &e, &c, &mut l, challenge.pot, selected)?;
            DRAWS.save(d.storage, l.week, &out.1)?;
            // Do not pick replacement blocks. If a round runs late, skip the
            // cutoffs already elapsed when settling; reopen entries as usual.
            l.week += 1;
            l.cutoff = next_cutoff(now);
            CHALLENGE.remove(d.storage);
            out.0
        }
    };
    STATE.save(d.storage, &l)?;
    Ok(r)
}

#[entry_point]
pub fn reply(d: DepsMut, e: Env, m: Reply) -> StdResult<Response> {
    let mut l = STATE.load(d.storage)?;
    let c = CFG.load(d.storage)?;
    let mut r = Response::new();
    match (m.id, CALLBACK.load(d.storage)?) {
        (1, Callback::Stake { balance_after_spend }) => {
            let delta = native(d.as_ref(), &e)?.checked_sub(balance_after_spend)?;
            l.rewards = l.rewards.checked_add(delta)?;
        }
        (2, Callback::Bond { native_after, token_before }) => {
            require(native(d.as_ref(), &e)? == native_after, "Unexpected native balance after conversion")?;
            let minted = amp(d.as_ref(), &e, &c)?.checked_sub(token_before)?;
            require(!minted.is_zero(), "Conversion minted no ampLUNA")?;
            let fee = minted.multiply_ratio(1u128, 10u128);
            l.jackpot = l.jackpot.checked_add(minted.checked_sub(fee)?)?;
            l.rewards = Uint128::zero();
            if !fee.is_zero() { r = r.add_message(send_amp(&c, &c.fee_wallet, fee)?); }
        }
        _ => return Err(err("Unexpected reply")),
    }
    STATE.save(d.storage, &l)?;
    CALLBACK.remove(d.storage);
    Ok(r)
}

fn pay(d: Deps, e: &Env, c: &Config, l: &mut Ledger, pot: Uint128, chosen: [u8; 6]) -> StdResult<(Response, ResultRow)> {
    let mut winners = Vec::new();
    for row in PASS.range(d.storage, None, None, Order::Ascending) {
        let (id, p) = row?;
        if p.numbers != chosen { continue; }
        if let Some((_, Some(owner))) = OWNER_HISTORY.prefix(id)
            .range(d.storage, None, Some(Bound::exclusive(l.cutoff)), Order::Descending).next().transpose()? {
            winners.push((id, owner));
        }
    }
    require(amp(d, e, c)? >= l.jackpot, "Jackpot is underfunded")?;
    let share = if winners.is_empty() { Uint128::zero() } else { Uint128::new(pot.u128() / winners.len() as u128) };
    let mut r = Response::new().add_attribute("action", "settle");
    for (id, owner) in &winners {
        if !share.is_zero() {
            l.jackpot = l.jackpot.checked_sub(share)?;
            r = r.add_message(send_amp(c, owner, share)?);
        }
        r = r.add_event(cosmwasm_std::Event::new("hunter_winner")
            .add_attribute("token_id", id.to_string()).add_attribute("owner", owner.to_string()));
    }
    Ok((r, ResultRow { numbers: chosen, winners, share, height: e.block.height }))
}

#[entry_point]
pub fn query(d: Deps, e: Env, q: Query) -> StdResult<Binary> {
    match q {
        Query::Status {} => to_json_binary(&(STATE.load(d.storage)?, CHALLENGE.may_load(d.storage)?, nft().num_tokens(d)?.count)),
        Query::Config {} => to_json_binary(&CFG.load(d.storage)?),
        Query::Pass { id } => to_json_binary(&PASS.load(d.storage, id)?),
        Query::Exit { id } => to_json_binary(&EXITS.may_load(d.storage, id)?),
        Query::Draw { week } => to_json_binary(&DRAWS.may_load(d.storage, week)?),
        Query::Checkpoint {} => to_json_binary(&CHECKPOINT.load(d.storage)?),
        Query::OwnerOf { token_id, include_expired } => to_json_binary(&nft().owner_of(d, e, token_id, include_expired.unwrap_or(false))?),
        Query::NftInfo { token_id } => to_json_binary(&nft().nft_info(d, token_id)?),
        Query::Tokens { owner, start_after, limit } => to_json_binary(&nft().tokens(d, owner, start_after, limit)?),
        Query::NumTokens {} => to_json_binary(&nft().num_tokens(d)?),
        Query::ContractInfo {} => to_json_binary(&nft().contract_info(d)?),
    }
}
fn block_seed(env: &Env, week: u64, anchor: &DrawAnchor) -> [u8;32] {
    let mut bytes=b"HunterPass/block-vdf/v4".to_vec();
    for field in [env.block.chain_id.as_bytes(), env.contract.address.as_bytes()] {
        bytes.extend_from_slice(&(field.len() as u64).to_be_bytes());
        bytes.extend_from_slice(field);
    }
    for value in [week,anchor.scheduled_at,anchor.prior_height] {
        bytes.extend_from_slice(&value.to_be_bytes());
    }
    for block in &anchor.blocks {
        bytes.extend_from_slice(&block.height.to_be_bytes());
        bytes.extend_from_slice(block.hash.as_slice());
    }
    vdf::hash(&bytes)
}
fn uniform_index(seed: [u8; 32], count: usize) -> StdResult<usize> {
    let n = u64::try_from(count)
        .map_err(|_| StdError::generic_err("Too many active passes."))?;
    if n == 0 {
        return Err(StdError::generic_err("No active passes."));
    }
    let cutoff = u64::MAX - (u64::MAX % n);
    let mut candidate_seed = seed;
    for attempt in 0u8..32 {
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(&candidate_seed[..8]);
        let candidate = u64::from_be_bytes(bytes);
        if candidate < cutoff {
            return Ok((candidate % n) as usize);
        }
        let mut material = Vec::with_capacity(33);
        material.extend_from_slice(&candidate_seed);
        material.push(attempt);
        candidate_seed = vdf::hash(&material);
    }
    Err(StdError::generic_err("Uniform index sampling did not converge."))
}

fn sample_six(seed: [u8; 32]) -> StdResult<[u8; 6]> {
    let mut pool: Vec<u8> = (1..=53).collect();
    let mut result = [0u8; 6];
    for i in 0..6 {
        let mut material = seed.to_vec();
        material.extend_from_slice(b"HUNTER-PASS-6-53");
        material.push(i as u8);
        let j = uniform_index(vdf::hash(&material), pool.len())?;
        result[i] = pool.swap_remove(j);
    }
    numbers(result)
}

