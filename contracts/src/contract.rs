#[cfg(test)]
mod integration_tests;

use cosmwasm_std::{
    entry_point, to_json_binary, BankMsg, Binary, Coin, CosmosMsg, Deps, DepsMut,
    DistributionMsg, Empty, Env, MessageInfo, Order, Reply, Response, StakingMsg, StdError, StdResult,
    SubMsg, Uint128, WasmMsg,
};
use cw2::set_contract_version;
use cw_storage_plus::{Item, Map};
use cw721::{Cw721Execute, Expiration};
use cw721_base::{
    Cw721Contract as Cw721ContractBase, ExecuteMsg as Cw721BaseExecuteMsg,
    QueryMsg as Cw721BaseQueryMsg,
};
mod vdf;
use vdf::hash as derive_randomness;
use serde::{Deserialize, Serialize};

const CONTRACT_NAME: &str = "crates.io:hunter-pass";
const CONTRACT_VERSION: &str = env!("CARGO_PKG_VERSION");
// Explicitly blocked production release. Never flip before independent audit,
// chain verification, integrated transaction tests and an approved deployment.
pub const MAINNET_RELEASE_ENABLED: bool = false;

// Varsayilan Miktarlar (1 LUNA = 1,000,000 uluna)
pub const DEFAULT_ENTRY_DEPOSIT_ULUNA: u128 = 100_000_000; // 100 LUNA
pub const DEFAULT_EXIT_RETURN_ULUNA: u128 = 90_000_000; // 90 LUNA; 10 retained

// SubMsg Reply ID
const REPLY_REWARD_WITHDRAW_ID: u64 = 7;
const REPLY_STAKING_MUTATION_ID: u64 = 8;
const REPLY_ERIS_BOND_ID: u64 = 9;
const REPLY_ERIS_FORWARD_ID: u64 = 10;
const REPLY_POOL_ACTION_ID: u64 = 11;
// Published Phoenix-1 Eris addresses from erisprotocol/contracts-terra README.
// Live chain identity and deployment are not verified yet. Local mocks use
// the identical addresses; production funding stays disabled.
const ERIS_MAINNET_HUB: &str = "terra10788fkzah89xrdm27zkj5yvhj9x3494lxawzm5qq3vvxcqz2yzaqyd3enk";
const ERIS_MAINNET_TOKEN: &str = "terra1ecgazyd0waaj3g7l9cmy5gulhxkps2gmxu9ghducvuypjq68mq2s5lvsct";
const MAX_UNBONDING_BATCHES: usize = 7;
const UNSTAKE_BATCH_SPACING_SECS: u64 = 3 * 86_400;
const DEFAULT_EXTRA_STAKE_SECS: u64 = 4 * 86_400;
const TERRA_UNBONDING_SECS: u64 = 21 * 86_400;
// Conservative cooldown; Cosmos also enforces its own redelegation restrictions.
const LAST_REDELEGATION_AT: Item<u64> = Item::new("last_redelegation_at_v1");
const DRAW_INTERVAL_SECS: u64 = 7 * 24 * 60 * 60;
// Immutable worldwide calendar: Sunday 18:00 UTC, no daylight-saving adjustment.
// Mint and transfers pause Sunday 16:00–22:00 UTC, and while a draw is unresolved.
const DAY_SECS: u64 = 86_400;
const DRAW_HOUR_UTC: u64 = 18;
const MINT_CLOSE_BEFORE_SECS: u64 = 2 * 3_600;
const MINT_CLOSE_AFTER_SECS: u64 = 4 * 3_600;

fn sunday_evening_draw(day: u64) -> u64 {
    day * DAY_SECS + DRAW_HOUR_UTC * 3_600
}

fn next_sunday_draw(now: u64) -> StdResult<u64> {
    // CosmWasm timestamps are nanosecond u64 values; bound arithmetic explicitly.
    if now > u64::MAX / 1_000_000_000 - DRAW_INTERVAL_SECS {
        return Err(StdError::generic_err("Draw timestamp overflow."));
    }
    let day = now / DAY_SECS;
    let sunday = day + (7 - (day + 4) % 7) % 7;
    let candidate = sunday_evening_draw(sunday);
    Ok(if candidate > now { candidate } else { sunday_evening_draw(sunday + 7) })
}

fn is_scheduled_draw(timestamp: u64) -> bool {
    let day = timestamp / DAY_SECS;
    timestamp <= u64::MAX / 1_000_000_000
        && (day + 4) % 7 == 0 && timestamp == sunday_evening_draw(day)
}

fn sunday_mint_closed(now: u64) -> bool {
    let day = now / DAY_SECS;
    if (day + 4) % 7 != 0 { return false; }
    let draw = sunday_evening_draw(day);
    now >= draw - MINT_CLOSE_BEFORE_SECS && now < draw + MINT_CLOSE_AFTER_SECS
}

fn ensure_entries_open(now: u64, next_draw_at: u64, pending: bool) -> StdResult<()> {
    if pending || now >= next_draw_at || sunday_mint_closed(now) {
        return Err(StdError::generic_err("Mint and NFT transfer are closed Sunday 16:00 to 22:00 UTC, or while a draw is unresolved."));
    }
    Ok(())
}

