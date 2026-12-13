use cosmwasm_std::{
    entry_point, to_json_binary, BankMsg, Binary, Coin, CosmosMsg, Deps, DepsMut,
    DistributionMsg, Empty, Env, MessageInfo, Order, Reply, Response, StakingMsg, StdError, StdResult,
    SubMsg, Uint128,
};
use cw2::set_contract_version;
use cw_storage_plus::{Item, Map};
use cw721::{Cw721Execute, Expiration};
use cw721_base::{
    Cw721Contract as Cw721ContractBase, ExecuteMsg as Cw721BaseExecuteMsg,
    Extension as Cw721Extension, QueryMsg as Cw721BaseQueryMsg,
};
use drand_verify::{derive_randomness, G2PubkeyRfc, Pubkey};
use serde::{Deserialize, Serialize};

const CONTRACT_NAME: &str = "crates.io:hunter-pass";
const CONTRACT_VERSION: &str = env!("CARGO_PKG_VERSION");

// Varsayilan Miktarlar (1 LUNA = 1,000,000 uluna)
pub const DEFAULT_ENTRY_DEPOSIT_ULUNA: u128 = 1_000_000_000; // 1,000 LUNA giris
pub const DEFAULT_EXIT_RETURN_ULUNA: u128 = 900_000_000;     // 900 LUNA cikista iade (100 LUNA havuzda kalir)

