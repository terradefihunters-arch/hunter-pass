use cosmwasm_std::{
    entry_point, to_json_binary, BankMsg, Binary, Coin, CosmosMsg, Deps, DepsMut,
    DistributionMsg, Env, MessageInfo, Order, Reply, Response, StakingMsg, StdError, StdResult,
    SubMsg, Uint128,
};
use cw2::set_contract_version;
use cw_storage_plus::{Item, Map};
use serde::{Deserialize, Serialize};

const CONTRACT_NAME: &str = "crates.io:hunter-pass";
const CONTRACT_VERSION: &str = env!("CARGO_PKG_VERSION");

// Varsayilan Miktarlar (1 LUNA = 1,000,000 uluna)
pub const DEFAULT_ENTRY_DEPOSIT_ULUNA: u128 = 1_000_000_000; // 1,000 LUNA giris
pub const DEFAULT_EXIT_RETURN_ULUNA: u128 = 900_000_000;     // 900 LUNA cikista iade (100 LUNA havuzda kalir)

// SubMsg Reply ID
const REPLY_DRAW_ID: u64 = 1;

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
    /// Giris tutarini yatirir, validatore stake eder ve yeni Hunter Pass NFT mint eder
    MintPass {},
    /// Sahip olunan Pass'i yakar: %10 havuzda kalir, %90 28 gunluk cikis kuyruguna girer
    BurnPass { token_id: u64 },
    /// 7 gunluk ek stake suresi dolan bekleyen cikislar icin toplu Undelegate tetikler (herkes cagirabilir)
    ProcessDueUnstakes { limit: Option<u32> },
    /// 28 gunluk suresi dolan NFT iadesini sahibinin cuzdanina gonderir
    ClaimRedemption { token_id: u64 },
    /// Validator staking odullerini ceker ve aktif NFT'ler arasindan haftalik kazanani belirleyip odulu gonderir
    ExecuteDraw {},
    /// Yalnizca admin: Yeni validator tanimlar ve istege bagli olarak mevcut stake'i aninda yeni validatore tasir
    UpdateValidator {
        new_validator: String,
        redelegate_uluna: Option<Uint128>,
    },
    /// Yalnizca admin: Tutar, sure veya IPFS URI ayarlarini gunceller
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
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum QueryMsg {
    GetConfig {},
    OwnerOf { token_id: u64 },
    Tokens {
        owner: String,
        start_after: Option<u64>,
        limit: Option<u32>,
    },
    AllActiveTokens {
        start_after: Option<u64>,
        limit: Option<u32>,
    },
    GetRedemption { token_id: u64 },
    GetUserRedemptions { owner: String },
    GetRecentDraws { limit: Option<u32> },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct OwnerOfResponse {
    pub token_id: u64,
    pub owner: String,
    pub token_uri: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TokensResponse {
    pub tokens: Vec<u64>,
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
pub const NFT_OWNERS: Map<u64, String> = Map::new("nft_owners");
pub const OWNER_TOKENS: Map<(&str, u64), ()> = Map::new("owner_tokens");
pub const ACTIVE_TOKENS: Map<u64, ()> = Map::new("active_tokens");
pub const REDEMPTIONS: Map<u64, RedemptionEntry> = Map::new("redemptions");
pub const DRAWS: Map<u64, DrawRecord> = Map::new("draws");

#[entry_point]
pub fn instantiate(
    deps: DepsMut,
    _env: Env,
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
    };

    CONFIG.save(deps.storage, &config)?;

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
        ExecuteMsg::ProcessDueUnstakes { limit } => execute_process_due_unstakes(deps, env, limit),
        ExecuteMsg::ClaimRedemption { token_id } => {
            execute_claim_redemption(deps, env, info, token_id)
        }
        ExecuteMsg::ExecuteDraw {} => execute_draw(deps, env),
        ExecuteMsg::UpdateValidator {
            new_validator,
            redelegate_uluna,
        } => execute_update_validator(deps, info, new_validator, redelegate_uluna),
        ExecuteMsg::UpdateConfig {
            admin,
            base_token_uri,
            entry_deposit_uluna,
            exit_return_uluna,
            extra_stake_secs,
            unbonding_secs,
        } => execute_update_config(
            deps,
            info,
            admin,
            base_token_uri,
            entry_deposit_uluna,
            exit_return_uluna,
            extra_stake_secs,
            unbonding_secs,
        ),
    }
}

/// 1. MINT PASS: Giris tutarini alir, validatore stake eder, NFT mint eder ve vadesi dolan 7. gun unstake'leri tetikler
fn execute_mint_pass(deps: DepsMut, env: Env, info: MessageInfo) -> StdResult<Response> {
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

    NFT_OWNERS.save(deps.storage, token_id, &sender)?;
    OWNER_TOKENS.save(deps.storage, (&sender, token_id), &())?;
    ACTIVE_TOKENS.save(deps.storage, token_id, &())?;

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
    deps: DepsMut,
    env: Env,
    info: MessageInfo,
    token_id: u64,
) -> StdResult<Response> {
    let mut config = CONFIG.load(deps.storage)?;
    let owner = NFT_OWNERS
        .may_load(deps.storage, token_id)?
        .ok_or_else(|| StdError::generic_err("Hunter Pass bulunamadi veya zaten yakilmis."))?;

    if owner != info.sender.to_string() {
        return Err(StdError::generic_err(
            "Yalnizca bu Hunter Pass'in sahibi cikis (burn) yapabilir.",
        ));
    }

    if REDEMPTIONS.may_load(deps.storage, token_id)?.is_some() {
        return Err(StdError::generic_err(
            "Bu Pass icin zaten aktif bir cikis kaydi bulunuyor.",
        ));
    }

    NFT_OWNERS.remove(deps.storage, token_id);
    OWNER_TOKENS.remove(deps.storage, (&owner, token_id));
    ACTIVE_TOKENS.remove(deps.storage, token_id);

    let now = env.block.time.seconds();
    let unstake_at = now + config.extra_stake_secs;
    let unlocks_at = unstake_at + config.unbonding_secs;
    let return_amount = config.exit_return_uluna;
    let pool_keep = config
        .entry_deposit_uluna
        .saturating_sub(return_amount);

    let entry = RedemptionEntry {
        token_id,
        owner: owner.clone(),
        validator: config.validator.clone(),
        amount_uluna: return_amount,
        started_at: now,
        unstake_at,
        unlocks_at,
        unstaked_triggered: false,
        claimed: false,
    };

    REDEMPTIONS.save(deps.storage, token_id, &entry)?;

    config.active_nft_count = config.active_nft_count.saturating_sub(1);
    config.total_staked_uluna = config
        .total_staked_uluna
        .checked_sub(return_amount)
        .unwrap_or_default();
    config.permanent_pool_uluna += pool_keep;

    CONFIG.save(deps.storage, &config)?;

    Ok(Response::new()
        .add_attribute("action", "burn_pass")
        .add_attribute("token_id", token_id.to_string())
        .add_attribute("owner", owner)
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

    config.pending_claim_uluna = config
        .pending_claim_uluna
        .checked_sub(entry.amount_uluna)
        .unwrap_or_default();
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

/// 5. EXECUTE DRAW: Validator odullerini ceker ve reply asamasinda rastgele kazanan NFT sahibine odulu gonderir
fn execute_draw(deps: DepsMut, env: Env) -> StdResult<Response> {
    let mut config = CONFIG.load(deps.storage)?;

    if config.active_nft_count == 0 {
        return Err(StdError::generic_err(
            "Cekilis yapabilmek icin en az 1 aktif Hunter Pass olmalidir.",
        ));
    }

    let (auto_unstake_msgs, auto_unstaked_total) =
        collect_due_unstake_messages(deps.storage, env.block.time.seconds(), 5)?;
    config.pending_claim_uluna += auto_unstaked_total;
    CONFIG.save(deps.storage, &config)?;

    let withdraw_msg = CosmosMsg::Distribution(DistributionMsg::WithdrawDelegatorReward {
        validator: config.validator,
    });

    Ok(Response::new()
        .add_messages(auto_unstake_msgs)
        .add_submessage(SubMsg::reply_always(withdraw_msg, REPLY_DRAW_ID))
        .add_attribute("action", "execute_draw_initiated"))
}

#[entry_point]
pub fn reply(deps: DepsMut, env: Env, msg: Reply) -> StdResult<Response> {
    if msg.id != REPLY_DRAW_ID {
        return Err(StdError::generic_err("Bilinmeyen reply ID."));
    }

    let mut config = CONFIG.load(deps.storage)?;
    let contract_bal = deps
        .querier
        .query_balance(&env.contract.address, &config.denom)?;

    let prize_uluna = contract_bal
        .amount
        .saturating_sub(config.pending_claim_uluna);

    let active_ids: Vec<u64> = ACTIVE_TOKENS
        .keys(deps.storage, None, None, Order::Ascending)
        .collect::<StdResult<Vec<u64>>>()?;

    if active_ids.is_empty() {
        return Err(StdError::generic_err("Aktif Hunter Pass bulunamadi."));
    }

    let seed = env
        .block
        .time
        .nanos()
        .wrapping_add(env.block.height.wrapping_mul(1_000_003))
        .wrapping_add(config.current_week.wrapping_mul(97));
    let winner_index = (seed as usize) % active_ids.len();
    let winning_token_id = active_ids[winner_index];
    let winner_addr = NFT_OWNERS.load(deps.storage, winning_token_id)?;

    config.current_week += 1;
    let week = config.current_week;
    CONFIG.save(deps.storage, &config)?;

    let record = DrawRecord {
        week,
        winning_token_id,
        winner: winner_addr.clone(),
        prize_uluna,
        timestamp: env.block.time.seconds(),
    };
    DRAWS.save(deps.storage, week, &record)?;

    let mut resp = Response::new()
        .add_attribute("action", "execute_draw_completed")
        .add_attribute("week", week.to_string())
        .add_attribute("winning_token_id", winning_token_id.to_string())
        .add_attribute("winner", &winner_addr)
        .add_attribute("prize_uluna", prize_uluna.to_string());

    if !prize_uluna.is_zero() {
        resp = resp.add_message(CosmosMsg::Bank(BankMsg::Send {
            to_address: winner_addr,
            amount: vec![Coin {
                denom: config.denom,
                amount: prize_uluna,
            }],
        }));
    }

    Ok(resp)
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
pub fn migrate(deps: DepsMut, _env: Env, msg: MigrateMsg) -> StdResult<Response> {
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

    CONFIG.save(deps.storage, &config)?;
    Ok(Response::new()
        .add_attribute("action", "migrate")
        .add_attribute("version", CONTRACT_VERSION))
}

#[entry_point]
pub fn query(deps: Deps, env: Env, msg: QueryMsg) -> StdResult<Binary> {
    match msg {
        QueryMsg::GetConfig {} => to_json_binary(&CONFIG.load(deps.storage)?),
        QueryMsg::OwnerOf { token_id } => {
            let config = CONFIG.load(deps.storage)?;
            let owner = NFT_OWNERS.load(deps.storage, token_id)?;
            to_json_binary(&OwnerOfResponse {
                token_id,
                owner,
                token_uri: config.base_token_uri,
            })
        }
        QueryMsg::Tokens {
            owner,
            start_after,
            limit,
        } => {
            let max = limit.unwrap_or(50).min(100) as usize;
            let start = start_after.map(cw_storage_plus::Bound::exclusive);
            let tokens: Vec<u64> = OWNER_TOKENS
                .prefix(&owner)
                .keys(deps.storage, start, None, Order::Ascending)
                .take(max)
                .collect::<StdResult<Vec<u64>>>()?;
            to_json_binary(&TokensResponse { tokens })
        }
        QueryMsg::AllActiveTokens { start_after, limit } => {
            let max = limit.unwrap_or(100).min(250) as usize;
            let start = start_after.map(cw_storage_plus::Bound::exclusive);
            let tokens: Vec<u64> = ACTIVE_TOKENS
                .keys(deps.storage, start, None, Order::Ascending)
                .take(max)
                .collect::<StdResult<Vec<u64>>>()?;
            to_json_binary(&TokensResponse { tokens })
        }
        QueryMsg::GetRedemption { token_id } => {
            let entry = REDEMPTIONS.may_load(deps.storage, token_id)?;
            to_json_binary(&build_redemption_response(entry, env.block.time.seconds()))
        }
        QueryMsg::GetUserRedemptions { owner } => {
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