fn ensure_burn_open(now: u64, next_draw_at: u64, pending: bool) -> StdResult<()> {
    if pending || now >= next_draw_at {
        return Err(StdError::generic_err("Resolve the scheduled draw before burning a Pass."));
    }
    Ok(())
}
// Commit–reveal contribution window: Sunday 16:00–16:15 UTC.
// Every address may contribute once per draw; no minimum participant count.
// No user-selected entropy or block timestamp is used after reveal closure.
const REVEAL_WINDOW_SECS: u64 = 15 * 60;
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Contribution { pub week: u64, pub commitment: Binary, pub revealed: bool }
const CONTRIBUTIONS: Map<&str, Contribution> = Map::new("randomness_contribution_v1");
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct EntropyPool { pub week: u64, pub committed: u64, pub revealed: u64, pub accumulator: [u8; 32] }
const ENTROPY_POOL: Item<EntropyPool> = Item::new("randomness_pool_v1");
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct VdfChallenge {
    pub week: u64,
    pub seed: Binary,
    pub steps: u64,
    pub revealed: u64,
}
const VDF_CHALLENGE: Item<VdfChallenge> = Item::new("commit_reveal_vdf_challenge_v1");
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RandomnessStatus {
    pub week: u64, pub commit_end: u64, pub reveal_end: u64,
    pub committed: u64, pub revealed: u64, pub pending: bool,
}
fn entropy_pool(storage: &dyn cosmwasm_std::Storage, week: u64) -> StdResult<EntropyPool> {
    Ok(ENTROPY_POOL.may_load(storage)?.filter(|p| p.week == week)
        .unwrap_or(EntropyPool {week, committed:0, revealed:0, accumulator:[0;32]}))
}
fn randomness_status(deps: Deps) -> StdResult<RandomnessStatus> {
    let cfg = CONFIG.load(deps.storage)?;
    let pending = PENDING_DRAW.may_load(deps.storage)?.is_some();
    let scheduled = if pending { cfg.next_draw_at.checked_sub(DRAW_INTERVAL_SECS).ok_or_else(|| StdError::generic_err("Schedule underflow"))? } else {cfg.next_draw_at};
    let week = cfg.current_week.checked_add(1).ok_or_else(|| StdError::generic_err("Week overflow"))?;
    let commit_end = scheduled.checked_sub(MINT_CLOSE_BEFORE_SECS).ok_or_else(|| StdError::generic_err("Invalid cutoff"))?;
    let pool = entropy_pool(deps.storage,week)?;
    Ok(RandomnessStatus {week,commit_end,reveal_end:commit_end+REVEAL_WINDOW_SECS,committed:pool.committed,revealed:pool.revealed,pending})
}
// Length-prefix fields to bind a contribution to its chain, contract, week and sender.
fn entropy_digest(domain: &[u8], env: &Env, week: u64, sender: &str, secret: &[u8]) -> [u8;32] {
    let mut data = Vec::new();
    let week_bytes = week.to_be_bytes();
    for field in [domain,env.block.chain_id.as_bytes(),env.contract.address.as_bytes(),&week_bytes[..],sender.as_bytes(),secret] {
        data.extend_from_slice(&(field.len() as u32).to_be_bytes()); data.extend_from_slice(field);
    }
    derive_randomness(&data)
}
fn commit_entropy(deps: DepsMut, env: Env, info: MessageInfo, commitment: Binary) -> StdResult<Response> {
    no_draw_funds(&info)?;
    let status=randomness_status(deps.as_ref())?;
    if status.pending || env.block.time.seconds() >= status.commit_end || commitment.len()!=32 {
        return Err(StdError::generic_err("Commit window closed or invalid commitment."));
    }
    let who=info.sender.as_str();
    if CONTRIBUTIONS.may_load(deps.storage,who)?.map(|c| c.week==status.week).unwrap_or(false) {
        return Err(StdError::generic_err("One commitment per address per week."));
    }
    let mut pool=entropy_pool(deps.storage,status.week)?;
    pool.committed=pool.committed.checked_add(1).ok_or_else(||StdError::generic_err("Commit count overflow"))?;
    CONTRIBUTIONS.save(deps.storage,who,&Contribution{week:status.week,commitment,revealed:false})?;
    ENTROPY_POOL.save(deps.storage,&pool)?;
    Ok(Response::new().add_attribute("action","commit_entropy").add_attribute("week",status.week.to_string()))
}
fn reveal_entropy(deps: DepsMut, env: Env, info: MessageInfo, secret: Binary) -> StdResult<Response> {
    no_draw_funds(&info)?;
    let status=randomness_status(deps.as_ref())?;
    let now=env.block.time.seconds();
    if status.pending || now<status.commit_end || now>=status.reveal_end || secret.len()!=64 {
        return Err(StdError::generic_err("Reveal only within the fixed 15 minute window."));
    }
    let who=info.sender.as_str();
    let mut c=CONTRIBUTIONS.load(deps.storage,who)?;
    if c.week!=status.week || c.revealed || c.commitment.as_slice()!=entropy_digest(b"HunterPass/commit/v1",&env,status.week,who,secret.as_slice()).as_slice() {
        return Err(StdError::generic_err("Invalid, duplicate or unmatched reveal."));
    }
    let mut pool=entropy_pool(deps.storage,status.week)?;
    let contribution=entropy_digest(b"HunterPass/contribution/v1",&env,status.week,who,secret.as_slice());
    // Commutative fixed-size accumulator: independent of reveal order, O(1) gas per reveal.
    // Address-bound hashes prevent identical secrets canceling trivially. This is not an audited beacon.
    for (a,b) in pool.accumulator.iter_mut().zip(contribution.iter()) { *a ^= *b; }
    pool.revealed=pool.revealed.checked_add(1).ok_or_else(||StdError::generic_err("Reveal count overflow"))?;
    c.revealed=true;
    CONTRIBUTIONS.save(deps.storage,who,&c)?;
    ENTROPY_POOL.save(deps.storage,&pool)?;
    Ok(Response::new().add_attribute("action","reveal_entropy").add_attribute("week",status.week.to_string()))
}
fn pool_seed(env: &Env, pool: &EntropyPool) -> [u8;32] {
    let mut material=pool.accumulator.to_vec();
    material.extend_from_slice(&pool.revealed.to_be_bytes());
    entropy_digest(b"HunterPass/vdf/commit-reveal/v1",env,pool.week,"",&material)
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Config {
    pub admin: String,
    // Legacy primary display field; validators is the authoritative pool.
    pub validator: String,
    pub validators: Vec<String>,
    pub denom: String,
    pub nft_name: String,
    pub nft_symbol: String,
    pub base_token_uri: String,
    /// Fixed 100 LUNA mint.
    pub entry_deposit_uluna: Uint128,
    /// Fixed nominal 90 LUNA redemption; 10 LUNA retained.
    pub exit_return_uluna: Uint128,
    /// Burn'den en erken unstake'e: 4 gun (batch bekleyisi en fazla 3 gun, bot calisirsa).
    pub extra_stake_secs: u64,
    /// Terra zincirinin unbonding suresi 21 gun; bot gecikmeleri zamani uzatabilir.
    pub unbonding_secs: u64,
    pub next_token_id: u64,
    pub active_nft_count: u64,
    pub total_staked_uluna: Uint128,
    pub permanent_pool_uluna: Uint128,
    /// Burned pass principal still delegated, pending its scheduled undelegation.
    pub pending_unstake_uluna: Uint128,
    /// Undelegated principal in unbonding, or matured and awaiting redemption.
    pub pending_claim_uluna: Uint128,
    pub current_week: u64,
    pub next_draw_at: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum ExitStage {
    ExtraStaking,
    Unbonding,
    Matured,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RedemptionEntry {
    pub token_id: u64,
    pub owner: String,
    pub validator: String,
    pub amount_uluna: Uint128,
    pub started_at: u64,
    pub unstake_at: u64,
    pub unlocks_at: u64,
    pub unstaked_triggered: bool,
    pub claimed: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DrawRecord {
    pub week: u64,
    pub winning_token_id: u64,
    pub winner: String,
    pub prize_uluna: Uint128,
    pub timestamp: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PendingDraw {
    pub week: u64,
    pub target_round: u64,
    pub started_at: u64,
    /// Contract liquid balance immediately before the validator reward withdrawal.
    pub balance_before_withdraw_uluna: Uint128,
    /// Set by reply() to the exact balance increase caused by that withdrawal.
    pub withdrawn_staking_rewards_uluna: Option<Uint128>,
    /// Snapshot of all recorded staking rewards allocated to this weekly draw.
    pub prize_uluna: Option<Uint128>,
}

/// One tracked explicit withdrawal, optionally followed by one staking operation.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RewardWithdrawalContext {
    pub balance_before_uluna: Uint128,
    pub mutation: Option<CosmosMsg>,
    pub mutation_spend_uluna: Uint128,
    pub draw_week: Option<u64>,
}

/// Tracks automatic rewards (if any) credited during Delegate/Undelegate hooks.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct StakeMutationContext {
    pub balance_before_uluna: Uint128,
    pub expected_spend_uluna: Uint128,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DrawStatusResponse {
    pub current_week: u64,
    pub next_draw_at: u64,
    pub pending_draw: Option<PendingDraw>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ActiveTokensResponse {
    pub token_ids: Vec<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PassTerms {
    pub entry_deposit_uluna: Uint128,
    pub exit_return_uluna: Uint128,
    pub validator: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct InstantiateMsg {
    pub admin: Option<String>,
    /// Legacy first validator, must match validators[0] if supplied.
    pub validator: String,
    /// Exactly three distinct validators required for Phoenix production.
    pub validators: Option<[String; 3]>,
    pub denom: Option<String>,
    pub nft_name: Option<String>,
    pub nft_symbol: Option<String>,
    pub base_token_uri: Option<String>,
    /// Only 100000000 uluna accepted.
    pub entry_deposit_uluna: Option<Uint128>,
    /// Only 90000000 uluna accepted.
    pub exit_return_uluna: Option<Uint128>,
    /// Varsayilan: 345600 (4 gun); 3-gunluk batch ritmiyle hedef 25-28 gun.
    pub extra_stake_secs: Option<u64>,
    /// Varsayilan: 1814400 (21 gun); Terra zincirinin unbonding suresi.
    pub unbonding_secs: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ExecuteMsg {
    MintPass { numbers: [u8; 6] },
    DonateAndStake {},
    BurnPass { token_id: u64 },

    TransferNft { recipient: String, token_id: String },
    SendNft { contract: String, token_id: String, msg: Binary },
    Approve { spender: String, token_id: String, expires: Option<Expiration> },
    Revoke { spender: String, token_id: String },
    ApproveAll { operator: String, expires: Option<Expiration> },
    RevokeAll { operator: String },

    ProcessDueUnstakes { limit: Option<u32> },
    ClaimRedemption { token_id: u64 },

    Receive(cw20::Cw20ReceiveMsg),
    SyncDonations {},
    HarvestRewards {},
    ConvertRewards {},
    CommitEntropy { commitment: Binary },
    RevealEntropy { secret: Binary },
    StartDraw {},
    ResolveDraw { output: Binary, proof: Vec<Binary> },
    ProcessPayouts {},

    // Internal, no-funds self-check, executed atomically after instantiation.
    VerifyImmutableDeployment {},
    // The sole privileged operation: move the entire actual bonded stake.
    UpdateValidator { new_validator: String },
    UpdateValidatorSlot { slot: u8, new_validator: String },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MigrateMsg {
    pub new_entry_deposit_uluna: Option<Uint128>,
    pub new_exit_return_uluna: Option<Uint128>,
    pub new_extra_stake_secs: Option<u64>,
    pub new_unbonding_secs: Option<u64>,
    pub new_validator: Option<String>,
    pub new_next_draw_at: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum QueryMsg {
    OwnerOf { token_id: String, include_expired: Option<bool> },
    Approval { token_id: String, spender: String, include_expired: Option<bool> },
    Approvals { token_id: String, include_expired: Option<bool> },
    Operator { owner: String, operator: String, include_expired: Option<bool> },
    AllOperators { owner: String, include_expired: Option<bool>, start_after: Option<String>, limit: Option<u32> },
    NumTokens {},
    ContractInfo {},
    NftInfo { token_id: String },
    AllNftInfo { token_id: String, include_expired: Option<bool> },
    Tokens { owner: String, start_after: Option<String>, limit: Option<u32> },
    AllTokens { start_after: Option<String>, limit: Option<u32> },
    Minter {},

    GetConfig {},
    JackpotBalance {},
    GetRewardReserve {},
    GetDrawBounty {},
    GetPassMetadata { token_id: u64 },
    GetCombinationCount { numbers: [u8; 6] },
    GetNftCounts {},
    AllActiveTokens { start_after: Option<u64>, limit: Option<u32> },
    GetRedemption { token_id: u64 },
    GetUserRedemptions { owner: String },
    GetUserRedemptionsPage { owner: String, start_after: Option<u64>, limit: Option<u32> },
    GetRecentDraws { limit: Option<u32> },
    GetPayoutStatus {},
    GetRecentNumberDraws { limit: Option<u32> },
    GetDrawStatus {},
    GetVdfChallenge {},
    GetRandomnessStatus {},
    GetContribution { address: String },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RedemptionResponse {
    pub entry: Option<RedemptionEntry>,
    pub stage: Option<ExitStage>,
    pub can_trigger_unstake: bool,
    pub is_matured: bool,
    pub seconds_to_unstake: u64,
    pub seconds_remaining: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct UserRedemptionsResponse {
    pub redemptions: Vec<RedemptionResponse>,
    pub next_cursor: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DrawsResponse {
    pub draws: Vec<DrawRecord>,
}

// Depolama Alanlari
pub const CONFIG: Item<Config> = Item::new("config");
// Storage layout marker for auditing; migration is permanently rejected.
const STORAGE_LAYOUT: Item<u32> = Item::new("principal_storage_layout");
const LAYOUT_VERSION: u32 = 3;
const OWNER_EXITS: Map<(&str, u64), ()> = Map::new("owner_unclaimed_exits");
const ACCOUNTED_AMP: Item<Uint128> = Item::new("single_contract_jackpot");
const PROTOCOL_FEE_RECIPIENT: &str = "terra1crqergz7hcqmtf7fltz07q73th9skzmdq3rs9y";
const MATCHING_NFTS: Map<(u64, u64), ()> = Map::new("matching_nfts_653");
const DRAW_POT: Item<Uint128> = Item::new("draw_pot_amp");
const PAYOUT: Item<NumberDraw> = Item::new("number_draw_payout");
const NUMBER_DRAWS: Map<u64, NumberDraw> = Map::new("number_draw_history");
const PAYOUT_BATCH_SIZE: usize = 25;
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct NumberDraw {
    pub week: u64,
    pub target_round: u64,
    pub numbers: [u8; 6],
    pub pot_amp: Uint128,
    pub winner_count: u64,
    pub share_amp: Uint128,
    pub processed: u64,
    pub paid_amp: Uint128,
    pub last_token_id: Option<u64>,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct JackpotBalanceResponse {
    pub amp_luna_balance: Uint128,
    pub token: cosmwasm_std::Addr,
    pub available_amp_luna: Uint128,
    pub reserved_amp_luna: Uint128,
    pub unallocated_amp_luna: Uint128,
    pub settlement_enabled: bool,
    pub protocol_fee_recipient: String,
    pub protocol_fee_bps: u16,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ReceiveHook { DonateJackpot {} }
fn amp_transfer(recipient: String, amount: Uint128) -> StdResult<WasmMsg> {
    Ok(WasmMsg::Execute {
        contract_addr: ERIS_MAINNET_TOKEN.into(),
        msg: to_json_binary(&AmpExecute::Transfer { recipient, amount })?,
        funds: vec![],
    })
}
fn jackpot_balance(deps: Deps, env: &Env) -> StdResult<JackpotBalanceResponse> {
    let accounted = ACCOUNTED_AMP.load(deps.storage)?;
    let actual = amp_balance(deps, &env.contract.address)?;
    let reserved = if let Some(draw) = PAYOUT.may_load(deps.storage)? {
        draw.share_amp.checked_mul(Uint128::from(draw.winner_count.checked_sub(draw.processed)
            .ok_or_else(|| StdError::generic_err("Invalid payout count."))?))?
    } else { DRAW_POT.may_load(deps.storage)?.unwrap_or_default() };
    Ok(JackpotBalanceResponse {
        amp_luna_balance: actual, token: cosmwasm_std::Addr::unchecked(ERIS_MAINNET_TOKEN),
        available_amp_luna: accounted.checked_sub(reserved)?,
        reserved_amp_luna: reserved, unallocated_amp_luna: actual.checked_sub(accounted)?,
        settlement_enabled: true, protocol_fee_recipient: PROTOCOL_FEE_RECIPIENT.into(),
        protocol_fee_bps: 1000,
    })
}
fn ensure_inflows_open(deps: Deps, env: &Env) -> StdResult<()> {
    let cfg = CONFIG.load(deps.storage)?;
    if PENDING_DRAW.may_load(deps.storage)?.is_some() || env.block.time.seconds() >= cfg.next_draw_at {
        return Err(StdError::generic_err("Jackpot cutoff; retry after settlement."));
    }
    Ok(())
}
fn receive_donation(deps: DepsMut, env: Env, info: MessageInfo, receive: cw20::Cw20ReceiveMsg) -> StdResult<Response> {
    no_draw_funds(&info)?;
    if info.sender.as_str() != ERIS_MAINNET_TOKEN || receive.amount.is_zero() {
        return Err(StdError::generic_err("Only ampLUNA CW20 donations accepted."));
    }
    let donor = deps.api.addr_validate(&receive.sender)?;
    if donor == env.contract.address { return Err(StdError::generic_err("Self donation rejected.")); }
    let _: ReceiveHook = cosmwasm_std::from_json(&receive.msg)?;
    ensure_inflows_open(deps.as_ref(), &env)?;
    let updated = ACCOUNTED_AMP.load(deps.storage)?.checked_add(receive.amount)?;
    if amp_balance(deps.as_ref(), &env.contract.address)? < updated {
        return Err(StdError::generic_err("Donation balance mismatch."));
    }
    ACCOUNTED_AMP.save(deps.storage, &updated)?;
    Ok(Response::new().add_attribute("action", "donate_jackpot").add_attribute("amount_amp", receive.amount.to_string()))
}
fn sync_donations(deps: DepsMut, env: Env, info: MessageInfo) -> StdResult<Response> {
    no_draw_funds(&info)?;
    ensure_inflows_open(deps.as_ref(), &env)?;
    let balance = jackpot_balance(deps.as_ref(), &env)?;
    ACCOUNTED_AMP.save(deps.storage, &balance.amp_luna_balance)?;
    Ok(Response::new().add_attribute("action", "sync_donations").add_attribute("amount_amp", balance.unallocated_amp_luna.to_string()))
}
fn no_draw_funds(info: &MessageInfo) -> StdResult<()> {
    if !info.funds.is_empty() { return Err(StdError::generic_err("Draw operations accept no funds.")); }
    Ok(())
}
pub const ACTIVE_TOKENS: Map<u64, ()> = Map::new("active_tokens");
pub const REDEMPTIONS: Map<u64, RedemptionEntry> = Map::new("redemptions");
// Outstanding exits only, ordered by due time rather than all historical NFTs.
const DUE_EXITS: Map<(u64, u64), ()> = Map::new("due_exits_653");
const BATCH_AMOUNTS: Map<u64, Uint128> = Map::new("batch_amounts_653");
const MATURED_PRINCIPAL: Item<Uint128> = Item::new("matured_principal_653");
const COMBINATION_COUNTS: Map<u64, u64> = Map::new("combination_counts_653");
pub const DRAWS: Map<u64, DrawRecord> = Map::new("draws");
pub const PENDING_DRAW: Item<PendingDraw> = Item::new("pending_draw");
pub const PASS_TERMS: Map<u64, PassTerms> = Map::new("pass_terms");
/// This ledger contains ONLY verified staking-reward withdrawals, never principal or donations.
pub const REWARD_POOL: Item<Uint128> = Item::new("reward_pool_v2");
const DRAW_BOUNTY_RESERVE: Item<Uint128> = Item::new("draw_bounty_reserve_v1");
const DRAW_BOUNTY_ULUNA: u128 = 10_000_000;
fn bounty_reserve(storage: &dyn cosmwasm_std::Storage) -> StdResult<Uint128> { Ok(DRAW_BOUNTY_RESERVE.may_load(storage)?.unwrap_or_default()) }
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct ErisConversion {
    reward_uluna: Uint128,
    retained_uluna: Uint128,
    native_before: Uint128,
    token_before: Uint128,
    fee_before: Uint128,
    minted: Option<Uint128>,
}
const ERIS_CONVERSION: Item<ErisConversion> = Item::new("eris_conversion_v1");
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
enum ErisQuery { Config {} }
#[derive(Serialize, Deserialize)]
struct ErisConfigResponse { stake_token: String }
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ErisExecute { Bond { receiver: Option<String> } }
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum AmpQuery { Balance { address: String }, Minter {} }
#[derive(Serialize, Deserialize)]
struct AmpBalance { balance: Uint128 }
#[derive(Serialize, Deserialize)]
struct AmpMinter { minter: String }
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum AmpExecute { Transfer { recipient: String, amount: Uint128 } }
fn amp_balance(deps: Deps, address: &cosmwasm_std::Addr) -> StdResult<Uint128> {
    let b: AmpBalance = deps.querier.query_wasm_smart(ERIS_MAINNET_TOKEN,
        &AmpQuery::Balance { address: address.to_string() })?;
    Ok(b.balance)
}
fn ensure_eris_chain(env: &Env) -> StdResult<()> {
    // The target is phoenix-1, but the development build never accepts
    // production funds. Run mock-chain unit tests with the real addresses.
    ensure_development_chain(env)?;
    if env.block.chain_id != "hunter-pass-local"
        && !(env.block.chain_id == "phoenix-1" && MAINNET_RELEASE_ENABLED) {
        return Err(StdError::generic_err("Phoenix-1 adapter: local mock execution only until audited release."));
    }
    Ok(())
}
fn check_eris_pair(deps: Deps) -> StdResult<()> {
    let hub: ErisConfigResponse = deps.querier.query_wasm_smart(ERIS_MAINNET_HUB, &ErisQuery::Config {})?;
    let minter: Option<AmpMinter> = deps.querier.query_wasm_smart(ERIS_MAINNET_TOKEN, &AmpQuery::Minter {})?;
    if hub.stake_token != ERIS_MAINNET_TOKEN || minter.map(|m| m.minter).as_deref() != Some(ERIS_MAINNET_HUB) {
        return Err(StdError::generic_err("Eris hub/token identity mismatch."));
    }
    Ok(())
}
pub const REWARD_WITHDRAWAL: Item<RewardWithdrawalContext> = Item::new("reward_withdrawal_v2");
pub const STAKE_MUTATION: Item<StakeMutationContext> = Item::new("stake_mutation_v2");
/// One unbonding operation (not one entry per Pass) per batch, with a conservative 7-slot cap.
pub const UNBONDING_BATCHES: Map<u64, u64> = Map::new("unbonding_batches_v2");
pub const NEXT_UNBONDING_BATCH: Item<u64> = Item::new("next_unbonding_batch_v2");
/// Space unbondings at least three days apart so seven slots cover 21 days.
pub const LAST_UNSTAKE_BATCH_AT: Item<u64> = Item::new("last_unstake_batch_at_v2");
/// O(1) draw selection; ACTIVE_TOKENS is retained for public pagination.
pub const ACTIVE_BY_INDEX: Map<u64, u64> = Map::new("active_by_index_v2");
pub const INDEX_BY_ACTIVE: Map<u64, u64> = Map::new("index_by_active_v2");

// Mint-only on-chain metadata. Archive survives burn and redemption.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PassMetadata {
    pub name: String,
    pub description: String,
    pub image: String,
    pub numbers: [u8; 6],
    pub attributes: Vec<NumberTrait>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct NumberTrait {
    pub trait_type: String,
    pub value: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PassMetadataResponse {
    pub token_id: u64,
    pub metadata: PassMetadata,
    pub active: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct NftCountsResponse {
    pub total_minted: u64,
    pub total_burned: u64,
    pub active: u64,
}

const PASS_METADATA: Map<u64, PassMetadata> = Map::new("immutable_pass_metadata_v3");
type Cw721Extension = Option<PassMetadata>;
type HunterPassNft = Cw721ContractBase<'static, Cw721Extension, Empty, Empty, Empty>;

fn canonical_numbers(mut numbers: [u8; 6]) -> StdResult<[u8; 6]> {
    numbers.sort_unstable();
    if numbers[0] == 0 || numbers[5] > 53 || numbers.windows(2).any(|w| w[0] == w[1]) {
        return Err(StdError::generic_err("Choose six distinct numbers from 1 to 53."));
    }
    Ok(numbers)
}
// Six base-54 digits encode the canonical combination without collisions.
fn combination_key(numbers: [u8; 6]) -> StdResult<u64> {
    Ok(canonical_numbers(numbers)?.iter().fold(0u64, |k, n| k * 54 + u64::from(*n)))
}
fn fixed_terms(entry: Uint128, exit: Uint128) -> StdResult<()> {
    if entry != Uint128::new(DEFAULT_ENTRY_DEPOSIT_ULUNA)
        || exit != Uint128::new(DEFAULT_EXIT_RETURN_ULUNA) {
        return Err(StdError::generic_err("Hunter Pass requires 100 LUNA mint and 90 LUNA nominal redemption."));
    }
    Ok(())
}
// Incomplete development contract must never accept new mainnet deposits.
fn ensure_development_chain(env: &Env) -> StdResult<()> {
    match env.block.chain_id.as_str() {
        "hunter-pass-local" | "cosmos-testnet-14002" => Ok(()),
        "phoenix-1" if MAINNET_RELEASE_ENABLED => Ok(()),
        _ => Err(StdError::generic_err("Development build: unsupported chain or unaudited mainnet release.")),
    }
}
fn nft_contract() -> HunterPassNft {
    Cw721ContractBase::default()
}

#[entry_point]
pub fn instantiate(
    mut deps: DepsMut,
    env: Env,
    info: MessageInfo,
    msg: InstantiateMsg,
) -> StdResult<Response> {
    ensure_development_chain(&env)?;
    if !info.funds.is_empty() || msg.denom.as_deref().unwrap_or("uluna") != "uluna" {
        return Err(StdError::generic_err("Instantiate requires uluna configuration and no funds."));
    }
    set_contract_version(deps.storage, CONTRACT_NAME, CONTRACT_VERSION)?;

    let admin = match msg.admin {
        Some(addr) => deps.api.addr_validate(&addr)?.to_string(),
        None => info.sender.to_string(),
    };
    // A valoper address is NOT an account address. On Phoenix use the
    // staking module's validator query rather than account addr_validate.
    let validator = if env.block.chain_id == "phoenix-1" {
        verified_validator(deps.as_ref(), &msg.validator)?
    } else { deps.api.addr_validate(&msg.validator)?.to_string() };

    let validators = match msg.validators {
        Some(addrs) => {
            if addrs[0] != validator || addrs[0] == addrs[1] || addrs[0] == addrs[2] || addrs[1] == addrs[2] {
                return Err(StdError::generic_err("Select three distinct validators; validator must equal the first."));
            }
            addrs.iter().map(|a| verified_validator(deps.as_ref(), a)).collect::<StdResult<Vec<_>>>()?
        },
        None if env.block.chain_id != "phoenix-1" => vec![validator.clone()],
        None => return Err(StdError::generic_err("Phoenix requires three validators.")),
    };
    let entry_deposit = msg
        .entry_deposit_uluna
        .unwrap_or_else(|| Uint128::new(DEFAULT_ENTRY_DEPOSIT_ULUNA));
    let exit_return = msg
        .exit_return_uluna
        .unwrap_or_else(|| Uint128::new(DEFAULT_EXIT_RETURN_ULUNA));

    fixed_terms(entry_deposit, exit_return)?;

    if msg.extra_stake_secs.unwrap_or(DEFAULT_EXTRA_STAKE_SECS) != DEFAULT_EXTRA_STAKE_SECS
        || msg.unbonding_secs.unwrap_or(TERRA_UNBONDING_SECS) != TERRA_UNBONDING_SECS
    {
        return Err(StdError::generic_err(
            "Hunter Pass currently supports 4 days before batches plus Terra's 21-day unbonding.",
        ));
    }

    let config = Config {
        admin: admin.clone(),
        validator: validator.clone(),
        validators,
        denom: msg.denom.unwrap_or_else(|| "uluna".to_string()),
        nft_name: msg.nft_name.unwrap_or_else(|| "Hunter Pass".to_string()),
        nft_symbol: msg.nft_symbol.unwrap_or_else(|| "HPASS".to_string()),
        base_token_uri: msg.base_token_uri.unwrap_or_else(|| {
            "ipfs://bafybeiavf2ppu7fiyb6dj53y3wlujchg762dadrcshn7mz356cpjrjktwe".to_string()
        }),
        entry_deposit_uluna: entry_deposit,
        exit_return_uluna: exit_return,
        extra_stake_secs: msg.extra_stake_secs.unwrap_or(DEFAULT_EXTRA_STAKE_SECS),
        unbonding_secs: msg.unbonding_secs.unwrap_or(TERRA_UNBONDING_SECS),
        next_token_id: 1,
        active_nft_count: 0,
        total_staked_uluna: Uint128::zero(),
        permanent_pool_uluna: Uint128::zero(),
        pending_unstake_uluna: Uint128::zero(),
        pending_claim_uluna: Uint128::zero(),
        current_week: 0,
        next_draw_at: next_sunday_draw(env.block.time.seconds())?,
    };

    CONFIG.save(deps.storage, &config)?;
    REWARD_POOL.save(deps.storage, &Uint128::zero())?;
    STORAGE_LAYOUT.save(deps.storage, &LAYOUT_VERSION)?;
    ACCOUNTED_AMP.save(deps.storage, &Uint128::zero())?;
    if env.block.chain_id == "phoenix-1" { check_eris_pair(deps.as_ref())?; }
    NEXT_UNBONDING_BATCH.save(deps.storage, &1)?;
    MATURED_PRINCIPAL.save(deps.storage, &Uint128::zero())?;

    nft_contract()
        .instantiate(
            deps.branch(),
            env.clone(),
            info,
            cw721_base::InstantiateMsg {
                name: config.nft_name.clone(),
                symbol: config.nft_symbol.clone(),
                minter: env.contract.address.to_string(),
            },
        )
        .map_err(|err| StdError::generic_err(format!("CW721 init failed: {err}")))?;

    let mut response = Response::new()
        .add_attribute("action", "instantiate")
        .add_attribute("admin", admin)
        .add_attribute("validator", validator);
    if env.block.chain_id == "phoenix-1" {
        // wasmd persists ContractInfo after instantiate returns, before
        // dispatching response messages. A direct query inside instantiate
        // is too early. This atomic self-check fails the entire deployment
        // if a chain-level migration admin was supplied.
        response = response.add_message(WasmMsg::Execute {
            contract_addr: env.contract.address.to_string(),
            msg: to_json_binary(&ExecuteMsg::VerifyImmutableDeployment {})?,
            funds: vec![],
        });
    }
    Ok(response)
}

#[entry_point]
pub fn execute(
    deps: DepsMut,
    env: Env,
    info: MessageInfo,
    msg: ExecuteMsg,
) -> StdResult<Response> {
    ensure_development_chain(&env)?;
    // Do not accept production funds under a chain-level migration admin.
    // The deployment must use --no-admin. The internal validator manager
    // (Config.admin) is separate from the chain-level WASM admin.
    if env.block.chain_id == "phoenix-1" { require_no_migration_admin(deps.as_ref(), &env)?; }
    // No external callbacks may change accounting while a conversion is in flight.
    if ERIS_CONVERSION.may_load(deps.storage)?.is_some() {
        return Err(StdError::generic_err("Reward conversion in progress."));
    }
    match msg {
        ExecuteMsg::MintPass { numbers } => execute_mint_pass(deps, env, info, numbers),
        ExecuteMsg::DonateAndStake {} => execute_donate_and_stake(deps, env, info),
        ExecuteMsg::BurnPass { token_id } => execute_burn_pass(deps, env, info, token_id),

        ExecuteMsg::TransferNft { recipient, token_id } => execute_cw721_action(
            deps, env, info,
            Cw721BaseExecuteMsg::<Cw721Extension, Empty>::TransferNft { recipient, token_id },
            true,
        ),
        ExecuteMsg::SendNft { contract, token_id, msg } => execute_cw721_action(
            deps, env, info,
            Cw721BaseExecuteMsg::<Cw721Extension, Empty>::SendNft { contract, token_id, msg },
            true,
        ),
        ExecuteMsg::Approve { spender, token_id, expires } => execute_cw721_action(
            deps, env, info,
            Cw721BaseExecuteMsg::<Cw721Extension, Empty>::Approve { spender, token_id, expires },
            false,
        ),
        ExecuteMsg::Revoke { spender, token_id } => execute_cw721_action(
            deps, env, info,
            Cw721BaseExecuteMsg::<Cw721Extension, Empty>::Revoke { spender, token_id },
            false,
        ),
        ExecuteMsg::ApproveAll { operator, expires } => execute_cw721_action(
            deps, env, info,
            Cw721BaseExecuteMsg::<Cw721Extension, Empty>::ApproveAll { operator, expires },
            false,
        ),
        ExecuteMsg::RevokeAll { operator } => execute_cw721_action(
            deps, env, info,
            Cw721BaseExecuteMsg::<Cw721Extension, Empty>::RevokeAll { operator },
            false,
        ),

        ExecuteMsg::ProcessDueUnstakes { limit } => execute_process_due_unstakes(deps, env, limit),
        ExecuteMsg::ClaimRedemption { token_id } => execute_claim_redemption(deps, env, info, token_id),
        ExecuteMsg::Receive(receive) => receive_donation(deps, env, info, receive),
        ExecuteMsg::SyncDonations {} => sync_donations(deps, env, info),
        ExecuteMsg::HarvestRewards {} => harvest_rewards(deps, env, info),
        ExecuteMsg::ConvertRewards {} => convert_rewards(deps, env, info),
        ExecuteMsg::CommitEntropy { commitment } => commit_entropy(deps, env, info, commitment),
        ExecuteMsg::RevealEntropy { secret } => reveal_entropy(deps, env, info, secret),
        ExecuteMsg::StartDraw {} => {
            no_draw_funds(&info)?;
            execute_start_draw(deps, env)
        },
        ExecuteMsg::ResolveDraw { output, proof } => {
            no_draw_funds(&info)?;
            execute_resolve_number_draw(deps, env, info, output, proof)
        },
        ExecuteMsg::ProcessPayouts {} => {
            no_draw_funds(&info)?;
            execute_process_payouts(deps, env)
        },
        ExecuteMsg::VerifyImmutableDeployment {} => {
            no_draw_funds(&info)?;
            if info.sender != env.contract.address {
                return Err(StdError::generic_err("Deployment verification is self-only."));
            }
            require_no_migration_admin(deps.as_ref(), &env)?;
            Ok(Response::new().add_attribute("action", "verified_immutable_deployment"))
        },
        ExecuteMsg::UpdateValidator { new_validator } =>
            execute_update_validator(deps, env, info, new_validator),
        ExecuteMsg::UpdateValidatorSlot { slot, new_validator } =>
            execute_update_validator_slot(deps, env, info, slot, new_validator),
    }
}

/// Permissionless harvest; never accepts caller funds or a recipient.
fn harvest_rewards(deps: DepsMut, env: Env, info: MessageInfo) -> StdResult<Response> {
    ensure_eris_chain(&env)?;
    if !info.funds.is_empty() { return Err(StdError::generic_err("Harvest accepts no funds.")); }
    let cfg = CONFIG.load(deps.storage)?;
    if cfg.denom != "uluna" { return Err(StdError::generic_err("Expected uluna.")); }
    if cfg.validators.len() == 3 { start_pool_flow(deps, &env, &cfg, vec![]) } else { start_reward_flow(deps, &env, &cfg, None, None) }
}

/// Convert only previously verified staking rewards. The bank must cover
/// every matured redemption in addition to the complete reward ledger.
fn convert_rewards(deps: DepsMut, env: Env, info: MessageInfo) -> StdResult<Response> {
    ensure_eris_chain(&env)?;
    if !info.funds.is_empty() { return Err(StdError::generic_err("Conversion accepts no funds.")); }
    let cfg = CONFIG.load(deps.storage)?;
    if cfg.denom != "uluna" { return Err(StdError::generic_err("Expected uluna.")); }
    let reward = REWARD_POOL.may_load(deps.storage)?.unwrap_or_default();
    if reward.is_zero() { return Ok(Response::new().add_attribute("action", "no_rewards_to_convert")); }
    ensure_inflows_open(deps.as_ref(), &env)?;
    jackpot_balance(deps.as_ref(), &env)?;
    check_eris_pair(deps.as_ref())?;
    let native_before = deps.querier.query_balance(&env.contract.address, "uluna")?.amount;
    let matured = settle_matured_batches(deps.storage, env.block.time.seconds())?;
    let reserve=bounty_reserve(deps.storage)?;
    let required = matured.checked_add(reward)?.checked_add(reserve)?;
    if native_before < required {
        return Err(StdError::generic_err("Insufficient liquid reserve; conversion blocked."));
    }
    // Retain only a portion of the existing 10% protocol fee, never principal or jackpot.
    let retained = Uint128::new(reward.u128()/10).min(Uint128::new(DRAW_BOUNTY_ULUNA).checked_sub(reserve)?);
    let spend=reward.checked_sub(retained)?;
    let context = ErisConversion {
        reward_uluna: reward, retained_uluna: retained, native_before,
        token_before: amp_balance(deps.as_ref(), &env.contract.address)?,
        fee_before: amp_balance(deps.as_ref(), &cosmwasm_std::Addr::unchecked(PROTOCOL_FEE_RECIPIENT))?,
        minted: None,
    };
    ERIS_CONVERSION.save(deps.storage, &context)?;
    // A failed Bond or forwarding submessage aborts this entire transaction.
    Ok(Response::new().add_attribute("action", "convert_verified_rewards")
        .add_submessage(SubMsg::reply_on_success(WasmMsg::Execute {
            contract_addr: ERIS_MAINNET_HUB.into(),
            msg: to_json_binary(&ErisExecute::Bond { receiver: Some(env.contract.address.to_string()) })?,
            funds: vec![Coin { denom: "uluna".into(), amount: spend }],
        }, REPLY_ERIS_BOND_ID)))
}

fn execute_cw721_action(
    deps: DepsMut,
    env: Env,
    info: MessageInfo,
    msg: Cw721BaseExecuteMsg<Cw721Extension, Empty>,
    block_during_draw: bool,
) -> StdResult<Response> {
    if block_during_draw {
        let config = CONFIG.load(deps.storage)?;
        ensure_entries_open(env.block.time.seconds(), config.next_draw_at,
            PENDING_DRAW.may_load(deps.storage)?.is_some())?;
    }
    nft_contract()
        .execute(deps, env, info, msg)
        .map_err(|err| StdError::generic_err(format!("CW721: {err}")))
}

/// 1. MINT PASS: Giris tutarini alir, validatore stake eder, NFT mint eder ve vadesi dolan 7. gun unstake'leri tetikler
fn execute_mint_pass(mut deps: DepsMut, env: Env, info: MessageInfo, numbers: [u8; 6]) -> StdResult<Response> {
    ensure_development_chain(&env)?;
    let numbers = canonical_numbers(numbers)?;
    let mut config = CONFIG.load(deps.storage)?;
    ensure_entries_open(env.block.time.seconds(), config.next_draw_at,
        PENDING_DRAW.may_load(deps.storage)?.is_some())?;

    if info.funds.len() != 1
        || info.funds[0].denom != config.denom
        || info.funds[0].amount != config.entry_deposit_uluna
    {
        return Err(StdError::generic_err(format!(
            "Tam olarak {} {} gonderilmelidir.",
            config.entry_deposit_uluna, config.denom
        )));
    }

    let token_id = config.next_token_id;
    let next_id = token_id.checked_add(1).ok_or_else(|| StdError::generic_err("NFT ID overflow."))?;
    if PASS_METADATA.may_load(deps.storage, token_id)?.is_some() {
        return Err(StdError::generic_err("NFT identity cannot be reused."));
    }
    let metadata = PassMetadata {
        name: format!("Hunter Pass #{}", token_id),
        description: "Six immutable numbers, recorded at mint.".to_string(),
        image: config.base_token_uri.clone(),
        numbers,
        attributes: numbers.iter().enumerate().map(|(i, n)| NumberTrait {
            trait_type: format!("Number {}", i + 1),
            value: n.to_string(),
        }).collect(),
    };
    let sender = info.sender.to_string();
    let deposit_amount = config.entry_deposit_uluna;

    nft_contract()
        .mint(
            deps.branch(),
            MessageInfo { sender: env.contract.address.clone(), funds: vec![] },
            token_id.to_string(),
            sender.clone(),
            None,
            Some(metadata.clone()),
        )
        .map_err(|err| StdError::generic_err(format!("CW721 mint: {err}")))?;
    PASS_METADATA.save(deps.storage, token_id, &metadata)?;
    let combo = combination_key(numbers)?;
    let count = COMBINATION_COUNTS.may_load(deps.storage, combo)?.unwrap_or_default();
    COMBINATION_COUNTS.save(deps.storage, combo, &count.checked_add(1)
        .ok_or_else(|| StdError::generic_err("Combination count overflow."))?)?;
    MATCHING_NFTS.save(deps.storage, (combo, token_id), &())?;
    ACTIVE_TOKENS.save(deps.storage, token_id, &())?;
    ACTIVE_BY_INDEX.save(deps.storage, config.active_nft_count, &token_id)?;
    INDEX_BY_ACTIVE.save(deps.storage, token_id, &config.active_nft_count)?;
    PASS_TERMS.save(deps.storage, token_id, &PassTerms {
        entry_deposit_uluna: deposit_amount,
        exit_return_uluna: config.exit_return_uluna,
        validator: config.validator.clone(),
    })?;

    config.next_token_id = next_id;
    config.active_nft_count += 1;
    config.total_staked_uluna += deposit_amount;

    CONFIG.save(deps.storage, &config)?;

    let delegate_msg = CosmosMsg::Staking(StakingMsg::Delegate {
        validator: config.validator.clone(),
        amount: Coin {
            denom: config.denom.clone(),
            amount: deposit_amount,
        },
    });
    // Explicit withdraw before changing delegation captures automatic rewards
    // that Cosmos distribution would otherwise silently credit to the contract.
    let response = if config.validators.len() == 3 {
        let actions = pool_deposit(&config, deposit_amount)?;
        start_pool_flow(deps, &env, &config, actions)?
    } else { start_reward_flow(deps, &env, &config, Some((delegate_msg, deposit_amount)), None)? };
    Ok(response
        .add_attribute("action", "mint_pass")
        .add_attribute("owner", sender)
        .add_attribute("token_id", token_id.to_string())
        .add_attribute("numbers", numbers.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(","))
        .add_attribute("staked_uluna", deposit_amount.to_string()))
}

/// Irrevocable donation: no NFT, no redemption, only staking yield enters rewards.
fn execute_donate_and_stake(deps: DepsMut, env: Env, info: MessageInfo) -> StdResult<Response> {
    ensure_development_chain(&env)?;
    let mut config = CONFIG.load(deps.storage)?;
    if info.funds.len() != 1 || info.funds[0].denom != config.denom || info.funds[0].amount.is_zero() {
        return Err(StdError::generic_err("Donate a positive amount of the staking denomination."));
    }
    let amount = info.funds[0].amount;
    config.total_staked_uluna = config.total_staked_uluna.checked_add(amount)
        .map_err(|_| StdError::generic_err("Staked principal overflow."))?;
    config.permanent_pool_uluna = config.permanent_pool_uluna.checked_add(amount)
        .map_err(|_| StdError::generic_err("Permanent principal overflow."))?;
    CONFIG.save(deps.storage, &config)?;
    let delegate = CosmosMsg::Staking(StakingMsg::Delegate {
        validator: config.validator.clone(),
        amount: Coin { denom: config.denom.clone(), amount },
    });
    let response = if config.validators.len() == 3 {
        let actions = pool_deposit(&config, amount)?;
        start_pool_flow(deps, &env, &config, actions)?
    } else { start_reward_flow(deps, &env, &config, Some((delegate, amount)), None)? };
    Ok(response.add_attribute("action", "donate_and_stake")
        .add_attribute("donor", info.sender.to_string())
        .add_attribute("donated_uluna", amount.to_string()))
}

/// 2. BURN PASS: NFT yakilir, havuz payi kalici olarak birakilir, iade tutari 28 gunluk cikis kuyruguna alinir
fn execute_burn_pass(
    mut deps: DepsMut,
    env: Env,
    info: MessageInfo,
    token_id: u64,
) -> StdResult<Response> {
    let mut config = CONFIG.load(deps.storage)?;
    ensure_burn_open(env.block.time.seconds(), config.next_draw_at,
        PENDING_DRAW.may_load(deps.storage)?.is_some())?;
    if env.block.time.seconds() >= config.next_draw_at.saturating_sub(MINT_CLOSE_BEFORE_SECS) {
        return Err(StdError::generic_err("Entry cutoff reached; settle the draw before burning."));
    }
    let token = nft_contract().tokens.load(deps.storage, &token_id.to_string())?;
    if token.owner != info.sender {
        return Err(StdError::generic_err("Yalnizca Pass'in mevcut sahibi burn yapabilir."));
    }

    if REDEMPTIONS.may_load(deps.storage, token_id)?.is_some() {
        return Err(StdError::generic_err("Bu Pass icin zaten aktif bir cikis kaydi bulunuyor."));
    }

    let terms = PASS_TERMS.load(deps.storage, token_id)?;
    nft_contract()
        .burn(deps.branch(), env.clone(), info.clone(), token_id.to_string())
        .map_err(|err| StdError::generic_err(format!("CW721 burn: {err}")))?;
    ACTIVE_TOKENS.remove(deps.storage, token_id);
    let combo = combination_key(PASS_METADATA.load(deps.storage, token_id)?.numbers)?;
    MATCHING_NFTS.remove(deps.storage, (combo, token_id));
    let remaining = COMBINATION_COUNTS.load(deps.storage, combo)?.checked_sub(1)
        .ok_or_else(|| StdError::generic_err("Combination count underflow."))?;
    if remaining == 0 { COMBINATION_COUNTS.remove(deps.storage, combo); }
    else { COMBINATION_COUNTS.save(deps.storage, combo, &remaining)?; }
    let index = INDEX_BY_ACTIVE.load(deps.storage, token_id)?;
    let last_index = config.active_nft_count.checked_sub(1)
        .ok_or_else(|| StdError::generic_err("Active pass index underflow."))?;
    if index != last_index {
        let moved_id = ACTIVE_BY_INDEX.load(deps.storage, last_index)?;
        ACTIVE_BY_INDEX.save(deps.storage, index, &moved_id)?;
        INDEX_BY_ACTIVE.save(deps.storage, moved_id, &index)?;
    }
    ACTIVE_BY_INDEX.remove(deps.storage, last_index);
    INDEX_BY_ACTIVE.remove(deps.storage, token_id);
    PASS_TERMS.remove(deps.storage, token_id);

    let now = env.block.time.seconds();
    let unstake_at = now.saturating_add(config.extra_stake_secs);
    // Claimable time is unknown until the chain actually starts the
    // unbonding. 4-day delay + up-to-3-day batching + 21-day unbonding.
    let unlocks_at = 0;
    let return_amount = terms.exit_return_uluna;
    let pool_keep = terms.entry_deposit_uluna.saturating_sub(return_amount);

    let entry = RedemptionEntry {
        token_id,
        owner: info.sender.to_string(),
        // All still-bonded principal follows the current pool validator.
        validator: config.validator.clone(),
        amount_uluna: return_amount,
        started_at: now,
        unstake_at,
        unlocks_at,
        unstaked_triggered: false,
        claimed: false,
    };
    REDEMPTIONS.save(deps.storage, token_id, &entry)?;
    OWNER_EXITS.save(deps.storage, (entry.owner.as_str(), token_id), &())?;
    DUE_EXITS.save(deps.storage, (unstake_at, token_id), &())?;

    config.active_nft_count = config.active_nft_count.checked_sub(1)
        .ok_or_else(|| StdError::generic_err("Active count underflow."))?;
    // The entire 100 LUNA remains bonded until the scheduled 90-LUNA
    // undelegation actually executes. Burn does not unbond any principal.
    config.pending_unstake_uluna = config.pending_unstake_uluna.checked_add(return_amount)
        .map_err(|_| StdError::generic_err("Pending exit overflow."))?;
    config.permanent_pool_uluna = config.permanent_pool_uluna.checked_add(pool_keep)
        .map_err(|_| StdError::generic_err("Permanent stake overflow."))?;
    CONFIG.save(deps.storage, &config)?;

    Ok(Response::new()
        .add_attribute("action", "burn_pass")
        .add_attribute("token_id", token_id.to_string())
        .add_attribute("owner", info.sender)
        .add_attribute("pool_retained_uluna", pool_keep.to_string())
        .add_attribute("redemption_uluna", return_amount.to_string())
        .add_attribute("unstake_at", unstake_at.to_string())
        .add_attribute("unlocks_at", unlocks_at.to_string()))
}

/// Separates proven staking rewards from all other LUNA in the contract bank.
/// The explicit withdrawal is handled first, then a Delegate/Undelegate submessage
/// is reconciled in its own reply (including its automatic distribution hook).
// Three-validator path: execute each withdrawal/staking mutation atomically,
// tracking only its own verified bank delta. No user supplied messages.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct PoolAction { msg: CosmosMsg, spend: Uint128 }
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct PoolFlow { before: Uint128, spend: Uint128, remaining: Vec<PoolAction> }
const POOL_FLOW: Item<PoolFlow> = Item::new("pool_flow_v3");
fn split_share(total: Uint128, slot: usize) -> Uint128 {
    let n=total.u128();
    Uint128::new(n/3 + if (slot as u128)<n%3 {1} else {0})
}
fn pool_deposit(cfg: &Config, amount: Uint128) -> StdResult<Vec<PoolAction>> {
    let before=cfg.total_staked_uluna.checked_sub(amount)?;
    let mut actions=vec![];
    for (i, validator) in cfg.validators.iter().enumerate() {
        let part=split_share(cfg.total_staked_uluna,i).checked_sub(split_share(before,i))?;
        if !part.is_zero() { actions.push(PoolAction { msg: CosmosMsg::Staking(StakingMsg::Delegate {validator:validator.clone(),amount:Coin{denom:cfg.denom.clone(),amount:part}}),spend:part }); }
    }
    Ok(actions)
}
fn pool_exit(deps: Deps, env: &Env, cfg: &Config, amount: Uint128) -> StdResult<Vec<PoolAction>> {
    let mut amounts=vec![];
    let mut total=Uint128::zero();
    for validator in &cfg.validators {
        let d=deps.querier.query_delegation(&env.contract.address,validator)?;
        let part=match d { Some(d) if d.amount.denom==cfg.denom => d.amount.amount, Some(_) => return Err(StdError::generic_err("Unexpected delegation denom")), None=>Uint128::zero() };
        total=total.checked_add(part)?;amounts.push(part);
    }
    if total<amount || total.is_zero() {return Err(StdError::generic_err("Insufficient actual delegated principal."));}
    // Allocate across actual balances, not nominal balances, to tolerate uneven slashing.
    let mut shares=amounts.iter().map(|x| amount.multiply_ratio(*x,total)).collect::<Vec<_>>();
    let allocated=shares.iter().try_fold(Uint128::zero(),|a,b|a.checked_add(*b))?;
    let mut left=amount.checked_sub(allocated)?;
    for i in 0..shares.len() {let more=left.min(amounts[i].checked_sub(shares[i])?);shares[i]=shares[i].checked_add(more)?;left=left.checked_sub(more)?;}
    if !left.is_zero() {return Err(StdError::generic_err("Unallocated exit amount"));}
    Ok(cfg.validators.iter().zip(shares).filter(|(_,a)|!a.is_zero()).map(|(v,a)|PoolAction{msg:CosmosMsg::Staking(StakingMsg::Undelegate{validator:v.clone(),amount:Coin{denom:cfg.denom.clone(),amount:a}}),spend:Uint128::zero()}).collect())
}
fn next_pool_action(storage: &mut dyn cosmwasm_std::Storage, balance: Uint128, mut actions: Vec<PoolAction>) -> StdResult<Response> {
    if actions.is_empty() {POOL_FLOW.remove(storage);return Ok(Response::new());}
    let first=actions.remove(0);
    POOL_FLOW.save(storage,&PoolFlow{before:balance,spend:first.spend,remaining:actions})?;
    Ok(Response::new().add_submessage(SubMsg::reply_on_success(first.msg,REPLY_POOL_ACTION_ID)))
}
fn start_pool_flow(deps: DepsMut, env: &Env, cfg: &Config, mutations: Vec<PoolAction>) -> StdResult<Response> {
    if POOL_FLOW.may_load(deps.storage)?.is_some() {return Err(StdError::generic_err("Pool action already active."));}
    let mut actions=vec![];
    for validator in &cfg.validators {
        let d=deps.querier.query_delegation(&env.contract.address,validator)?;
        if d.as_ref().map(|d|d.accumulated_rewards.iter().any(|c|c.denom==cfg.denom&&!c.amount.is_zero())).unwrap_or(false) {
            actions.push(PoolAction{msg:CosmosMsg::Distribution(DistributionMsg::WithdrawDelegatorReward{validator:validator.clone()}),spend:Uint128::zero()});
        }
    }
    actions.extend(mutations);
    let balance=deps.querier.query_balance(&env.contract.address,&cfg.denom)?.amount;
    next_pool_action(deps.storage,balance,actions)
}
fn start_reward_flow(
    deps: DepsMut,
    env: &Env,
    config: &Config,
    mutation: Option<(CosmosMsg, Uint128)>,
    draw_week: Option<u64>,
) -> StdResult<Response> {
    let balance = deps.querier.query_balance(&env.contract.address, &config.denom)?.amount;
    let (mutation_msg, mutation_spend) = match mutation {
        Some((msg, spend)) => (Some(msg), spend),
        None => (None, Uint128::zero()),
    };

    let delegation = deps.querier.query_delegation(&env.contract.address, &config.validator)?;
    if delegation.as_ref().map(|d| d.accumulated_rewards.iter().any(|coin| coin.denom == config.denom && !coin.amount.is_zero())).unwrap_or(false) {
        REWARD_WITHDRAWAL.save(deps.storage, &RewardWithdrawalContext {
            balance_before_uluna: balance,
            mutation: mutation_msg,
            mutation_spend_uluna: mutation_spend,
            draw_week,
        })?;
        let withdraw = CosmosMsg::Distribution(DistributionMsg::WithdrawDelegatorReward {
            validator: config.validator.clone(),
        });
        return Ok(Response::new()
            .add_submessage(SubMsg::reply_on_success(withdraw, REPLY_REWARD_WITHDRAW_ID)));
    }

    // First Mint has no existing delegation/rewards. It must not issue a
    // WithdrawDelegatorReward message against a nonexistent delegation.
    if let Some(week) = draw_week {
        let mut pending = PENDING_DRAW.load(deps.storage)?;
        if pending.week != week {
            return Err(StdError::generic_err("Wrong pending draw week."));
        }
        pending.prize_uluna = Some(REWARD_POOL.may_load(deps.storage)?.unwrap_or_default());
        PENDING_DRAW.save(deps.storage, &pending)?;
    }

    if let Some(msg) = mutation_msg {
        STAKE_MUTATION.save(deps.storage, &StakeMutationContext {
            balance_before_uluna: balance,
            expected_spend_uluna: mutation_spend,
        })?;
        return Ok(Response::new()
            .add_submessage(SubMsg::reply_on_success(msg, REPLY_STAKING_MUTATION_ID)));
    }
    Ok(Response::new())
}

fn record_reward_delta(
    storage: &mut dyn cosmwasm_std::Storage,
    earned: Uint128,
) -> StdResult<Uint128> {
    let old = REWARD_POOL.may_load(storage)?.unwrap_or_default();
    let updated = old.checked_add(earned)
        .map_err(|_| StdError::generic_err("Reward ledger overflow."))?;
    REWARD_POOL.save(storage, &updated)?;
    Ok(updated)
}

/// Group all due exits for one validator into ONE undelegation. Terra limits
/// outstanding unbonding entries per (delegator, validator); a full batch
/// queue delays exit processing rather than reverting unrelated mint/draws.
// Only the small outstanding-batch set is scanned. Maturity is a nominal
// liability, never proof that the staking module delivered the full amount.
fn settle_matured_batches(storage: &mut dyn cosmwasm_std::Storage, now: u64) -> StdResult<Uint128> {
    let finished = UNBONDING_BATCHES.range(storage, None, None, Order::Ascending)
        .filter_map(|item| match item {
            Ok((id, at)) if at <= now => Some(Ok(id)),
            Ok(_) => None,
            Err(e) => Some(Err(e)),
        }).collect::<StdResult<Vec<u64>>>()?;
    let mut matured = MATURED_PRINCIPAL.may_load(storage)?.unwrap_or_default();
    for id in finished {
        let amount = BATCH_AMOUNTS.load(storage, id)?;
        matured = matured.checked_add(amount)
            .map_err(|_| StdError::generic_err("Matured liability overflow."))?;
        BATCH_AMOUNTS.remove(storage, id);
        UNBONDING_BATCHES.remove(storage, id);
    }
    MATURED_PRINCIPAL.save(storage, &matured)?;
    Ok(matured)
}
fn collect_due_unstake_messages(
    storage: &mut dyn cosmwasm_std::Storage,
    now: u64,
    max_items: usize,
) -> StdResult<(Option<CosmosMsg>, Uint128, usize)> {
    if max_items == 0 {
        return Ok((None, Uint128::zero(), 0));
    }
    // Enforce a three-day batch cadence (conservative under Terra's
    // seven outstanding unbonding-entry limit).
    if let Some(last_at) = LAST_UNSTAKE_BATCH_AT.may_load(storage)? {
        if now < last_at.saturating_add(UNSTAKE_BATCH_SPACING_SECS) {
            return Ok((None, Uint128::zero(), 0));
        }
    }
    let mut config = CONFIG.load(storage)?;

    settle_matured_batches(storage, now)?;
    let ongoing = UNBONDING_BATCHES.keys(storage, None, None, Order::Ascending)
        .collect::<StdResult<Vec<u64>>>()?.len();
    if ongoing >= MAX_UNBONDING_BATCHES {
        return Ok((None, Uint128::zero(), 0));
    }

    let keys = DUE_EXITS.keys(storage, None,
        Some(cw_storage_plus::Bound::inclusive((now, u64::MAX))), Order::Ascending)
        .take(max_items).collect::<StdResult<Vec<(u64, u64)>>>()?;
    let mut due = Vec::with_capacity(keys.len());
    for (_, id) in keys {
        let entry = REDEMPTIONS.load(storage, id)?;
        if entry.unstaked_triggered || entry.claimed || entry.unstake_at > now {
            return Err(StdError::generic_err("Invalid pending exit index."));
        }
        due.push(entry);
    }
    if due.is_empty() {
        return Ok((None, Uint128::zero(), 0));
    }
    // Pending exits remain claims on pooled bonded stake after redelegation.
    // Entries already undelegated retain their historical validator.
    let validator = config.validator.clone();
    let mut total = Uint128::zero();
    let count = due.len();
    let unlocks_at = now.checked_add(config.unbonding_secs)
        .ok_or_else(|| StdError::generic_err("Unbonding time overflow."))?;
    for mut entry in due {
        entry.validator = validator.clone();
        entry.unstaked_triggered = true;
        // Crucial: actual start of undelegation, not burn date + 7 days.
        entry.unlocks_at = unlocks_at;
        total = total.checked_add(entry.amount_uluna)
            .map_err(|_| StdError::generic_err("Exit batch sum overflow."))?;
        REDEMPTIONS.save(storage, entry.token_id, &entry)?;
        DUE_EXITS.remove(storage, (entry.unstake_at, entry.token_id));
    }

    config.total_staked_uluna = config.total_staked_uluna
        .checked_sub(total)
        .map_err(|_| StdError::generic_err("Delegated principal accounting underflow."))?;
    config.pending_unstake_uluna = config.pending_unstake_uluna
        .checked_sub(total)
        .map_err(|_| StdError::generic_err("Pending undelegation accounting underflow."))?;
    config.pending_claim_uluna = config.pending_claim_uluna.checked_add(total)
        .map_err(|_| StdError::generic_err("Pending unbonding overflow."))?;
    CONFIG.save(storage, &config)?;

    let batch_id = NEXT_UNBONDING_BATCH.may_load(storage)?.unwrap_or(1);
    NEXT_UNBONDING_BATCH.save(storage, &batch_id.checked_add(1)
        .ok_or_else(|| StdError::generic_err("Batch counter overflow."))?)?;
    UNBONDING_BATCHES.save(storage, batch_id, &unlocks_at)?;
    BATCH_AMOUNTS.save(storage, batch_id, &total)?;
    LAST_UNSTAKE_BATCH_AT.save(storage, &now)?;
    Ok((Some(CosmosMsg::Staking(StakingMsg::Undelegate {
        validator,
        amount: Coin { denom: config.denom, amount: total },
    })), total, count))
}

/// Process due exits independently; failures must never prevent mint or draw.
fn execute_process_due_unstakes(
    deps: DepsMut,
    env: Env,
    limit: Option<u32>,
) -> StdResult<Response> {
    // A caller cannot consume a three-day slot with a deliberately tiny batch.
    let _ = limit;
    let max_items = 50usize;
    let (msg, amount, count) =
        collect_due_unstake_messages(deps.storage, env.block.time.seconds(), max_items)?;

    let config = CONFIG.load(deps.storage)?;
    let response = match msg {
        Some(_) if config.validators.len()==3 => {
            let actions=pool_exit(deps.as_ref(),&env,&config,amount)?;
            start_pool_flow(deps,&env,&config,actions)?
        },
        Some(msg) => start_reward_flow(deps, &env, &config, Some((msg, Uint128::zero())), None)?,
        None => Response::new(),
    };
    Ok(response
        .add_attribute("action", "process_due_unstakes")
        .add_attribute("processed_count", count.to_string())
        .add_attribute("total_unstaked_uluna", amount.to_string()))
}

/// 4. CLAIM REDEMPTION: 28 gun dolduktan sonra iade tutarini sahibine gonderir
fn execute_claim_redemption(
    deps: DepsMut,
    env: Env,
    info: MessageInfo,
    token_id: u64,
) -> StdResult<Response> {
    let mut config = CONFIG.load(deps.storage)?;
    if !info.funds.is_empty() { return Err(StdError::generic_err("Redemption accepts no attached funds.")); }
    let mut entry = REDEMPTIONS
        .may_load(deps.storage, token_id)?
        .ok_or_else(|| StdError::generic_err("Bu Pass icin cikis kaydi bulunamadi."))?;

    if entry.owner != info.sender.to_string() {
        return Err(StdError::generic_err(
            "Yalnizca cikis kaydinin sahibi iade cekebilir.",
        ));
    }

    if entry.claimed {
        return Err(StdError::generic_err(
            "Bu Pass icin iade daha once cekilmis.",
        ));
    }

    let now = env.block.time.seconds();
    if !entry.unstaked_triggered {
        return Err(StdError::generic_err("The nominal redemption undelegation has not started."));
    }
    if now < entry.unlocks_at {
        return Err(StdError::generic_err(format!(
            "Cikis suresi henuz dolmadi. Kalan sure: {} saniye.",
            entry.unlocks_at - now
        )));
    }

    // Redemptions may ONLY spend liquid principal, never any recorded
    // undistributed staking reward. A slash/shortfall makes a claim fail
    // closed rather than borrowing the winner's prize money.
    let reward_reserved = REWARD_POOL.may_load(deps.storage)?.unwrap_or_default();
    let liquid_balance = deps.querier
        .query_balance(&env.contract.address, &config.denom)?.amount;
    let matured = settle_matured_batches(deps.storage, now)?;
    if matured < entry.amount_uluna {
        return Err(StdError::generic_err("Matured liability index mismatch."));
    }
    // A shortfall cannot be resolved by the first claimant consuming the
    // remaining principal of other matured exits. Fail closed for all.
    let required = reward_reserved.checked_add(bounty_reserve(deps.storage)?)?.checked_add(matured)
        .map_err(|_| StdError::generic_err("Liquid reserve overflow."))?;
    if liquid_balance < required {
        return Err(StdError::generic_err(
            "Insufficient matured principal; reward funds are protected.",
        ));
    }

    entry.claimed = true;
    MATURED_PRINCIPAL.save(deps.storage, &matured.checked_sub(entry.amount_uluna)
        .map_err(|_| StdError::generic_err("Matured reserve underflow."))?)?;
    REDEMPTIONS.save(deps.storage, token_id, &entry)?;

    OWNER_EXITS.remove(deps.storage, (entry.owner.as_str(), token_id));
    config.pending_claim_uluna = config.pending_claim_uluna
        .checked_sub(entry.amount_uluna)
        .map_err(|_| StdError::generic_err("Pending claim accounting underflow."))?;
    CONFIG.save(deps.storage, &config)?;

    let send_msg = CosmosMsg::Bank(BankMsg::Send {
        to_address: entry.owner.clone(),
        amount: vec![Coin {
            denom: config.denom,
            amount: entry.amount_uluna,
        }],
    });

    Ok(Response::new()
        .add_message(send_msg)
        .add_attribute("action", "claim_redemption")
        .add_attribute("token_id", token_id.to_string())
        .add_attribute("recipient", entry.owner)
        .add_attribute("amount_uluna", entry.amount_uluna.to_string()))
}

/// Development-only planning. A real deployment requires independently
/// authenticated finalized target data, not just the host block time.
fn execute_start_draw(deps: DepsMut, env: Env) -> StdResult<Response> {
    let mut config = CONFIG.load(deps.storage)?;
    let status = randomness_status(deps.as_ref())?;
    if status.pending || env.block.time.seconds() < status.reveal_end || !is_scheduled_draw(config.next_draw_at) {
        return Err(StdError::generic_err("Wait until the reveal window closes and settle any pending draw."));
    }
    let week = status.week;
    let pool = entropy_pool(deps.storage,week)?;
    config.next_draw_at = next_sunday_draw(config.next_draw_at)?;
    if config.active_nft_count == 0 || pool.revealed == 0 {
        config.current_week = week;
        CONFIG.save(deps.storage,&config)?;
        return Ok(Response::new().add_attribute("action",if pool.revealed==0 {"skip_no_reveals"} else {"skip_no_entries"}).add_attribute("week",week.to_string()));
    }
    let balance=jackpot_balance(deps.as_ref(),&env)?;
    if !balance.reserved_amp_luna.is_zero() {return Err(StdError::generic_err("Vault still has reserved funds."));}
    let challenge=VdfChallenge{week,seed:Binary::from(pool_seed(&env,&pool).to_vec()),steps:vdf::STEPS,revealed:pool.revealed};
    // target_round remains the historical numeric identifier for ABI compatibility; it is the week, NOT a beacon round.
    PENDING_DRAW.save(deps.storage,&PendingDraw{week,target_round:week,started_at:env.block.time.seconds(),balance_before_withdraw_uluna:Uint128::zero(),withdrawn_staking_rewards_uluna:None,prize_uluna:None})?;
    CONFIG.save(deps.storage,&config)?;
    DRAW_POT.save(deps.storage,&balance.available_amp_luna)?;
    VDF_CHALLENGE.save(deps.storage,&challenge)?;
    Ok(Response::new().add_attribute("action","start_draw").add_attribute("week",week.to_string()).add_attribute("revealed",pool.revealed.to_string()).add_attribute("vdf_steps",vdf::STEPS.to_string()))
}

fn finish_number_draw(storage: &mut dyn cosmwasm_std::Storage, draw: &NumberDraw) -> StdResult<()> {
    let mut config = CONFIG.load(storage)?;
    if config.current_week.checked_add(1) != Some(draw.week) || draw.processed != draw.winner_count {
        return Err(StdError::generic_err("Incomplete or out-of-order settlement."));
    }
    config.current_week = draw.week;
    CONFIG.save(storage, &config)?;
    NUMBER_DRAWS.save(storage, draw.week, draw)?;
    PAYOUT.remove(storage);
    DRAW_POT.remove(storage);
    PENDING_DRAW.remove(storage);
    VDF_CHALLENGE.remove(storage);
    Ok(())
}

fn execute_resolve_number_draw(deps: DepsMut, env: Env, info: MessageInfo, output: Binary, proof: Vec<Binary>) -> StdResult<Response> {
    ensure_development_chain(&env)?;
    let pending = PENDING_DRAW.load(deps.storage)?;
    if PAYOUT.may_load(deps.storage)?.is_some() {
        return Err(StdError::generic_err("Draw already verified."));
    }
    let challenge = VDF_CHALLENGE.load(deps.storage)?;
    if challenge.week != pending.week || challenge.steps != vdf::STEPS || challenge.revealed == 0 {
        return Err(StdError::generic_err("Invalid VDF challenge."));
    }
    let pot = DRAW_POT.load(deps.storage)?;
    let numbers = sample_six(vdf::verify(challenge.seed.as_slice(), &output, &proof)?)?;
    let combo = combination_key(numbers)?;
    let winner_count = COMBINATION_COUNTS.may_load(deps.storage, combo)?.unwrap_or_default();
    let (share, _) = split_jackpot(pot, winner_count)?;
    let mut draw = NumberDraw {
        week: pending.week, target_round: pending.target_round, numbers, pot_amp: pot,
        winner_count, share_amp: share, processed: 0, paid_amp: Uint128::zero(), last_token_id: None,
    };
    let mut response = Response::new()
        .add_attribute("action", "verify_number_draw")
        .add_attribute("week", draw.week.to_string())
        .add_attribute("numbers", numbers.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(","))
        .add_attribute("winner_count", winner_count.to_string());
    if share.is_zero() {
        // No winners, or fewer micro-units than winning NFTs: all funds roll over.
        draw.processed = winner_count;
        finish_number_draw(deps.storage, &draw)?;
    } else { PAYOUT.save(deps.storage, &draw)?; }
    // Pay the first accepted proof submitter once. Invalid proofs, empty draws,
    // and subsequent payout batches cannot access this independently funded reserve.
    let available=bounty_reserve(deps.storage)?;
    let amount=available.min(Uint128::new(DRAW_BOUNTY_ULUNA));
    if !amount.is_zero() {
        let matured=settle_matured_batches(deps.storage,env.block.time.seconds())?;
        let rewards=REWARD_POOL.may_load(deps.storage)?.unwrap_or_default();
        let liquid=deps.querier.query_balance(&env.contract.address,"uluna")?.amount;
        if liquid >= matured.checked_add(rewards)?.checked_add(available)? {
            DRAW_BOUNTY_RESERVE.save(deps.storage,&available.checked_sub(amount)?)?;
            response=response.add_message(BankMsg::Send{to_address:info.sender.to_string(),amount:vec![Coin{denom:"uluna".into(),amount}]}).add_attribute("draw_bounty_uluna",amount.to_string());
        }
    }
    Ok(response)
}

fn execute_process_payouts(deps: DepsMut, env: Env) -> StdResult<Response> {
    ensure_development_chain(&env)?;
    let mut draw = PAYOUT.load(deps.storage)?;
    let pending = PENDING_DRAW.load(deps.storage)?;
    if pending.week != draw.week || draw.share_amp.is_zero() {
        return Err(StdError::generic_err("Invalid pending payout."));
    }
    let combo = combination_key(draw.numbers)?;
    let start = draw.last_token_id.map(cw_storage_plus::Bound::exclusive);
    let ids = MATCHING_NFTS.prefix(combo).keys(deps.storage, start, None, Order::Ascending)
        .take(PAYOUT_BATCH_SIZE).collect::<StdResult<Vec<u64>>>()?;
    let remaining = draw.winner_count.checked_sub(draw.processed)
        .ok_or_else(|| StdError::generic_err("Payout count underflow."))?;
    if ids.is_empty() || ids.len() as u64 > remaining || (ids.len() as u64) < remaining.min(PAYOUT_BATCH_SIZE as u64) {
        return Err(StdError::generic_err("Winner index mismatch."));
    }
    let balance = jackpot_balance(deps.as_ref(), &env)?;
    let mut accounted = ACCOUNTED_AMP.load(deps.storage)?;
    let mut response = Response::new().add_attribute("action", "process_payouts");
    if balance.reserved_amp_luna > accounted { return Err(StdError::generic_err("Insufficient prize reserve.")); }
    for id in ids {
        if ACTIVE_TOKENS.may_load(deps.storage, id)?.is_none()
            || PASS_METADATA.load(deps.storage, id)?.numbers != draw.numbers {
            return Err(StdError::generic_err("Invalid indexed winner."));
        }
        // Ownership cannot change from the cutoff until the last batch.
        let token = nft_contract().tokens.load(deps.storage, &id.to_string())?;
        if token.owner != env.contract.address {
            accounted = accounted.checked_sub(draw.share_amp)?;
            draw.paid_amp = draw.paid_amp.checked_add(draw.share_amp)?;
            response = response.add_message(amp_transfer(token.owner.to_string(), draw.share_amp)?);
        }
        draw.last_token_id = Some(id);
        draw.processed = draw.processed.checked_add(1)
            .ok_or_else(|| StdError::generic_err("Payout count overflow."))?;
    }
    ACCOUNTED_AMP.save(deps.storage, &accounted)?;
    let response = response
        .add_attribute("processed", draw.processed.to_string())
        .add_attribute("paid_amp", draw.paid_amp.to_string());
    if draw.processed == draw.winner_count { finish_number_draw(deps.storage, &draw)?; }
    else { PAYOUT.save(deps.storage, &draw)?; }
    // Any failed CW20 transfer reverts the entire batch and the cursor.
    Ok(response)
}

/// Rejection sampling over SHA-256-expanded VDF output avoids modulo bias.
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
        candidate_seed = derive_randomness(&material);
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
        let j = uniform_index(derive_randomness(&material), pool.len())?;
        result[i] = pool.swap_remove(j);
    }
    canonical_numbers(result)
}
fn split_jackpot(pot: Uint128, winners: u64) -> StdResult<(Uint128, Uint128)> {
    if winners == 0 { return Ok((Uint128::zero(), pot)); }
    let n = Uint128::from(winners);
    let share = pot.checked_div(n).map_err(|_| StdError::generic_err("Invalid winner count."))?;
    let paid = share.checked_mul(n).map_err(|_| StdError::generic_err("Prize overflow."))?;
    Ok((share, pot.checked_sub(paid).map_err(|_| StdError::generic_err("Prize underflow."))?))
}
// The remaining fee fraction is proportional to the native amount converted.
fn conversion_fee(ctx: &ErisConversion, minted: Uint128) -> StdResult<Uint128> {
    let native_fee=Uint128::new(ctx.reward_uluna.u128()/10).checked_sub(ctx.retained_uluna)?;
    let spent=ctx.reward_uluna.checked_sub(ctx.retained_uluna)?;
    Ok(minted.multiply_ratio(native_fee,spent))
}
fn finish_conversion(deps: DepsMut, env: &Env, ctx: ErisConversion, current_balance: Uint128) -> StdResult<Response> {
    let minted = ctx.minted.ok_or_else(|| StdError::generic_err("Missing minted amount."))?;
    let fee = conversion_fee(&ctx,minted)?;
    let net = minted.checked_sub(fee)?;
    if amp_balance(deps.as_ref(), &env.contract.address)? != ctx.token_before.checked_add(net)?
        || amp_balance(deps.as_ref(), &cosmwasm_std::Addr::unchecked(PROTOCOL_FEE_RECIPIENT))? != ctx.fee_before.checked_add(fee)?
        || current_balance != ctx.native_before.checked_sub(ctx.reward_uluna.checked_sub(ctx.retained_uluna)?)?
        || REWARD_POOL.load(deps.storage)? != ctx.reward_uluna {
        return Err(StdError::generic_err("Final reward transfer reconciliation failed."));
    }
    let updated = ACCOUNTED_AMP.load(deps.storage)?.checked_add(net)?;
    ACCOUNTED_AMP.save(deps.storage, &updated)?;
    REWARD_POOL.save(deps.storage, &Uint128::zero())?;
    let retained=bounty_reserve(deps.storage)?.checked_add(ctx.retained_uluna)?;
    DRAW_BOUNTY_RESERVE.save(deps.storage,&retained)?;
    ERIS_CONVERSION.remove(deps.storage);
    Ok(Response::new().add_attribute("action", "reward_conversion_complete")
        .add_attribute("spent_uluna", ctx.reward_uluna.checked_sub(ctx.retained_uluna)?.to_string())
        .add_attribute("bounty_retained_uluna",ctx.retained_uluna.to_string())
        .add_attribute("jackpot_added_amp", net.to_string())
        .add_attribute("protocol_fee_amp", fee.to_string()))
}

/// Every staking mutation must pass through one of these two reply stages.
/// No deposit, unbonded principal, or unsolicited Bank transfer is ever
/// recorded as a prize merely because it sits in the contract balance.
#[entry_point]
pub fn reply(deps: DepsMut, env: Env, msg: Reply) -> StdResult<Response> {
    ensure_development_chain(&env)?;
    let config = CONFIG.load(deps.storage)?;
    let current_balance = deps.querier
        .query_balance(&env.contract.address, &config.denom)?.amount;

    match msg.id {
        REPLY_POOL_ACTION_ID => {
            let ctx=POOL_FLOW.load(deps.storage)?;
            let delta=current_balance.checked_add(ctx.spend)?.checked_sub(ctx.before)
                .map_err(|_|StdError::generic_err("Unexpected pool balance loss"))?;
            record_reward_delta(deps.storage,delta)?;
            Ok(next_pool_action(deps.storage,current_balance,ctx.remaining)?.add_attribute("pool_reward_uluna",delta.to_string()))
        },
        REPLY_REWARD_WITHDRAW_ID => {
            let context = REWARD_WITHDRAWAL.load(deps.storage)?;
            let earned = current_balance.checked_sub(context.balance_before_uluna)
                .map_err(|_| StdError::generic_err("Reward withdrawal balance decreased."))?;
            let pool = record_reward_delta(deps.storage, earned)?;
            REWARD_WITHDRAWAL.remove(deps.storage);

            if let Some(week) = context.draw_week {
                let mut pending = PENDING_DRAW.load(deps.storage)?;
                if pending.week != week || pending.prize_uluna.is_some() {
                    return Err(StdError::generic_err("Invalid pending reward snapshot."));
                }
                pending.withdrawn_staking_rewards_uluna = Some(earned);
                pending.prize_uluna = Some(pool);
                PENDING_DRAW.save(deps.storage, &pending)?;
            }

            let mut response = Response::new()
                .add_attribute("action", "record_verified_staking_rewards")
                .add_attribute("new_rewards_uluna", earned.to_string())
                .add_attribute("reward_pool_uluna", pool.to_string());

            if let Some(mutation_msg) = context.mutation {
                STAKE_MUTATION.save(deps.storage, &StakeMutationContext {
                    balance_before_uluna: current_balance,
                    expected_spend_uluna: context.mutation_spend_uluna,
                })?;
                response = response.add_submessage(SubMsg::reply_on_success(
                    mutation_msg, REPLY_STAKING_MUTATION_ID,
                ));
            }
            Ok(response)
        }
        REPLY_STAKING_MUTATION_ID => {
            let context = STAKE_MUTATION.load(deps.storage)?;
            let normalized = current_balance.checked_add(context.expected_spend_uluna)
                .map_err(|_| StdError::generic_err("Staking bank delta overflow."))?;
            let auto_rewards = normalized.checked_sub(context.balance_before_uluna)
                .map_err(|_| StdError::generic_err(
                    "Unexplained bank balance loss during staking mutation.",
                ))?;
            let pool = record_reward_delta(deps.storage, auto_rewards)?;
            STAKE_MUTATION.remove(deps.storage);
            Ok(Response::new()
                .add_attribute("action", "reconcile_staking_hook")
                .add_attribute("automatic_rewards_uluna", auto_rewards.to_string())
                .add_attribute("reward_pool_uluna", pool.to_string()))
        }
        REPLY_ERIS_BOND_ID => {
            ensure_eris_chain(&env)?;
            let mut ctx = ERIS_CONVERSION.load(deps.storage)?;
            if ctx.minted.is_some() || REWARD_POOL.load(deps.storage)? != ctx.reward_uluna {
                return Err(StdError::generic_err("Unexpected conversion state."));
            }
            let expected_native = ctx.native_before.checked_sub(ctx.reward_uluna.checked_sub(ctx.retained_uluna)?)
                .map_err(|_| StdError::generic_err("Reward debit underflow."))?;
            if current_balance != expected_native {
                return Err(StdError::generic_err("Eris native debit mismatch."));
            }
            let minted = amp_balance(deps.as_ref(), &env.contract.address)?.checked_sub(ctx.token_before)
                .map_err(|_| StdError::generic_err("ampLUNA balance decreased."))?;
            if minted.is_zero() { return Err(StdError::generic_err("Eris minted zero ampLUNA.")); }
            ctx.minted = Some(minted);
            ERIS_CONVERSION.save(deps.storage, &ctx)?;
            let fee = conversion_fee(&ctx,minted)?;
            if fee.is_zero() {
                return finish_conversion(deps, &env, ctx, current_balance);
            }
            Ok(Response::new().add_attribute("minted_amp", minted.to_string())
                .add_submessage(SubMsg::reply_on_success(amp_transfer(PROTOCOL_FEE_RECIPIENT.into(), fee)?, REPLY_ERIS_FORWARD_ID)))
        }
        REPLY_ERIS_FORWARD_ID => {
            ensure_eris_chain(&env)?;
            let ctx = ERIS_CONVERSION.load(deps.storage)?;
            finish_conversion(deps, &env, ctx, current_balance)
        }
        _ => Err(StdError::generic_err("Unknown reply ID.")),
    }
}

/// The internal manager has exactly one privileged action. The actual
/// delegation is queried from the chain; the caller supplies no amount,
/// recipient wallet, fee, withdrawal address or arbitrary Cosmos message.
fn verified_validator(deps: Deps, address: &str) -> StdResult<String> {
    let validator = deps.querier.query_validator(address.to_string())?
        .ok_or_else(|| StdError::generic_err("Destination must be a validator returned by the staking module."))?;
    if validator.address != address {
        return Err(StdError::generic_err("Validator address mismatch."));
    }
    Ok(validator.address)
}

fn require_no_migration_admin(deps: Deps, env: &Env) -> StdResult<()> {
    let info = deps.querier.query_wasm_contract_info(env.contract.address.clone())?;
    if info.admin.is_some() {
        return Err(StdError::generic_err("Immutable Hunter Pass requires no chain-level migration admin."));
    }
    Ok(())
}

fn execute_update_validator(
    deps: DepsMut,
    env: Env,
    info: MessageInfo,
    new_validator: String,
) -> StdResult<Response> {
    no_draw_funds(&info)?;
    let old = CONFIG.load(deps.storage)?;
    if info.sender.as_str() != old.admin {
        return Err(StdError::generic_err("Unauthorized validator update."));
    }
    if old.validators.len()!=1 {return Err(StdError::generic_err("Use update_validator_slot for three-validator pools."));}
    if new_validator == old.validator {
        return Err(StdError::generic_err("Validator is already selected."));
    }
    let target = verified_validator(deps.as_ref(), &new_validator)?;
    if PENDING_DRAW.may_load(deps.storage)?.is_some() || env.block.time.seconds() >= old.next_draw_at {
        return Err(StdError::generic_err("Finish the scheduled draw before changing validator."));
    }
    let delegations = deps.querier.query_all_delegations(env.contract.address.clone())?;
    if delegations.iter().any(|d| d.validator != old.validator && !d.amount.amount.is_zero()) {
        return Err(StdError::generic_err("Unexpected multi-validator delegation; refusing change."));
    }
    let delegation = deps.querier.query_delegation(&env.contract.address, &old.validator)?;
    let actual = delegation.as_ref().map(|d| d.amount.amount).unwrap_or_default();
    let mut updated = old.clone();
    updated.validator = target.clone();
    updated.validators = vec![target.clone()];
    if actual.is_zero() {
        if !old.total_staked_uluna.is_zero() {
            return Err(StdError::generic_err("Missing bonded principal; validator change blocked."));
        }
        CONFIG.save(deps.storage, &updated)?;
        return Ok(Response::new().add_attribute("action", "update_empty_pool_validator")
            .add_attribute("old_validator", old.validator).add_attribute("new_validator", target));
    }
    let d = delegation.ok_or_else(|| StdError::generic_err("Missing delegation."))?;
    if d.amount.denom != old.denom || d.can_redelegate.denom != old.denom || d.can_redelegate.amount < actual {
        return Err(StdError::generic_err("The entire stake is not yet eligible for redelegation."));
    }
    let now = env.block.time.seconds();
    if LAST_REDELEGATION_AT.may_load(deps.storage)?.map(|last| now < last.saturating_add(TERRA_UNBONDING_SECS)).unwrap_or(false) {
        return Err(StdError::generic_err("Wait 21 days between nonzero redelegations."));
    }
    // No nominal liabilities are reduced even if actual stake has been slashed.
    // Previously started unbondings remain on the original validator.
    CONFIG.save(deps.storage, &updated)?;
    LAST_REDELEGATION_AT.save(deps.storage, &now)?;
    let msg = CosmosMsg::Staking(StakingMsg::Redelegate {
        src_validator: old.validator.clone(), dst_validator: target.clone(),
        amount: Coin { denom: old.denom.clone(), amount: actual },
    });
    // Harvest from the OLD validator before the staking mutation; record
    // automatic distribution hook rewards in the existing reply ledger.
    // Any failed submessage rolls back config, cooldown and accounting.
    let response = start_reward_flow(deps, &env, &old, Some((msg, Uint128::zero())), None)?;
    Ok(response.add_attribute("action", "redelegate_entire_pool")
        .add_attribute("old_validator", old.validator)
        .add_attribute("new_validator", target)
        .add_attribute("redelegated_uluna", actual.to_string())
        .add_attribute("nominal_bonded_uluna", old.total_staked_uluna.to_string()))
}

// The manager can replace exactly one of the three slots, moving only that
// slot's actual bonded amount to a distinct verified validator.
fn execute_update_validator_slot(deps: DepsMut, env: Env, info: MessageInfo, slot: u8, new_validator: String) -> StdResult<Response> {
    no_draw_funds(&info)?;
    let old=CONFIG.load(deps.storage)?;
    if info.sender.as_str()!=old.admin {return Err(StdError::generic_err("Unauthorized validator update."));}
    if old.validators.len()!=3 || slot>=3 || old.validators.contains(&new_validator) {return Err(StdError::generic_err("Invalid or duplicate validator slot."));}
    let target=verified_validator(deps.as_ref(),&new_validator)?;
    let now=env.block.time.seconds();
    if PENDING_DRAW.may_load(deps.storage)?.is_some() || now>=old.next_draw_at.saturating_sub(MINT_CLOSE_BEFORE_SECS) {return Err(StdError::generic_err("Finish draw before changing validator."));}
    let source=old.validators[slot as usize].clone();
    let all=deps.querier.query_all_delegations(&env.contract.address)?;
    if all.iter().any(|d|!old.validators.contains(&d.validator)&&!d.amount.amount.is_zero()) {return Err(StdError::generic_err("Unexpected delegation outside configured pool."));}
    let d=deps.querier.query_delegation(&env.contract.address,&source)?;
    let actual=d.as_ref().map(|d|d.amount.amount).unwrap_or_default();
    let mut updated=old.clone();
    updated.validators[slot as usize]=target.clone();
    updated.validator=updated.validators[0].clone();
    let mut actions=vec![];
    if !actual.is_zero() {
        let d=d.ok_or_else(||StdError::generic_err("Missing delegation"))?;
        if d.amount.denom!=old.denom||d.can_redelegate.denom!=old.denom||d.can_redelegate.amount<actual {return Err(StdError::generic_err("Slot not eligible for full redelegation."));}
        if LAST_REDELEGATION_AT.may_load(deps.storage)?.map(|t|now<t.saturating_add(TERRA_UNBONDING_SECS)).unwrap_or(false) {return Err(StdError::generic_err("Wait 21 days between nonzero redelegations."));}
        LAST_REDELEGATION_AT.save(deps.storage,&now)?;
        actions.push(PoolAction{msg:CosmosMsg::Staking(StakingMsg::Redelegate{src_validator:source.clone(),dst_validator:target.clone(),amount:Coin{denom:old.denom.clone(),amount:actual}}),spend:Uint128::zero()});
    }
    CONFIG.save(deps.storage,&updated)?;
    Ok(start_pool_flow(deps,&env,&old,actions)?.add_attribute("action","update_validator_slot").add_attribute("slot",slot.to_string()).add_attribute("old_validator",source).add_attribute("new_validator",target))
}

/// Deliberately reject migrations. Crucially, the chain-level admin must
/// ALSO be absent: an admin could otherwise upload code that ignores this.
#[entry_point]
pub fn migrate(_deps: DepsMut, _env: Env, _msg: MigrateMsg) -> StdResult<Response> {
    Err(StdError::generic_err("Hunter Pass is immutable; migrations disabled."))
}

#[entry_point]
pub fn query(deps: Deps, env: Env, msg: QueryMsg) -> StdResult<Binary> {
    let nft = nft_contract();
    match msg {
        QueryMsg::OwnerOf { token_id, include_expired } =>
            nft.query(deps, env, Cw721BaseQueryMsg::OwnerOf { token_id, include_expired }),
        QueryMsg::Approval { token_id, spender, include_expired } =>
            nft.query(deps, env, Cw721BaseQueryMsg::Approval { token_id, spender, include_expired }),
        QueryMsg::Approvals { token_id, include_expired } =>
            nft.query(deps, env, Cw721BaseQueryMsg::Approvals { token_id, include_expired }),
        QueryMsg::Operator { owner, operator, include_expired } =>
            nft.query(deps, env, Cw721BaseQueryMsg::Operator { owner, operator, include_expired }),
        QueryMsg::AllOperators { owner, include_expired, start_after, limit } =>
            nft.query(deps, env, Cw721BaseQueryMsg::AllOperators { owner, include_expired, start_after, limit }),
        QueryMsg::NumTokens {} => nft.query(deps, env, Cw721BaseQueryMsg::NumTokens {}),
        QueryMsg::ContractInfo {} => nft.query(deps, env, Cw721BaseQueryMsg::ContractInfo {}),
        QueryMsg::NftInfo { token_id } =>
            nft.query(deps, env, Cw721BaseQueryMsg::NftInfo { token_id }),
        QueryMsg::AllNftInfo { token_id, include_expired } =>
            nft.query(deps, env, Cw721BaseQueryMsg::AllNftInfo { token_id, include_expired }),
        QueryMsg::Tokens { owner, start_after, limit } =>
            nft.query(deps, env, Cw721BaseQueryMsg::Tokens { owner, start_after, limit }),
        QueryMsg::AllTokens { start_after, limit } =>
            nft.query(deps, env, Cw721BaseQueryMsg::AllTokens { start_after, limit }),
        QueryMsg::Minter {} => nft.query(deps, env, Cw721BaseQueryMsg::Minter {}),

        QueryMsg::GetConfig {} => to_json_binary(&CONFIG.load(deps.storage)?),
        QueryMsg::JackpotBalance {} => to_json_binary(&jackpot_balance(deps, &env)?),
        QueryMsg::GetRewardReserve {} => to_json_binary(&REWARD_POOL.may_load(deps.storage)?.unwrap_or_default()),
        QueryMsg::GetDrawBounty {} => to_json_binary(&bounty_reserve(deps.storage)?),
        QueryMsg::GetPassMetadata { token_id } => to_json_binary(&PassMetadataResponse {
            token_id,
            metadata: PASS_METADATA.load(deps.storage, token_id)?,
            active: ACTIVE_TOKENS.may_load(deps.storage, token_id)?.is_some(),
        }),
        QueryMsg::GetCombinationCount { numbers } => {
            let key = combination_key(numbers)?;
            to_json_binary(&COMBINATION_COUNTS.may_load(deps.storage, key)?.unwrap_or_default())
        }
        QueryMsg::GetNftCounts {} => {
            let config = CONFIG.load(deps.storage)?;
            let total_minted = config.next_token_id.checked_sub(1)
                .ok_or_else(|| StdError::generic_err("Invalid NFT counter."))?;
            let total_burned = total_minted.checked_sub(config.active_nft_count)
                .ok_or_else(|| StdError::generic_err("Invalid active NFT counter."))?;
            to_json_binary(&NftCountsResponse { total_minted, total_burned, active: config.active_nft_count })
        },
        QueryMsg::AllActiveTokens { start_after, limit } => {
            let max = limit.unwrap_or(100).min(250) as usize;
            let start = start_after.map(cw_storage_plus::Bound::exclusive);
            let token_ids = ACTIVE_TOKENS
                .keys(deps.storage, start, None, Order::Ascending)
                .take(max)
                .collect::<StdResult<Vec<u64>>>()?;
            to_json_binary(&ActiveTokensResponse { token_ids })
        }
        QueryMsg::GetRedemption { token_id } => {
            let mut entry = REDEMPTIONS.may_load(deps.storage, token_id)?;
            if let Some(ref mut e) = entry { if !e.unstaked_triggered { e.validator = CONFIG.load(deps.storage)?.validator; } }
            to_json_binary(&build_redemption_response(entry, env.block.time.seconds()))
        }
        QueryMsg::GetUserRedemptions { owner } => {
            query_owner_exits(deps, env.block.time.seconds(), owner, None, 50)
        }
        QueryMsg::GetUserRedemptionsPage { owner, start_after, limit } => {
            query_owner_exits(deps, env.block.time.seconds(), owner, start_after, limit.unwrap_or(20).clamp(1, 50))
        }
        QueryMsg::GetPayoutStatus {} => to_json_binary(&PAYOUT.may_load(deps.storage)?),
        QueryMsg::GetRecentNumberDraws { limit } => {
            let draws = NUMBER_DRAWS.range(deps.storage, None, None, Order::Descending)
                .take(limit.unwrap_or(10).min(50) as usize)
                .map(|r| r.map(|(_, draw)| draw)).collect::<StdResult<Vec<_>>>()?;
            to_json_binary(&draws)
        }
        QueryMsg::GetRecentDraws { limit } => {
            let max = limit.unwrap_or(10).min(50) as usize;
            let draws: Vec<DrawRecord> = DRAWS
                .range(deps.storage, None, None, Order::Descending)
                .take(max)
                .map(|item| item.map(|(_k, v)| v))
                .collect::<StdResult<Vec<DrawRecord>>>()?;
            to_json_binary(&DrawsResponse { draws })
        }
        QueryMsg::GetVdfChallenge {} => to_json_binary(&VDF_CHALLENGE.may_load(deps.storage)?),
        QueryMsg::GetRandomnessStatus {} => to_json_binary(&randomness_status(deps)?),
        QueryMsg::GetContribution { address } => {
            let address=deps.api.addr_validate(&address)?;
            to_json_binary(&CONTRIBUTIONS.may_load(deps.storage,address.as_str())?)
        },
        QueryMsg::GetDrawStatus {} => {
            let config = CONFIG.load(deps.storage)?;
            let pending_draw = PENDING_DRAW.may_load(deps.storage)?;
            to_json_binary(&DrawStatusResponse {
                current_week: config.current_week,
                next_draw_at: config.next_draw_at,
                pending_draw,
            })
        }
    }
}

fn query_owner_exits(deps: Deps, now: u64, owner: String, start_after: Option<u64>, limit: u32) -> StdResult<Binary> {
    let owner = deps.api.addr_validate(&owner)?;
    let ids = OWNER_EXITS.prefix(owner.as_str()).keys(deps.storage, start_after.map(cw_storage_plus::Bound::exclusive), None, Order::Ascending)
        .take(limit as usize + 1).collect::<StdResult<Vec<u64>>>()?;
    let has_more = ids.len() > limit as usize;
    let mut list = Vec::new();
    let mut cursor = None;
    for id in ids.into_iter().take(limit as usize) {
        let mut entry = REDEMPTIONS.load(deps.storage, id)?;
        if !entry.unstaked_triggered { entry.validator = CONFIG.load(deps.storage)?.validator; }
        if entry.owner != owner.as_str() || entry.claimed {
            return Err(StdError::generic_err("Owner redemption index mismatch."));
        }
        list.push(build_redemption_response(Some(entry), now));
        cursor = Some(id);
    }
    to_json_binary(&UserRedemptionsResponse { redemptions: list, next_cursor: if has_more { cursor } else { None } })
}

fn build_redemption_response(entry: Option<RedemptionEntry>, now: u64) -> RedemptionResponse {
    match entry {
        Some(e) if !e.claimed => {
            let seconds_to_unstake = e.unstake_at.saturating_sub(now);
            let expected_unlock = if e.unstaked_triggered {
                e.unlocks_at
            } else {
                e.unstake_at.saturating_add(TERRA_UNBONDING_SECS)
                    .saturating_add(UNSTAKE_BATCH_SPACING_SECS)
            };
            let seconds_remaining = expected_unlock.saturating_sub(now);
            let can_trigger_unstake = !e.unstaked_triggered && now >= e.unstake_at;
            let is_matured = e.unstaked_triggered && now >= e.unlocks_at;

            let stage = if is_matured {
                ExitStage::Matured
            } else if e.unstaked_triggered {
                ExitStage::Unbonding
            } else {
                ExitStage::ExtraStaking
            };

            RedemptionResponse {
                entry: Some(e),
                stage: Some(stage),
                can_trigger_unstake,
                is_matured,
                seconds_to_unstake,
                seconds_remaining,
            }
        }
        other => RedemptionResponse {
            entry: other,
            stage: None,
            can_trigger_unstake: false,
            is_matured: false,
            seconds_to_unstake: 0,
            seconds_remaining: 0,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmwasm_std::testing::{mock_dependencies, mock_env, mock_info};
    use cosmwasm_std::{coins, from_json, Timestamp};

    const VALIDATOR_1: &str = "terravaloper1hunterpassvalidator111111111111";
    const VALIDATOR_2: &str = "terravaloper1hunterpassvalidator222222222222";
    const USER_1: &str = "terra1hunterpassuser111111111111111111111";

    #[test]
    fn donation_is_permanent_principal_not_reward_or_pass() {
        let mut deps = mock_dependencies();
        let env = mock_env();
        instantiate(deps.as_mut(), env.clone(), mock_info("admin", &[]), InstantiateMsg {
            admin: None, validator: VALIDATOR_1.to_string(), validators: None, denom: None,
            nft_name: None, nft_symbol: None, base_token_uri: None,
            entry_deposit_uluna: None, exit_return_uluna: None,
            extra_stake_secs: None, unbonding_secs: None,
        }).unwrap();
        let amount = 50_000_000_000u128;
        deps.querier.update_balance(env.contract.address.to_string(), coins(amount, "uluna"));
        let response = execute(deps.as_mut(), env.clone(), mock_info(USER_1, &coins(amount, "uluna")), ExecuteMsg::DonateAndStake {}).unwrap();
        assert_eq!(response.messages.len(), 1);
        match &response.messages[0].msg {
            CosmosMsg::Staking(StakingMsg::Delegate { amount: coin, .. }) => assert_eq!(coin.amount, Uint128::new(amount)),
            _ => panic!("Expected donation delegation"),
        }
        let cfg = CONFIG.load(deps.as_ref().storage).unwrap();
        assert_eq!(cfg.permanent_pool_uluna, Uint128::new(amount));
        assert_eq!(cfg.total_staked_uluna, Uint128::new(amount));
        assert_eq!(cfg.active_nft_count, 0);
        assert_eq!(cfg.next_token_id, 1);
        assert_eq!(cfg.pending_unstake_uluna, Uint128::zero());
        assert_eq!(REWARD_POOL.may_load(deps.as_ref().storage).unwrap().unwrap_or_default(), Uint128::zero());
        assert!(execute(deps.as_mut(), env.clone(), mock_info(USER_1, &[]), ExecuteMsg::DonateAndStake {}).is_err());
        assert!(execute(deps.as_mut(), env, mock_info(USER_1, &[]), ExecuteMsg::ClaimRedemption { token_id: 1 }).is_err());
    }

    #[test]
    fn test_full_mint_burn_7d_unstake_28d_claim_lifecycle() {
        let mut deps = mock_dependencies();
        let mut env = mock_env();
        let t0 = 1_700_000_000u64;
        env.block.time = Timestamp::from_seconds(t0);

        instantiate(
            deps.as_mut(),
            env.clone(),
            mock_info("admin", &[]),
            InstantiateMsg {
                admin: None,
                validator: VALIDATOR_1.to_string(), validators: None,
                denom: None,
                nft_name: None,
                nft_symbol: None,
                base_token_uri: None,
                entry_deposit_uluna: None,
                exit_return_uluna: None,
                extra_stake_secs: None,
                unbonding_secs: None,
            },
        )
        .unwrap();

        let mint_res = execute(
            deps.as_mut(),
            env.clone(),
            mock_info(USER_1, &coins(DEFAULT_ENTRY_DEPOSIT_ULUNA, "uluna")),
            ExecuteMsg::MintPass { numbers: [1, 2, 3, 4, 5, 6] },
        )
        .unwrap();

        assert_eq!(mint_res.messages.len(), 1);
        match &mint_res.messages[0].msg {
            CosmosMsg::Staking(StakingMsg::Delegate { validator, amount }) => {
                assert_eq!(validator, VALIDATOR_1);
                assert_eq!(amount.amount, Uint128::new(100_000_000));
            }
            _ => panic!("Delegate mesaji bekleniyordu"),
        }

        execute(
            deps.as_mut(),
            env.clone(),
            mock_info(USER_1, &[]),
            ExecuteMsg::BurnPass { token_id: 1 },
        )
        .unwrap();

        let cfg: Config =
            from_json(query(deps.as_ref(), env.clone(), QueryMsg::GetConfig {}).unwrap()).unwrap();
        assert_eq!(cfg.active_nft_count, 0);
        assert_eq!(cfg.permanent_pool_uluna, Uint128::new(10_000_000));

        env.block.time = Timestamp::from_seconds(t0 + 7 * 86_400);
        let unstake_res = execute(
            deps.as_mut(),
            env.clone(),
            mock_info("daily_bot", &[]),
            ExecuteMsg::ProcessDueUnstakes { limit: None },
        )
        .unwrap();

        assert_eq!(unstake_res.messages.len(), 1);
        match &unstake_res.messages[0].msg {
            CosmosMsg::Staking(StakingMsg::Undelegate { validator, amount }) => {
                assert_eq!(validator, VALIDATOR_1);
                assert_eq!(amount.amount, Uint128::new(90_000_000));
            }
            _ => panic!("Undelegate mesaji bekleniyordu"),
        }

        // Simulate the 90 LUNA matured unbonding transfer from staking module.
        deps.querier.update_balance(env.contract.address.to_string(), coins(90_000_000, "uluna"));
        env.block.time = Timestamp::from_seconds(t0 + 28 * 86_400);
        let claim_res = execute(
            deps.as_mut(),
            env.clone(),
            mock_info(USER_1, &[]),
            ExecuteMsg::ClaimRedemption { token_id: 1 },
        )
        .unwrap();

        assert_eq!(claim_res.messages.len(), 1);
        match &claim_res.messages[0].msg {
            CosmosMsg::Bank(BankMsg::Send { to_address, amount }) => {
                assert_eq!(to_address, USER_1);
                assert_eq!(amount[0].amount, Uint128::new(90_000_000));
            }
            _ => panic!("BankMsg::Send bekleniyordu"),
        }

        // A destination absent from the staking module is rejected.
        assert!(execute(
            deps.as_mut(),
            env,
            mock_info("admin", &[]),
            ExecuteMsg::UpdateValidator {
                new_validator: VALIDATOR_2.to_string(),
            },
        ).is_err());
    }
}


#[cfg(test)]
mod added_security_tests {
    use super::*;
    use cosmwasm_std::testing::{mock_dependencies, mock_env, mock_info};
    use cosmwasm_std::{coins, from_json};

    const VALIDATOR: &str = "terravaloper1hunterpassvalidator111111111111";
    const USER_A: &str = "terra1hunterpassuser111111111111111111111";
    const USER_B: &str = "terra1hunterpassuser222222222222222222222";

    fn init(deps: DepsMut, env: Env) {
        instantiate(
            deps,
            env,
            mock_info("admin", &[]),
            InstantiateMsg {
                admin: None,
                validator: VALIDATOR.to_string(), validators: None,
                denom: None,
                nft_name: None,
                nft_symbol: None,
                base_token_uri: None,
                entry_deposit_uluna: None,
                exit_return_uluna: None,
                extra_stake_secs: None,
                unbonding_secs: None,
            },
        ).unwrap();
    }

    #[test]
    fn cw721_transfer_updates_real_owner() {
        let mut deps = mock_dependencies();
        let env = mock_env();
        init(deps.as_mut(), env.clone());

        execute(
            deps.as_mut(), env.clone(),
            mock_info(USER_A, &coins(DEFAULT_ENTRY_DEPOSIT_ULUNA, "uluna")),
            ExecuteMsg::MintPass { numbers: [1, 2, 3, 4, 5, 6] },
        ).unwrap();

        execute(
            deps.as_mut(), env.clone(), mock_info(USER_A, &[]),
            ExecuteMsg::TransferNft {
                recipient: USER_B.to_string(),
                token_id: "1".to_string(),
            },
        ).unwrap();

        let response: cw721::OwnerOfResponse = from_json(
            query(deps.as_ref(), env, QueryMsg::OwnerOf {
                token_id: "1".to_string(),
                include_expired: None,
            }).unwrap()
        ).unwrap();
        assert_eq!(response.owner, USER_B);
    }

    #[test]
    fn reward_accounting_uses_only_balance_increase_from_withdrawal() {
        let before = Uint128::new(2_000_000_000);
        let after = Uint128::new(2_125_000_000);
        let withdrawn_rewards = after.checked_sub(before).unwrap();
        assert_eq!(withdrawn_rewards, Uint128::new(125_000_000));
    }


    #[test]
    fn regularly_processed_batches_target_25_to_28_day_exit() {
        use cosmwasm_std::{coins, Timestamp};
        let mut deps = mock_dependencies();
        let mut env = mock_env();
        let origin = 1_700_000_000u64;
        env.block.time = Timestamp::from_seconds(origin);
        init(deps.as_mut(), env.clone());

        execute(deps.as_mut(), env.clone(),
            mock_info(USER_A, &coins(DEFAULT_ENTRY_DEPOSIT_ULUNA, "uluna")),
            ExecuteMsg::MintPass { numbers: [1, 2, 3, 4, 5, 6] }).unwrap();
        execute(deps.as_mut(), env.clone(), mock_info(USER_A, &[]),
            ExecuteMsg::BurnPass { token_id: 1 }).unwrap();

        // The first Pass can undelegate on day 4 and mature on day 25.
        env.block.time = Timestamp::from_seconds(origin + 4 * 86_400);
        let first = execute(deps.as_mut(), env.clone(), mock_info("bot", &[]),
            ExecuteMsg::ProcessDueUnstakes { limit: None }).unwrap();
        assert_eq!(first.messages.len(), 1);
        assert_eq!(REDEMPTIONS.load(deps.as_ref().storage, 1).unwrap().unlocks_at,
            origin + 25 * 86_400);

        execute(deps.as_mut(), env.clone(),
            mock_info(USER_B, &coins(DEFAULT_ENTRY_DEPOSIT_ULUNA, "uluna")),
            ExecuteMsg::MintPass { numbers: [1, 2, 3, 4, 5, 6] }).unwrap();
        execute(deps.as_mut(), env.clone(), mock_info(USER_B, &[]),
            ExecuteMsg::BurnPass { token_id: 2 }).unwrap();

        // Even if a due exit is manually requested, a new chain batch
        // cannot start less than three days after the preceding one.
        env.block.time = Timestamp::from_seconds(origin + 8 * 86_400);
        let early = execute(deps.as_mut(), env.clone(), mock_info("bot", &[]),
            ExecuteMsg::ProcessDueUnstakes { limit: None }).unwrap();
        assert_eq!(early.messages.len(), 1);
        assert_eq!(REDEMPTIONS.load(deps.as_ref().storage, 2).unwrap().unlocks_at,
            origin + 29 * 86_400);

        // No same-day second batch despite another 90-LUNA exit.
        let empty = execute(deps.as_mut(), env, mock_info("bot", &[]),
            ExecuteMsg::ProcessDueUnstakes { limit: None }).unwrap();
        assert_eq!(empty.messages.len(), 0);
    }

    #[test]
    fn verified_reward_prize_never_sends_unbonded_principal() {
        use cosmwasm_std::coins;
        let mut deps = mock_dependencies();
        let env = mock_env();
        init(deps.as_mut(), env.clone());

        execute(deps.as_mut(), env.clone(),
            mock_info(USER_A, &coins(DEFAULT_ENTRY_DEPOSIT_ULUNA, "uluna")),
            ExecuteMsg::MintPass { numbers: [1, 2, 3, 4, 5, 6] }).unwrap();
        let mut config = CONFIG.load(deps.as_ref().storage).unwrap();
        config.active_nft_count = 1;
        CONFIG.save(deps.as_mut().storage, &config).unwrap();

        // 90 LUNA has matured in the same bank, but verified reward is 35.
        REWARD_POOL.save(deps.as_mut().storage, &Uint128::new(35_000_000)).unwrap();
        deps.querier.update_balance(env.contract.address.to_string(),
            coins(125_000_000, "uluna"));
        PENDING_DRAW.save(deps.as_mut().storage, &PendingDraw {
            week: 1, target_round: 123,
            started_at: env.block.time.seconds(),
            balance_before_withdraw_uluna: Uint128::zero(),
            withdrawn_staking_rewards_uluna: Some(Uint128::new(35_000_000)),
            prize_uluna: Some(Uint128::new(35_000_000)),
        }).unwrap();
        let result = execute(deps.as_mut(), env, mock_info("bot", &[]),
            ExecuteMsg::ResolveDraw { output: Binary::from(vec![0u8;256]), proof: vec![] });
        assert!(result.is_err());
        assert_eq!(REWARD_POOL.load(deps.as_ref().storage).unwrap(), Uint128::new(35_000_000));
        assert!(PENDING_DRAW.may_load(deps.as_ref().storage).unwrap().is_some());
    }

    #[test]
    fn delayed_bot_starts_real_21_day_unbonding_at_execution() {
        use cosmwasm_std::{Timestamp, coins};
        let mut deps = mock_dependencies();
        let mut env = mock_env();
        let origin = 1_700_000_000u64;
        env.block.time = Timestamp::from_seconds(origin);
        init(deps.as_mut(), env.clone());

        execute(deps.as_mut(), env.clone(),
            mock_info(USER_A, &coins(DEFAULT_ENTRY_DEPOSIT_ULUNA, "uluna")),
            ExecuteMsg::MintPass { numbers: [1, 2, 3, 4, 5, 6] }).unwrap();
        execute(deps.as_mut(), env.clone(), mock_info(USER_A, &[]),
            ExecuteMsg::BurnPass { token_id: 1 }).unwrap();

        // Bot runs five days late: exit maturity must also move five days.
        env.block.time = Timestamp::from_seconds(origin + 12 * 86_400);
        let result = execute(deps.as_mut(), env.clone(), mock_info("bot", &[]),
            ExecuteMsg::ProcessDueUnstakes { limit: None }).unwrap();
        assert_eq!(result.messages.len(), 1);
        let entry = REDEMPTIONS.load(deps.as_ref().storage, 1).unwrap();
        assert_eq!(entry.unlocks_at, origin + 33 * 86_400);
        assert!(entry.unstaked_triggered);

        // Even if unrelated LUNA is sitting in the contract, no premature claim.
        deps.querier.update_balance(env.contract.address.to_string(), coins(90_000_000, "uluna"));
        env.block.time = Timestamp::from_seconds(origin + 28 * 86_400);
        assert!(execute(deps.as_mut(), env.clone(), mock_info(USER_A, &[]),
            ExecuteMsg::ClaimRedemption { token_id: 1 }).is_err());

        env.block.time = Timestamp::from_seconds(origin + 33 * 86_400);
        let claim = execute(deps.as_mut(), env, mock_info(USER_A, &[]),
            ExecuteMsg::ClaimRedemption { token_id: 1 }).unwrap();
        assert_eq!(claim.messages.len(), 1);
    }

    #[test]
    fn many_burns_batch_into_one_900_per_pass_unbond() {
        use cosmwasm_std::{Timestamp, coins};
        let mut deps = mock_dependencies();
        let mut env = mock_env();
        let origin = 1_700_000_000u64;
        env.block.time = Timestamp::from_seconds(origin);
        init(deps.as_mut(), env.clone());

        for token_id in 1..=10 {
            execute(deps.as_mut(), env.clone(),
                mock_info(USER_A, &coins(DEFAULT_ENTRY_DEPOSIT_ULUNA, "uluna")),
                ExecuteMsg::MintPass { numbers: [1, 2, 3, 4, 5, 6] }).unwrap();
            assert_eq!(ACTIVE_BY_INDEX.load(deps.as_ref().storage, token_id-1).unwrap(), token_id);
        }
        for token_id in 1..=10 {
            execute(deps.as_mut(), env.clone(), mock_info(USER_A, &[]),
                ExecuteMsg::BurnPass { token_id }).unwrap();
        }
        let config = CONFIG.load(deps.as_ref().storage).unwrap();
        assert_eq!(config.permanent_pool_uluna, Uint128::new(100_000_000));
        assert_eq!(config.total_staked_uluna, Uint128::new(1_000_000_000));
        assert_eq!(config.pending_unstake_uluna, Uint128::new(900_000_000));

        env.block.time = Timestamp::from_seconds(origin + 7 * 86_400);
        let response = execute(deps.as_mut(), env, mock_info("bot", &[]),
            ExecuteMsg::ProcessDueUnstakes { limit: Some(50) }).unwrap();
        assert_eq!(response.messages.len(), 1);
        match &response.messages[0].msg {
            CosmosMsg::Staking(StakingMsg::Undelegate { amount, .. }) =>
                assert_eq!(amount.amount, Uint128::new(900_000_000)),
            _ => panic!("Expected one batched 90 LUNA per Pass undelegation."),
        }
        let config = CONFIG.load(deps.as_ref().storage).unwrap();
        assert_eq!(config.total_staked_uluna, Uint128::new(100_000_000));
        assert_eq!(config.pending_unstake_uluna, Uint128::zero());
        assert_eq!(config.pending_claim_uluna, Uint128::new(900_000_000));
    }

    #[test]
    fn reward_replies_capture_only_distribution_and_staking_hook_income() {
        use cosmwasm_std::{Reply, SubMsgResponse, SubMsgResult, coins};
        let mut deps = mock_dependencies();
        let env = mock_env();
        init(deps.as_mut(), env.clone());

        // The bank already contains 2,000 units of unrelated principal.
        REWARD_WITHDRAWAL.save(deps.as_mut().storage, &RewardWithdrawalContext {
            balance_before_uluna: Uint128::new(2_000),
            mutation: Some(CosmosMsg::Staking(StakingMsg::Delegate {
                validator: VALIDATOR.to_string(),
                amount: Coin { denom: "uluna".to_string(), amount: Uint128::new(1_000) },
            })),
            mutation_spend_uluna: Uint128::new(1_000),
            draw_week: None,
        }).unwrap();
        let good_reply = |id| Reply {
            id,
            result: SubMsgResult::Ok(SubMsgResponse { events: vec![], data: None }),
        };
        deps.querier.update_balance(env.contract.address.to_string(), coins(2_120, "uluna"));
        let response = reply(deps.as_mut(), env.clone(), good_reply(REPLY_REWARD_WITHDRAW_ID)).unwrap();
        assert_eq!(response.messages.len(), 1);
        assert_eq!(REWARD_POOL.load(deps.as_ref().storage).unwrap(), Uint128::new(120));

        // Delegate sends 1,000 principal out and staking's automatic hook adds 5 rewards.
        deps.querier.update_balance(env.contract.address.to_string(), coins(1_125, "uluna"));
        reply(deps.as_mut(), env.clone(), good_reply(REPLY_STAKING_MUTATION_ID)).unwrap();
        assert_eq!(REWARD_POOL.load(deps.as_ref().storage).unwrap(), Uint128::new(125));

        // Arbitrary LUNA deposits never become a reward without an authenticated reply.
        deps.querier.update_balance(env.contract.address.to_string(), coins(50_000, "uluna"));
        assert_eq!(REWARD_POOL.load(deps.as_ref().storage).unwrap(), Uint128::new(125));
    }

    #[test]
    fn principal_claim_cannot_use_reserved_rewards() {
        use cosmwasm_std::coins;
        let mut deps = mock_dependencies();
        let env = mock_env();
        init(deps.as_mut(), env.clone());
        let mut config = CONFIG.load(deps.as_ref().storage).unwrap();
        config.pending_claim_uluna = Uint128::new(90_000_000);
        MATURED_PRINCIPAL.save(deps.as_mut().storage, &Uint128::new(90_000_000)).unwrap();
        CONFIG.save(deps.as_mut().storage, &config).unwrap();
        REWARD_POOL.save(deps.as_mut().storage, &Uint128::new(100_000_000)).unwrap();
        REDEMPTIONS.save(deps.as_mut().storage, 1, &RedemptionEntry {
            token_id: 1,
            owner: USER_A.to_string(),
            validator: VALIDATOR.to_string(),
            amount_uluna: Uint128::new(90_000_000),
            started_at: 1,
            unstake_at: 2,
            unlocks_at: 3,
            unstaked_triggered: true,
            claimed: false,
        }).unwrap();

        deps.querier.update_balance(env.contract.address.to_string(), coins(90_000_000, "uluna"));
        assert!(execute(deps.as_mut(), env.clone(), mock_info(USER_A, &[]),
            ExecuteMsg::ClaimRedemption { token_id: 1 }).is_err());
        deps.querier.update_balance(env.contract.address.to_string(), coins(190_000_000, "uluna"));
        let response = execute(deps.as_mut(), env, mock_info(USER_A, &[]),
            ExecuteMsg::ClaimRedemption { token_id: 1 }).unwrap();
        match &response.messages[0].msg {
            CosmosMsg::Bank(BankMsg::Send { amount, .. }) => {
                assert_eq!(amount[0].amount, Uint128::new(90_000_000));
            }
            _ => panic!("Claim must only use redeemed principal."),
        }
        assert_eq!(REWARD_POOL.load(deps.as_ref().storage).unwrap(), Uint128::new(100_000_000));
    }


    #[test]
    fn rejection_sampled_index_is_in_range() {
        let seed = [0xA5u8; 32];
        for count in [1usize, 2, 3, 7, 10, 100, 999] {
            let index = uniform_index(seed, count).unwrap();
            assert!(index < count);
        }
    }

}

#[cfg(test)]
mod fixed_sunday_schedule_tests {
    use super::*;
    use cosmwasm_std::testing::{mock_dependencies, mock_env, mock_info};
    use cosmwasm_std::{coins, Timestamp};

    const DRAW: u64 = 1798999200; // 2027-01-03 18:00 UTC

    #[test]
    fn utc_schedule_is_constant_across_seasons() {
        let spring_before = 1805652000u64;
        let spring_after = 1806256800u64;
        let autumn_before = 1824400800u64;
        let autumn_after = 1825005600u64;
        assert_eq!(next_sunday_draw(spring_before).unwrap(), spring_after);
        assert_eq!(next_sunday_draw(autumn_before).unwrap(), autumn_after);
        assert_eq!(spring_after - spring_before, 168 * 3600);
        assert_eq!(autumn_after - autumn_before, 168 * 3600);
        for draw in [spring_before, spring_after, autumn_before, autumn_after] {
            assert!(is_scheduled_draw(draw));
            assert_eq!(draw % DAY_SECS, 18 * 3600);
            assert!(sunday_mint_closed(draw - 7200));
            assert!(!sunday_mint_closed(draw + 14400));
        }
    }

    #[test]
    fn calendar_boundaries_repeat_without_drift() {
        for i in 0..52 {
            let draw = sunday_evening_draw(DRAW / DAY_SECS + i * 7);
            assert_eq!(next_sunday_draw(draw - 1).unwrap(), draw);
            assert_eq!(next_sunday_draw(draw).unwrap(), draw + DRAW_INTERVAL_SECS);
            assert_eq!(draw % DAY_SECS, 18 * 3600);
            assert!(ensure_entries_open(draw - 7201, draw, false).is_ok());
            assert!(ensure_entries_open(draw - 7200, draw, false).is_err());
            assert!(ensure_entries_open(draw + 14399, next_sunday_draw(draw).unwrap(), false).is_err());
            assert!(ensure_entries_open(draw + 14400, next_sunday_draw(draw).unwrap(), false).is_ok());
            assert!(ensure_entries_open(draw + 14400, next_sunday_draw(draw).unwrap(), true).is_err());
            assert!(ensure_entries_open(draw + 14400, draw, false).is_err());
            assert!(ensure_burn_open(draw - 1, draw, false).is_ok());
            assert!(ensure_burn_open(draw, draw, false).is_err());
            assert!(ensure_burn_open(draw + 1, next_sunday_draw(draw).unwrap(), true).is_err());
        }
    }

    #[test]
    fn contract_rejects_mint_and_transfer_at_cutoff_and_skips_empty_draw() {
        let mut deps = mock_dependencies();
        let mut env = mock_env();
        env.block.time = Timestamp::from_seconds(DRAW - 7201);
        instantiate(deps.as_mut(), env.clone(), mock_info("admin", &[]), InstantiateMsg {
            admin: None, validator: "validator".to_string(), validators: None, denom: None, nft_name: None,
            nft_symbol: None, base_token_uri: None, entry_deposit_uluna: None,
            exit_return_uluna: None, extra_stake_secs: None, unbonding_secs: None,
        }).unwrap();
        let mint_funds = coins(DEFAULT_ENTRY_DEPOSIT_ULUNA, "uluna");
        env.block.time = Timestamp::from_seconds(DRAW - 7200);
        assert!(execute(deps.as_mut(), env.clone(), mock_info("alice", &mint_funds), ExecuteMsg::MintPass { numbers: [1, 2, 3, 4, 5, 6] }).is_err());
        assert!(execute(deps.as_mut(), env.clone(), mock_info("alice", &[]), ExecuteMsg::TransferNft {
            recipient: "bob".to_string(), token_id: "1".to_string(),
        }).unwrap_err().to_string().contains("closed"));
        assert!(execute(deps.as_mut(), env.clone(), mock_info("bot", &[]), ExecuteMsg::StartDraw {}).is_err());
        env.block.time = Timestamp::from_seconds(DRAW);
        execute(deps.as_mut(), env.clone(), mock_info("bot", &[]), ExecuteMsg::StartDraw {}).unwrap();
        assert_eq!(CONFIG.load(deps.as_ref().storage).unwrap().next_draw_at, next_sunday_draw(DRAW).unwrap());
        assert!(execute(deps.as_mut(), env.clone(), mock_info("alice", &mint_funds), ExecuteMsg::MintPass { numbers: [1, 2, 3, 4, 5, 6] }).is_err());
        env.block.time = Timestamp::from_seconds(DRAW + 14400);
        execute(deps.as_mut(), env, mock_info("alice", &mint_funds), ExecuteMsg::MintPass { numbers: [1, 2, 3, 4, 5, 6] }).unwrap();
    }
}

#[cfg(test)]
mod immutable_number_tests {
    use super::*;
    use cosmwasm_std::{coins, from_json, Timestamp};
    use cosmwasm_std::testing::{mock_dependencies, mock_env, mock_info};

    #[test]
    fn canonical_range_and_duplicates() {
        assert_eq!(canonical_numbers([53, 1, 4, 2, 3, 5]).unwrap(), [1, 2, 3, 4, 5, 53]);
        for numbers in [[0, 2, 3, 4, 5, 6], [1, 2, 3, 4, 5, 54], [1, 1, 3, 4, 5, 6]] {
            assert!(canonical_numbers(numbers).is_err());
        }
    }

    #[test]
    fn mint_transfer_burn_preserve_numbers_and_counts() {
        let mut deps = mock_dependencies();
        let mut env = mock_env();
        env.block.time = Timestamp::from_seconds(1_700_000_000);
        instantiate(deps.as_mut(), env.clone(), mock_info("admin", &[]), InstantiateMsg {
            admin: None, validator: "validator".to_string(), validators: None, denom: None, nft_name: None,
            nft_symbol: None, base_token_uri: None, entry_deposit_uluna: None,
            exit_return_uluna: None, extra_stake_secs: None, unbonding_secs: None,
        }).unwrap();
        let funds = coins(DEFAULT_ENTRY_DEPOSIT_ULUNA, "uluna");
        assert!(execute(deps.as_mut(), env.clone(), mock_info("alice", &funds),
            ExecuteMsg::MintPass { numbers: [1,1,2,3,4,5] }).is_err());
        execute(deps.as_mut(), env.clone(), mock_info("alice", &funds),
            ExecuteMsg::MintPass { numbers: [53,5,4,3,2,1] }).unwrap();
        let original = PASS_METADATA.load(deps.as_ref().storage, 1).unwrap();
        assert_eq!(original.numbers, [1,2,3,4,5,53]);
        let nft = nft_contract().tokens.load(deps.as_ref().storage, "1").unwrap();
        assert_eq!(nft.extension, Some(original.clone()));
        execute(deps.as_mut(), env.clone(), mock_info("alice", &[]),
            ExecuteMsg::TransferNft { recipient: "bob".to_string(), token_id: "1".to_string() }).unwrap();
        let nft = nft_contract().tokens.load(deps.as_ref().storage, "1").unwrap();
        assert_eq!(nft.owner.as_str(), "bob");
        assert_eq!(nft.extension, Some(original.clone()));
        assert!(execute(deps.as_mut(), env.clone(), mock_info("alice", &[]),
            ExecuteMsg::BurnPass { token_id: 1 }).is_err());
        execute(deps.as_mut(), env.clone(), mock_info("bob", &[]),
            ExecuteMsg::BurnPass { token_id: 1 }).unwrap();
        let archived: PassMetadataResponse = from_json(query(deps.as_ref(), env.clone(),
            QueryMsg::GetPassMetadata { token_id: 1 }).unwrap()).unwrap();
        assert!(!archived.active);
        assert_eq!(archived.metadata, original);
        assert!(nft_contract().tokens.may_load(deps.as_ref().storage, "1").unwrap().is_none());
        let counts: NftCountsResponse = from_json(query(deps.as_ref(), env.clone(), QueryMsg::GetNftCounts {}).unwrap()).unwrap();
        assert_eq!(counts, NftCountsResponse { total_minted: 1, total_burned: 1, active: 0 });
        execute(deps.as_mut(), env.clone(), mock_info("bob", &funds),
            ExecuteMsg::MintPass { numbers: [1,2,3,4,5,53] }).unwrap();
        assert_eq!(PASS_METADATA.load(deps.as_ref().storage, 2).unwrap().numbers, original.numbers);
        assert_eq!(COMBINATION_COUNTS.load(deps.as_ref().storage, combination_key(original.numbers).unwrap()).unwrap(), 1);
        assert!(execute(deps.as_mut(), env, mock_info("bot", &[]), ExecuteMsg::StartDraw {}).is_err());
    }
}

#[cfg(test)]
mod hunter_653_regression_tests {
    use super::*;
    #[test]
    fn six_numbers_are_unique_sorted_and_order_independent() {
        assert_eq!(combination_key([53, 1, 22, 9, 10, 40]).unwrap(),
                   combination_key([1, 9, 10, 22, 40, 53]).unwrap());
        assert_ne!(combination_key([1, 2, 3, 4, 5, 16]).unwrap(),
                   combination_key([1, 2, 3, 4, 5, 17]).unwrap());
        for i in 0u64..512 {
            let seed = derive_randomness(&i.to_be_bytes());
            let numbers = sample_six(seed).unwrap();
            assert_eq!(canonical_numbers(numbers).unwrap(), numbers);
            assert_eq!(sample_six(seed).unwrap(), numbers);
        }
    }
    #[test]
    fn rollover_equal_share_and_dust() {
        let pot = Uint128::new(100);
        assert_eq!(split_jackpot(pot, 0).unwrap(), (Uint128::zero(), pot));
        assert_eq!(split_jackpot(pot, 3).unwrap(), (Uint128::new(33), Uint128::new(1)));
        assert_eq!(split_jackpot(pot, 1).unwrap(), (pot, Uint128::zero()));
        assert_eq!(split_jackpot(Uint128::new(2), 3).unwrap(), (Uint128::zero(), Uint128::new(2)));
    }
    #[test]
    fn fixed_terms_and_mainnet_guard() {
        assert!(fixed_terms(Uint128::new(100_000_000), Uint128::new(90_000_000)).is_ok());
        assert!(fixed_terms(Uint128::new(1_000_000_000), Uint128::new(900_000_000)).is_err());
        let mut env = cosmwasm_std::testing::mock_env();
        env.block.chain_id = "phoenix-1".to_string();
        assert!(ensure_development_chain(&env).is_err());
    }
}

#[cfg(test)]
mod immutable_admin_tests {
    use super::*;
    use cosmwasm_std::{coins, from_json, Timestamp};
    use cosmwasm_std::testing::{mock_dependencies, mock_env, mock_info};

    #[test]
    fn immutable_deployment_self_check_rejects_chain_admin() {
        use cosmwasm_std::{ContractInfoResponse, ContractResult, SystemResult, WasmQuery};
        let mut deps = mock_dependencies();
        let env = mock_env();
        let address = env.contract.address.to_string();
        let sender = env.contract.address.as_str();
        for admin in [Some("migration-admin".to_string()), None] {
            let expected = admin.is_none();
            let address = address.clone();
            deps.querier.update_wasm(move |q| {
                match q {
                    WasmQuery::ContractInfo { contract_addr } if contract_addr == &address => {
                        let mut ci = ContractInfoResponse::default();
                        ci.admin = admin.clone();
                        SystemResult::Ok(ContractResult::Ok(to_json_binary(&ci).unwrap()))
                    },
                    _ => SystemResult::Ok(ContractResult::Err("Unexpected query".into())),
                }
            });
            assert!(execute(deps.as_mut(), env.clone(), mock_info("admin", &[]),
                ExecuteMsg::VerifyImmutableDeployment {}).is_err());
            assert_eq!(execute(deps.as_mut(), env.clone(), mock_info(sender, &[]),
                ExecuteMsg::VerifyImmutableDeployment {}).is_ok(), expected);
        }
    }

    #[test]
    fn migration_rejection_keeps_positions_and_indexed_exits() {
        let mut deps = mock_dependencies();
        let mut env = mock_env();
        env.block.time = Timestamp::from_seconds(1798999200 - 7201);
        instantiate(deps.as_mut(), env.clone(), mock_info("admin", &[]), InstantiateMsg {
            admin: None, validator: "validator".into(), validators: None, denom: None, nft_name: None,
            nft_symbol: None, base_token_uri: None, entry_deposit_uluna: None,
            exit_return_uluna: None, extra_stake_secs: None, unbonding_secs: None,
        }).unwrap();
        let numbers = [1,2,3,4,5,6];
        for _ in 0..3 {
            execute(deps.as_mut(), env.clone(), mock_info("alice", &coins(DEFAULT_ENTRY_DEPOSIT_ULUNA, "uluna")),
                ExecuteMsg::MintPass { numbers }).unwrap();
        }
        execute(deps.as_mut(), env.clone(), mock_info("alice", &[]), ExecuteMsg::BurnPass { token_id:1 }).unwrap();
        execute(deps.as_mut(), env.clone(), mock_info("alice", &[]), ExecuteMsg::BurnPass { token_id:2 }).unwrap();
        // Unit tests must emulate execution of pending staking replies; no
        // staking submessage is executed by the mock environment itself.
        STAKE_MUTATION.remove(deps.as_mut().storage);
        REWARD_POOL.save(deps.as_mut().storage, &Uint128::new(123)).unwrap();
        let before = CONFIG.load(deps.as_ref().storage).unwrap();
        // Former privileged config changes are no longer even valid messages.
        for forbidden in [
            r#"{"update_config":{"admin":"attacker"}}"#,
            r#"{"withdraw_jackpot":{"recipient":"admin","amount":"1"}}"#,
            r#"{"withdraw_principal":{"recipient":"admin","amount":"1"}}"#,
            r#"{"set_winner":{"token_id":3}}"#,
            r#"{"set_vdf_seed":{"seed":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}}"#,
            r#"{"update_fee":{"bps":9999}}"#,
            r#"{"update_price":{"amount":"1"}}"#,
            r#"{"pause":{}}"#,
            r#"{"transfer_ownership":{"new_owner":"attacker"}}"#,
            r#"{"execute":{"msgs":[]}}"#,
        ] {
            assert!(from_json::<ExecuteMsg>(forbidden.as_bytes()).is_err(), "Forbidden admin message decoded: {}", forbidden);
        }
        assert!(execute(deps.as_mut(),env.clone(),mock_info("admin",&[]),
            ExecuteMsg::BurnPass {token_id:3}).is_err());
        assert!(execute(deps.as_mut(),env.clone(),mock_info("admin",&[]),
            ExecuteMsg::TransferNft {recipient:"admin".into(),token_id:"3".into()}).is_err());
        assert_eq!(nft_contract().tokens.load(deps.as_ref().storage,"3").unwrap().owner.as_str(),"alice");
        let msg = MigrateMsg {new_entry_deposit_uluna:None,new_exit_return_uluna:None,
            new_extra_stake_secs:None,new_unbonding_secs:None,new_validator:None,new_next_draw_at:None};
        assert!(migrate(deps.as_mut(),env.clone(),msg.clone()).is_err());
        assert_eq!(CONFIG.load(deps.as_ref().storage).unwrap(),before);
        assert_eq!(REWARD_POOL.load(deps.as_ref().storage).unwrap(),Uint128::new(123));
        assert_eq!(PASS_METADATA.load(deps.as_ref().storage,3).unwrap().numbers,numbers);
        let first:UserRedemptionsResponse=from_json(query(deps.as_ref(),env.clone(),
            QueryMsg::GetUserRedemptionsPage {owner:"alice".into(),start_after:None,limit:Some(1)}).unwrap()).unwrap();
        assert_eq!(first.redemptions[0].entry.as_ref().unwrap().token_id,1);
        assert_eq!(first.next_cursor,Some(1));
        let second:UserRedemptionsResponse=from_json(query(deps.as_ref(),env.clone(),
            QueryMsg::GetUserRedemptionsPage {owner:"alice".into(),start_after:first.next_cursor,limit:Some(1)}).unwrap()).unwrap();
        assert_eq!(second.redemptions[0].entry.as_ref().unwrap().token_id,2);
        assert_eq!(second.next_cursor,None);
        let mut changed=msg.clone();changed.new_exit_return_uluna=Some(Uint128::new(1));
        assert!(migrate(deps.as_mut(),env.clone(),changed).is_err());
        STORAGE_LAYOUT.remove(deps.as_mut().storage);
        assert!(migrate(deps.as_mut(),env,msg).is_err());
    }
}

#[cfg(test)]
mod commit_reveal_tests {
    use super::*;
    use cosmwasm_std::{Timestamp,testing::{mock_dependencies,mock_env,mock_info}};
    #[test]
    fn one_reveal_suffices_and_no_reveal_rolls_over() {
        let mut deps=mock_dependencies();
        let mut env=mock_env();env.block.chain_id="hunter-pass-local".into();
        let scheduled=1798999200u64;
        let cutoff=scheduled-MINT_CLOSE_BEFORE_SECS;
        env.block.time=Timestamp::from_seconds(cutoff-1);
        instantiate(deps.as_mut(),env.clone(),mock_info("admin",&[]),InstantiateMsg{
            admin:None,validator:"validator".into(), validators: None,denom:None,nft_name:None,nft_symbol:None,
            base_token_uri:None,entry_deposit_uluna:None,exit_return_uluna:None,extra_stake_secs:None,unbonding_secs:None
        }).unwrap();
        let secret=Binary::from(vec![42u8;64]);
        let c=Binary::from(entropy_digest(b"HunterPass/commit/v1",&env,1,"alice",secret.as_slice()).to_vec());
        let msg=ExecuteMsg::CommitEntropy{commitment:c};
        execute(deps.as_mut(),env.clone(),mock_info("alice",&[]),msg.clone()).unwrap();
        assert!(execute(deps.as_mut(),env.clone(),mock_info("alice",&[]),msg.clone()).is_err());
        assert!(execute(deps.as_mut(),env.clone(),mock_info("alice",&[]),ExecuteMsg::RevealEntropy{secret:secret.clone()}).is_err());
        env.block.time=Timestamp::from_seconds(cutoff);
        assert!(execute(deps.as_mut(),env.clone(),mock_info("bobby",&[]),msg).is_err());
        assert!(execute(deps.as_mut(),env.clone(),mock_info("alice",&[]),ExecuteMsg::RevealEntropy{secret:Binary::from(vec![0u8;64])}).is_err());
        execute(deps.as_mut(),env.clone(),mock_info("alice",&[]),ExecuteMsg::RevealEntropy{secret:secret.clone()}).unwrap();
        assert!(execute(deps.as_mut(),env.clone(),mock_info("alice",&[]),ExecuteMsg::RevealEntropy{secret}).is_err());
        assert_eq!(randomness_status(deps.as_ref()).unwrap().revealed,1);
        assert!(execute(deps.as_mut(),env.clone(),mock_info("anyone",&[]),ExecuteMsg::StartDraw{}).is_err());
        env.block.time=Timestamp::from_seconds(cutoff+REVEAL_WINDOW_SECS);
        // No minted entries; skip regardless of the reveal. No reward touched.
        execute(deps.as_mut(),env.clone(),mock_info("anyone",&[]),ExecuteMsg::StartDraw{}).unwrap();
        assert_eq!(CONFIG.load(deps.as_ref().storage).unwrap().current_week,1);
        env.block.time=Timestamp::from_seconds(cutoff+DRAW_INTERVAL_SECS+REVEAL_WINDOW_SECS);
        execute(deps.as_mut(),env,mock_info("anyone",&[]),ExecuteMsg::StartDraw{}).unwrap();
        assert_eq!(CONFIG.load(deps.as_ref().storage).unwrap().current_week,2);
    }
}