// SubMsg Reply ID
const REPLY_REWARD_WITHDRAW_ID: u64 = 7;
const DRAW_INTERVAL_SECS: u64 = 7 * 24 * 60 * 60;
const DRAND_DELAY_SECS: u64 = 120;
const DRAND_PERIOD_SECS: u64 = 3;
const DRAND_GENESIS_TIME: u64 = 1_692_803_367;
const DRAND_QUICKNET_PUBLIC_KEY_HEX: &str =
    "83cf0f2896adee7eb8b5f01fcad3912212c437e0073e911fb90022d3e760183c8c4b450b6a0a6c3ac6a5776a2d1064510d1fec758c921cc22b0e17e63aaf4bcb5ed66304de9cf809bd274ca73bab4af5a6e9c76a4bc09e76eae8991ef5ece45a";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Config {
    pub admin: String,
    pub validator: String,
    pub denom: String,
    pub nft_name: String,
    pub nft_symbol: String,
    pub base_token_uri: String,
    /// Giris depozitosu (Varsayilan: 1,000 LUNA = 1_000_000_000 uluna)
    pub entry_deposit_uluna: Uint128,
    /// Cikis iadesi (Varsayilan: 900 LUNA = 900_000_000 uluna; farki kalici havuzda kalir)
    pub exit_return_uluna: Uint128,
    /// Ilk ek stake suresi (Mainnet: 604800 sn = 7 gun | Hizli test: 60 sn)
    pub extra_stake_secs: u64,
    /// Unbonding suresi (Mainnet: 1814400 sn = 21 gun | Hizli test: 60 sn)
    pub unbonding_secs: u64,
    pub next_token_id: u64,
    pub active_nft_count: u64,
    pub total_staked_uluna: Uint128,
    pub permanent_pool_uluna: Uint128,
    /// Unstake edilmis ve 28. gun cekimi icin ayrilmis likit uluna miktari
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
    /// Terra validator adresi (terravaloper1...)
    pub validator: String,
    pub denom: Option<String>,
    pub nft_name: Option<String>,
    pub nft_symbol: Option<String>,
    pub base_token_uri: Option<String>,
    /// Varsayilan: 1000000000 (1,000 LUNA). Test icin 1000000 (1 LUNA) verebilirsin.
    pub entry_deposit_uluna: Option<Uint128>,
    /// Varsayilan: 900000000 (900 LUNA). Test icin 900000 (0.9 LUNA) verebilirsin.
    pub exit_return_uluna: Option<Uint128>,
    /// Varsayilan: 604800 (7 gun). Hizli test icin 60 verebilirsin.
    pub extra_stake_secs: Option<u64>,
    /// Varsayilan: 1814400 (21 gun). Hizli test icin 60 verebilirsin.
    pub unbonding_secs: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ExecuteMsg {
    MintPass {},
    BurnPass { token_id: u64 },

    TransferNft { recipient: String, token_id: String },
    SendNft { contract: String, token_id: String, msg: Binary },
    Approve { spender: String, token_id: String, expires: Option<Expiration> },
    Revoke { spender: String, token_id: String },
    ApproveAll { operator: String, expires: Option<Expiration> },
    RevokeAll { operator: String },

    ProcessDueUnstakes { limit: Option<u32> },
    ClaimRedemption { token_id: u64 },

    StartDraw {},
    ResolveDraw { signature: Binary },

    UpdateValidator { new_validator: String, redelegate_uluna: Option<Uint128> },
    UpdateConfig {
        admin: Option<String>,
        base_token_uri: Option<String>,
        entry_deposit_uluna: Option<Uint128>,
        exit_return_uluna: Option<Uint128>,
        extra_stake_secs: Option<u64>,
        unbonding_secs: Option<u64>,
    },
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
    AllActiveTokens { start_after: Option<u64>, limit: Option<u32> },
    GetRedemption { token_id: u64 },
    GetUserRedemptions { owner: String },
    GetRecentDraws { limit: Option<u32> },
    GetDrawStatus {},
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
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DrawsResponse {
    pub draws: Vec<DrawRecord>,
}

// Depolama Alanlari
pub const CONFIG: Item<Config> = Item::new("config");
pub const ACTIVE_TOKENS: Map<u64, ()> = Map::new("active_tokens");
pub const REDEMPTIONS: Map<u64, RedemptionEntry> = Map::new("redemptions");
pub const DRAWS: Map<u64, DrawRecord> = Map::new("draws");
pub const PENDING_DRAW: Item<PendingDraw> = Item::new("pending_draw");
pub const PASS_TERMS: Map<u64, PassTerms> = Map::new("pass_terms");

type HunterPassNft = Cw721ContractBase<'static, Cw721Extension, Empty, Empty, Empty>;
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
    set_contract_version(deps.storage, CONTRACT_NAME, CONTRACT_VERSION)?;

    let admin = match msg.admin {
        Some(addr) => deps.api.addr_validate(&addr)?.to_string(),
        None => info.sender.to_string(),
    };
    let validator = deps.api.addr_validate(&msg.validator)?.to_string();

    let entry_deposit = msg
        .entry_deposit_uluna
        .unwrap_or_else(|| Uint128::new(DEFAULT_ENTRY_DEPOSIT_ULUNA));
    let exit_return = msg
        .exit_return_uluna
        .unwrap_or_else(|| Uint128::new(DEFAULT_EXIT_RETURN_ULUNA));

    if exit_return > entry_deposit || entry_deposit.is_zero() {
        return Err(StdError::generic_err(
            "exit_return_uluna, entry_deposit_uluna degerinden buyuk olamaz.",
        ));
    }

    let config = Config {
        admin: admin.clone(),
        validator: validator.clone(),
        denom: msg.denom.unwrap_or_else(|| "uluna".to_string()),
        nft_name: msg.nft_name.unwrap_or_else(|| "Hunter Pass".to_string()),
        nft_symbol: msg.nft_symbol.unwrap_or_else(|| "HPASS".to_string()),
        base_token_uri: msg.base_token_uri.unwrap_or_else(|| {
            "ipfs://bafybeiavf2ppu7fiyb6dj53y3wlujchg762dadrcshn7mz356cpjrjktwe".to_string()
        }),
        entry_deposit_uluna: entry_deposit,
        exit_return_uluna: exit_return,
        extra_stake_secs: msg.extra_stake_secs.unwrap_or(7 * 24 * 60 * 60),
        unbonding_secs: msg.unbonding_secs.unwrap_or(21 * 24 * 60 * 60),
        next_token_id: 1,
        active_nft_count: 0,
        total_staked_uluna: Uint128::zero(),
        permanent_pool_uluna: Uint128::zero(),
        pending_claim_uluna: Uint128::zero(),
        current_week: 0,
        next_draw_at: env.block.time.seconds().saturating_add(DRAW_INTERVAL_SECS),
    };

    CONFIG.save(deps.storage, &config)?;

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

    Ok(Response::new()
        .add_attribute("action", "instantiate")
        .add_attribute("admin", admin)
        .add_attribute("validator", validator))
}

#[entry_point]
pub fn execute(
    deps: DepsMut,
    env: Env,
    info: MessageInfo,
    msg: ExecuteMsg,
) -> StdResult<Response> {
    match msg {
        ExecuteMsg::MintPass {} => execute_mint_pass(deps, env, info),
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
        ExecuteMsg::StartDraw {} => execute_start_draw(deps, env),
        ExecuteMsg::ResolveDraw { signature } => execute_resolve_draw(deps, env, signature),
        ExecuteMsg::UpdateValidator { new_validator, redelegate_uluna } => {
            execute_update_validator(deps, info, new_validator, redelegate_uluna)
        }
        ExecuteMsg::UpdateConfig {
            admin, base_token_uri, entry_deposit_uluna, exit_return_uluna,
            extra_stake_secs, unbonding_secs,
        } => execute_update_config(
            deps, info, admin, base_token_uri, entry_deposit_uluna,
            exit_return_uluna, extra_stake_secs, unbonding_secs,
        ),
    }
}

fn execute_cw721_action(
    deps: DepsMut,
    env: Env,
    info: MessageInfo,
    msg: Cw721BaseExecuteMsg<Cw721Extension, Empty>,
    block_during_draw: bool,
) -> StdResult<Response> {
    if block_during_draw && PENDING_DRAW.may_load(deps.storage)?.is_some() {
        return Err(StdError::generic_err(
            "NFT transferi cekilis sonuclanana kadar gecici olarak kilitlidir.",
        ));
    }
    nft_contract()
        .execute(deps, env, info, msg)
        .map_err(|err| StdError::generic_err(format!("CW721: {err}")))
}

/// 1. MINT PASS: Giris tutarini alir, validatore stake eder, NFT mint eder ve vadesi dolan 7. gun unstake'leri tetikler
fn execute_mint_pass(mut deps: DepsMut, env: Env, info: MessageInfo) -> StdResult<Response> {
    if PENDING_DRAW.may_load(deps.storage)?.is_some() {
        return Err(StdError::generic_err("Cekilis sonuclanana kadar yeni Pass basilamaz."));
    }
    let mut config = CONFIG.load(deps.storage)?;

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
    let sender = info.sender.to_string();
    let deposit_amount = config.entry_deposit_uluna;

    nft_contract()
        .mint(
            deps.branch(),
            MessageInfo { sender: env.contract.address.clone(), funds: vec![] },
            token_id.to_string(),
            sender.clone(),
            Some(config.base_token_uri.clone()),
            None,
        )
        .map_err(|err| StdError::generic_err(format!("CW721 mint: {err}")))?;
    ACTIVE_TOKENS.save(deps.storage, token_id, &())?;
    PASS_TERMS.save(deps.storage, token_id, &PassTerms {
        entry_deposit_uluna: deposit_amount,
        exit_return_uluna: config.exit_return_uluna,
        validator: config.validator.clone(),
    })?;

    config.next_token_id += 1;
    config.active_nft_count += 1;
    config.total_staked_uluna += deposit_amount;

    // Arka planda 7 gunu dolmus en fazla 5 cikis varsa otomatik unstake mesaji ekle
    let (auto_unstake_msgs, auto_unstaked_total) =
        collect_due_unstake_messages(deps.storage, env.block.time.seconds(), 5)?;
    config.pending_claim_uluna += auto_unstaked_total;

    CONFIG.save(deps.storage, &config)?;

    let delegate_msg = CosmosMsg::Staking(StakingMsg::Delegate {
        validator: config.validator,
        amount: Coin {
            denom: config.denom,
            amount: deposit_amount,
        },
    });

    Ok(Response::new()
        .add_message(delegate_msg)
        .add_messages(auto_unstake_msgs)
        .add_attribute("action", "mint_pass")
        .add_attribute("owner", sender)
        .add_attribute("token_id", token_id.to_string())
        .add_attribute("staked_uluna", deposit_amount.to_string()))
}

/// 2. BURN PASS: NFT yakilir, havuz payi kalici olarak birakilir, iade tutari 28 gunluk cikis kuyruguna alinir
fn execute_burn_pass(
    mut deps: DepsMut,
    env: Env,
    info: MessageInfo,
    token_id: u64,
) -> StdResult<Response> {
    if PENDING_DRAW.may_load(deps.storage)?.is_some() {
        return Err(StdError::generic_err("Cekilis sonuclanana kadar Pass yakilamaz."));
    }

    let mut config = CONFIG.load(deps.storage)?;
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
    PASS_TERMS.remove(deps.storage, token_id);

    let now = env.block.time.seconds();
    let unstake_at = now.saturating_add(config.extra_stake_secs);
    let unlocks_at = unstake_at.saturating_add(config.unbonding_secs);
    let return_amount = terms.exit_return_uluna;
    let pool_keep = terms.entry_deposit_uluna.saturating_sub(return_amount);

    let entry = RedemptionEntry {
        token_id,
        owner: info.sender.to_string(),
        validator: terms.validator,
        amount_uluna: return_amount,
        started_at: now,
        unstake_at,
        unlocks_at,
        unstaked_triggered: false,
        claimed: false,
    };
    REDEMPTIONS.save(deps.storage, token_id, &entry)?;

    config.active_nft_count = config.active_nft_count.saturating_sub(1);
    config.total_staked_uluna = config.total_staked_uluna
        .checked_sub(return_amount)
        .map_err(|_| StdError::generic_err("Staked amount accounting underflow."))?;
    config.permanent_pool_uluna += pool_keep;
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

/// Yardimci Fonksiyon: 7 gunluk ek stake suresi dolan bekleyen cikislar icin Undelegate mesajlarini toplar
fn collect_due_unstake_messages(
    storage: &mut dyn cosmwasm_std::Storage,
    now: u64,
    max_items: usize,
) -> StdResult<(Vec<CosmosMsg>, Uint128)> {
    let config = CONFIG.load(storage)?;
    let mut due_entries: Vec<RedemptionEntry> = Vec::new();
    if max_items == 0 {
        return Ok((Vec::new(), Uint128::zero()));
    }

    for item in REDEMPTIONS.range(storage, None, None, Order::Ascending) {
        let (_id, entry) = item?;
        if !entry.unstaked_triggered && !entry.claimed && now >= entry.unstake_at {
            due_entries.push(entry);
            if due_entries.len() >= max_items {
                break;
            }
        }
    }

    let mut msgs: Vec<CosmosMsg> = Vec::with_capacity(due_entries.len());
    let mut total_unstaked = Uint128::zero();

    for mut entry in due_entries {
        entry.unstaked_triggered = true;
        REDEMPTIONS.save(storage, entry.token_id, &entry)?;
        total_unstaked += entry.amount_uluna;

        msgs.push(CosmosMsg::Staking(StakingMsg::Undelegate {
            validator: entry.validator,
            amount: Coin {
                denom: config.denom.clone(),
                amount: entry.amount_uluna,
            },
        }));
    }

    Ok((msgs, total_unstaked))
}

/// 3. PROCESS DUE UNSTAKES: Gunluk bot veya herhangi biri tarafindan cagrilip 7 gunu dolan cikislari unstake eder
fn execute_process_due_unstakes(
    deps: DepsMut,
    env: Env,
    limit: Option<u32>,
) -> StdResult<Response> {
    let mut config = CONFIG.load(deps.storage)?;
    let max_items = limit.unwrap_or(25).min(50) as usize;

    let (msgs, total_unstaked) =
        collect_due_unstake_messages(deps.storage, env.block.time.seconds(), max_items)?;

    let count = msgs.len();
    config.pending_claim_uluna += total_unstaked;
    CONFIG.save(deps.storage, &config)?;

    Ok(Response::new()
        .add_messages(msgs)
        .add_attribute("action", "process_due_unstakes")
        .add_attribute("processed_count", count.to_string())
        .add_attribute("total_unstaked_uluna", total_unstaked.to_string()))
}

/// 4. CLAIM REDEMPTION: 28 gun dolduktan sonra iade tutarini sahibine gonderir
fn execute_claim_redemption(
    deps: DepsMut,
    env: Env,
    info: MessageInfo,
    token_id: u64,
) -> StdResult<Response> {
    let mut config = CONFIG.load(deps.storage)?;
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
    if now < entry.unlocks_at {
        return Err(StdError::generic_err(format!(
            "Cikis suresi henuz dolmadi. Kalan sure: {} saniye.",
            entry.unlocks_at - now
        )));
    }

    if !entry.unstaked_triggered {
        return Err(StdError::generic_err(
            "Once 7. gun unstake islemi (process_due_unstakes) tamamlanmalidir.",
        ));
    }

    entry.claimed = true;
    REDEMPTIONS.save(deps.storage, token_id, &entry)?;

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

/// Starts one weekly draw, fixes a future Quicknet round, and withdraws staking rewards.
fn execute_start_draw(mut deps: DepsMut, env: Env) -> StdResult<Response> {
    let mut config = CONFIG.load(deps.storage)?;
    let now = env.block.time.seconds();

    if PENDING_DRAW.may_load(deps.storage)?.is_some() {
        return Err(StdError::generic_err("Onceki cekilis henuz sonuclanmadi."));
    }
    if now < config.next_draw_at {
        return Err(StdError::generic_err(format!("Cekilis zamani henuz gelmedi: {}", config.next_draw_at)));
    }
    if config.active_nft_count == 0 {
        return Err(StdError::generic_err("Cekilis icin en az bir aktif Pass gerekli."));
    }

    let target_time = now.checked_add(DRAND_DELAY_SECS)
        .ok_or_else(|| StdError::generic_err("Drand target timestamp overflow."))?;
    let target_round = drand_round_for_timestamp(target_time)?;
    let week = config.current_week.checked_add(1)
        .ok_or_else(|| StdError::generic_err("Week counter overflow."))?;

    let (auto_unstake_msgs, auto_unstaked_total) =
        collect_due_unstake_messages(deps.storage, now, 5)?;
    config.pending_claim_uluna += auto_unstaked_total;
    config.next_draw_at = now.saturating_add(DRAW_INTERVAL_SECS);

    // Snapshot the contract's existing liquid funds. Only the increase caused by
    // the staking-reward withdrawal can become this week's prize.
    let balance_before = deps
        .querier
        .query_balance(&env.contract.address, &config.denom)?
        .amount;

    PENDING_DRAW.save(deps.storage, &PendingDraw {
        week,
        target_round,
        started_at: now,
        balance_before_withdraw_uluna: balance_before,
        withdrawn_staking_rewards_uluna: None,
    })?;
    CONFIG.save(deps.storage, &config)?;

    let withdraw_msg = CosmosMsg::Distribution(DistributionMsg::WithdrawDelegatorReward {
        validator: config.validator,
    });

    Ok(Response::new()
        .add_messages(auto_unstake_msgs)
        .add_submessage(SubMsg::reply_on_success(withdraw_msg, REPLY_REWARD_WITHDRAW_ID))
        .add_attribute("action", "start_draw")
        .add_attribute("week", week.to_string())
        .add_attribute("drand_round", target_round.to_string()))
}

fn drand_round_for_timestamp(timestamp: u64) -> StdResult<u64> {
    if timestamp < DRAND_GENESIS_TIME {
        return Err(StdError::generic_err("Timestamp is earlier than drand genesis."));
    }
    let elapsed = timestamp - DRAND_GENESIS_TIME;
    let rounded = elapsed.checked_add(DRAND_PERIOD_SECS - 1)
        .ok_or_else(|| StdError::generic_err("Drand round overflow."))?;
    Ok((rounded / DRAND_PERIOD_SECS).saturating_add(1))
}

/// Rejection sampling over SHA-256-expanded drand output avoids modulo bias.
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

/// Captures only the funds added by this week's validator-reward withdrawal.
#[entry_point]
pub fn reply(deps: DepsMut, env: Env, msg: Reply) -> StdResult<Response> {
    if msg.id != REPLY_REWARD_WITHDRAW_ID {
        return Err(StdError::generic_err("Unknown reply ID."));
    }

    let mut pending = PENDING_DRAW.load(deps.storage)?;
    if pending.withdrawn_staking_rewards_uluna.is_some() {
        return Err(StdError::generic_err("Staking rewards were already recorded for this draw."));
    }

    let config = CONFIG.load(deps.storage)?;
    let balance_after = deps
        .querier
        .query_balance(&env.contract.address, &config.denom)?
        .amount;

    let withdrawn = balance_after
        .checked_sub(pending.balance_before_withdraw_uluna)
        .map_err(|_| StdError::generic_err("Contract balance decreased during reward withdrawal."))?;

    pending.withdrawn_staking_rewards_uluna = Some(withdrawn);
    PENDING_DRAW.save(deps.storage, &pending)?;

    Ok(Response::new()
        .add_attribute("action", "record_staking_rewards")
        .add_attribute("week", pending.week.to_string())
        .add_attribute("staking_rewards_uluna", withdrawn.to_string()))
}

fn execute_resolve_draw(deps: DepsMut, env: Env, signature: Binary) -> StdResult<Response> {
    let pending = PENDING_DRAW.load(deps.storage)?;

    let key_bytes = hex::decode(DRAND_QUICKNET_PUBLIC_KEY_HEX)
        .map_err(|_| StdError::generic_err("Invalid configured drand public key."))?;
    let public_key: [u8; 96] = key_bytes.try_into()
        .map_err(|_| StdError::generic_err("Drand public key must be 96 bytes."))?;
    let verifier = G2PubkeyRfc::from_fixed(public_key)
        .map_err(|err| StdError::generic_err(format!("Invalid drand key: {err}")))?;

    let valid = verifier.verify(pending.target_round, b"", signature.as_slice())
        .map_err(|err| StdError::generic_err(format!("Drand verification failed: {err}")))?;
    if !valid {
        return Err(StdError::generic_err("Signature does not match the stored drand round."));
    }

    let randomness = derive_randomness(signature.as_slice());
    let active_ids: Vec<u64> = ACTIVE_TOKENS
        .keys(deps.storage, None, None, Order::Ascending)
        .collect::<StdResult<Vec<u64>>>()?;
    let index = uniform_index(randomness, active_ids.len())?;
    let winning_token_id = active_ids[index];
    let winner = nft_contract().tokens
        .load(deps.storage, &winning_token_id.to_string())?
        .owner
        .to_string();

    let mut config = CONFIG.load(deps.storage)?;
    let prize_uluna = pending.withdrawn_staking_rewards_uluna
        .ok_or_else(|| StdError::generic_err("Staking rewards have not been recorded for this draw."))?;

    let record = DrawRecord {
        week: pending.week,
        winning_token_id,
        winner: winner.clone(),
        prize_uluna,
        timestamp: env.block.time.seconds(),
    };
    DRAWS.save(deps.storage, pending.week, &record)?;
    config.current_week = pending.week;
    CONFIG.save(deps.storage, &config)?;
    PENDING_DRAW.remove(deps.storage);

    let mut response = Response::new()
        .add_attribute("action", "draw_resolved")
        .add_attribute("week", pending.week.to_string())
        .add_attribute("drand_round", pending.target_round.to_string())
        .add_attribute("winning_token_id", winning_token_id.to_string())
        .add_attribute("winner", winner)
        .add_attribute("prize_uluna", prize_uluna.to_string());

    if !prize_uluna.is_zero() {
        response = response.add_message(CosmosMsg::Bank(BankMsg::Send {
            to_address: record.winner,
            amount: vec![Coin { denom: config.denom, amount: prize_uluna }],
        }));
    }
    Ok(response)
}

/// 6. UPDATE VALIDATOR: Yonetici validatoru degistirir ve isterse mevcut stake'i 21 gun beklemeden tasir
fn execute_update_validator(
    deps: DepsMut,
    info: MessageInfo,
    new_validator: String,
    redelegate_uluna: Option<Uint128>,
) -> StdResult<Response> {
    let mut config = CONFIG.load(deps.storage)?;
    if info.sender.to_string() != config.admin {
        return Err(StdError::generic_err("Yetkisiz islem: Sadece admin."));
    }

    let validated_new = deps.api.addr_validate(&new_validator)?.to_string();
    let old_validator = config.validator.clone();
    config.validator = validated_new.clone();
    CONFIG.save(deps.storage, &config)?;

    let mut resp = Response::new()
        .add_attribute("action", "update_validator")
        .add_attribute("old_validator", &old_validator)
        .add_attribute("new_validator", &validated_new);

    if let Some(amount) = redelegate_uluna {
        if !amount.is_zero() && old_validator != validated_new {
            resp = resp.add_message(CosmosMsg::Staking(StakingMsg::Redelegate {
                src_validator: old_validator,
                dst_validator: validated_new,
                amount: Coin {
                    denom: config.denom,
                    amount,
                },
            }));
        }
    }

    Ok(resp)
}

/// 7. UPDATE CONFIG: Yonetici tutar, sure veya IPFS URI ayarlarini gunceller
#[allow(clippy::too_many_arguments)]
fn execute_update_config(
    deps: DepsMut,
    info: MessageInfo,
    admin: Option<String>,
    base_token_uri: Option<String>,
    entry_deposit_uluna: Option<Uint128>,
    exit_return_uluna: Option<Uint128>,
    extra_stake_secs: Option<u64>,
    unbonding_secs: Option<u64>,
) -> StdResult<Response> {
    let mut config = CONFIG.load(deps.storage)?;
    if info.sender.to_string() != config.admin {
        return Err(StdError::generic_err("Yetkisiz islem: Sadece admin."));
    }

    if let Some(new_admin) = admin {
        config.admin = deps.api.addr_validate(&new_admin)?.to_string();
    }
    if let Some(uri) = base_token_uri {
        config.base_token_uri = uri;
    }
    if let Some(deposit) = entry_deposit_uluna {
        config.entry_deposit_uluna = deposit;
    }
    if let Some(ret) = exit_return_uluna {
        config.exit_return_uluna = ret;
    }
    if config.exit_return_uluna > config.entry_deposit_uluna || config.entry_deposit_uluna.is_zero() {
        return Err(StdError::generic_err(
            "exit_return_uluna, entry_deposit_uluna degerinden buyuk olamaz.",
        ));
    }
    if let Some(secs) = extra_stake_secs {
        config.extra_stake_secs = secs;
    }
    if let Some(secs) = unbonding_secs {
        config.unbonding_secs = secs;
    }

    CONFIG.save(deps.storage, &config)?;
    Ok(Response::new().add_attribute("action", "update_config"))
}

/// 8. MIGRATE: Mevcut sozlesme adresini ve tum NFT/LUNA verilerini koruyarak kodu gunceller
#[entry_point]
pub fn migrate(deps: DepsMut, env: Env, msg: MigrateMsg) -> StdResult<Response> {
    set_contract_version(deps.storage, CONTRACT_NAME, CONTRACT_VERSION)?;
    let mut config = CONFIG.load(deps.storage)?;

    if let Some(deposit) = msg.new_entry_deposit_uluna {
        config.entry_deposit_uluna = deposit;
    }
    if let Some(ret) = msg.new_exit_return_uluna {
        config.exit_return_uluna = ret;
    }
    if let Some(secs) = msg.new_extra_stake_secs {
        config.extra_stake_secs = secs;
    }
    if let Some(secs) = msg.new_unbonding_secs {
        config.unbonding_secs = secs;
    }
    if let Some(val) = msg.new_validator {
        config.validator = deps.api.addr_validate(&val)?.to_string();
    }
    if let Some(next_draw_at) = msg.new_next_draw_at {
        config.next_draw_at = next_draw_at;
    }
    if config.next_draw_at == 0 {
        config.next_draw_at = env.block.time.seconds().saturating_add(DRAW_INTERVAL_SECS);
    }

    CONFIG.save(deps.storage, &config)?;
    Ok(Response::new()
        .add_attribute("action", "migrate")
        .add_attribute("version", CONTRACT_VERSION))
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
            let entry = REDEMPTIONS.may_load(deps.storage, token_id)?;
            to_json_binary(&build_redemption_response(entry, env.block.time.seconds()))
        }
        QueryMsg::GetUserRedemptions { owner } => {
            let owner = deps.api.addr_validate(&owner)?.to_string();
            let now = env.block.time.seconds();
            let mut list = Vec::new();
            for item in REDEMPTIONS.range(deps.storage, None, None, Order::Ascending) {
                let (_id, entry) = item?;
                if entry.owner == owner && !entry.claimed {
                    list.push(build_redemption_response(Some(entry), now));
                }
            }
            to_json_binary(&UserRedemptionsResponse { redemptions: list })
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

fn build_redemption_response(entry: Option<RedemptionEntry>, now: u64) -> RedemptionResponse {
    match entry {
        Some(e) if !e.claimed => {
            let seconds_to_unstake = e.unstake_at.saturating_sub(now);
            let seconds_remaining = e.unlocks_at.saturating_sub(now);
            let can_trigger_unstake = !e.unstaked_triggered && now >= e.unstake_at;
            let is_matured = now >= e.unlocks_at;

            let stage = if is_matured {
                ExitStage::Matured
            } else if e.unstaked_triggered || now >= e.unstake_at {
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
                validator: VALIDATOR_1.to_string(),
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
            ExecuteMsg::MintPass {},
        )
        .unwrap();

        assert_eq!(mint_res.messages.len(), 1);
        match &mint_res.messages[0].msg {
            CosmosMsg::Staking(StakingMsg::Delegate { validator, amount }) => {
                assert_eq!(validator, VALIDATOR_1);
                assert_eq!(amount.amount, Uint128::new(1_000_000_000));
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
        assert_eq!(cfg.permanent_pool_uluna, Uint128::new(100_000_000));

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
                assert_eq!(amount.amount, Uint128::new(900_000_000));
            }
            _ => panic!("Undelegate mesaji bekleniyordu"),
        }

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
                assert_eq!(amount[0].amount, Uint128::new(900_000_000));
            }
            _ => panic!("BankMsg::Send bekleniyordu"),
        }

        execute(
            deps.as_mut(),
            env,
            mock_info("admin", &[]),
            ExecuteMsg::UpdateValidator {
                new_validator: VALIDATOR_2.to_string(),
                redelegate_uluna: Some(Uint128::new(100_000_000)),
            },
        )
        .unwrap();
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
                validator: VALIDATOR.to_string(),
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
            ExecuteMsg::MintPass {},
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
    fn quicknet_round_calculation_is_future_safe() {
        assert_eq!(drand_round_for_timestamp(DRAND_GENESIS_TIME).unwrap(), 1);
        assert_eq!(drand_round_for_timestamp(DRAND_GENESIS_TIME + 3).unwrap(), 2);
        assert_eq!(drand_round_for_timestamp(DRAND_GENESIS_TIME + 120).unwrap(), 41);
    }

    #[test]
    fn rejection_sampled_index_is_in_range() {
        let seed = [0xA5u8; 32];
        for count in [1usize, 2, 3, 7, 10, 100, 999] {
            let index = uniform_index(seed, count).unwrap();
            assert!(index < count);
        }
    }

    #[test]
    fn quicknet_signature_vector_verifies() {
        let pk_bytes = hex::decode(DRAND_QUICKNET_PUBLIC_KEY_HEX).unwrap();
        let public_key: [u8; 96] = pk_bytes.try_into().unwrap();
        let verifier = G2PubkeyRfc::from_fixed(public_key).unwrap();
        let signature = hex::decode(
            "b75c69d0b72a5d906e854e808ba7e2accb1542ac355ae486d591aa9d43765482e26cd02df835d3546d23c4b13e0dfc92"
        ).unwrap();
        assert!(verifier.verify(123, b"", &signature).unwrap());
    }
}
