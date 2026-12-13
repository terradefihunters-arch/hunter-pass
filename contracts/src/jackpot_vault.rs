//! Independent ampLUNA custody and bounded payout development contract.
//! Target: phoenix-1. Production deployment remains blocked pending audit.
//! Fee on authenticated reward inflows only; no arbitrary withdrawal.
use cosmwasm_std::{
    entry_point, from_json, to_json_binary, Addr, Binary, Deps, DepsMut, Env, MessageInfo,
    Response, StdError, StdResult, Uint128, WasmMsg,
};
use cw_storage_plus::Item;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct InstantiateMsg {
    pub principal_contract: String,
    pub amp_luna_token: String,
    // Required public protocol wallet, fixed at instantiation.
    pub protocol_fee_recipient: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct VaultConfig {
    pub principal_contract: Addr,
    pub amp_luna_token: Addr,
    pub protocol_fee_recipient: Addr,
    pub protocol_fee_bps: u16,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Cw20ReceiveMsg {
    pub sender: String,
    pub amount: Uint128,
    pub msg: Binary,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ExecuteMsg {
    Receive(Cw20ReceiveMsg),
    SyncDonations {},
    ReserveDraw { week: u64, expected_pot: Uint128 },
    SetWinners { week: u64, winner_count: u64 },
    PayBatch { week: u64, winners: Vec<WinnerPayment> },
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct WinnerPayment {
    pub token_id: u64,
    pub recipient: String,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct ReservedDraw {
    week: u64,
    pot: Uint128,
    share: Option<Uint128>,
    remaining: u64,
    last_token_id: Option<u64>,
}
const ACCOUNTED: Item<Uint128> = Item::new("accounted_amp");
const STORAGE_LAYOUT: Item<u32> = Item::new("vault_storage_layout");
const LAYOUT_VERSION: u32 = 1;
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MigrateMsg {}
const RESERVED: Item<ReservedDraw> = Item::new("reserved_draw");
const LAST_DRAW: Item<u64> = Item::new("last_settled_draw");
const MAX_PAYMENTS: usize = 25;
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PrincipalQuery { GetDrawStatus {} }
#[derive(Deserialize)]
struct PrincipalStatus {
    next_draw_at: u64,
    pending_draw: Option<serde::de::IgnoredAny>,
}
/// Explicit CW20 Send hook for irrevocable, fee-free ampLUNA donations.
/// Empty hook remains reserved for the principal's converted staking rewards.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ReceiveHook {
    DonateJackpot {},
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum QueryMsg {
    Config {},
    JackpotBalance {},
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
enum TokenQuery {
    Balance { address: String },
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct TokenBalance {
    balance: Uint128,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct JackpotBalanceResponse {
    pub amp_luna_balance: Uint128,
    pub token: Addr,
    pub available_amp_luna: Uint128,
    pub reserved_amp_luna: Uint128,
    pub unallocated_amp_luna: Uint128,
    pub settlement_enabled: bool,
}
const CONFIG: Item<VaultConfig> = Item::new("vault_config");
const PROTOCOL_FEE_BPS: u16 = 1000;
const PROTOCOL_FEE_RECIPIENT: &str = "terra1crqergz7hcqmtf7fltz07q73th9skzmdq3rs9y";
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
enum TokenExecute {
    Transfer { recipient: String, amount: Uint128 },
}
// Dividing by ten cannot overflow. Fractional micro-token dust stays in jackpot.
fn reward_split(amount: Uint128) -> StdResult<(Uint128, Uint128)> {
    let fee = amount.checked_div(Uint128::new(10))
        .map_err(|_| StdError::generic_err("Fee calculation failed."))?;
    let jackpot = amount.checked_sub(fee)
        .map_err(|_| StdError::generic_err("Fee exceeds reward."))?;
    Ok((jackpot, fee))
}

fn ensure_test(env: &Env) -> StdResult<()> {
    // Target chain is Phoenix-1; no production funds before review.
    if env.block.chain_id != "hunter-pass-local"
        && !(env.block.chain_id == "phoenix-1" && super::MAINNET_RELEASE_ENABLED) {
        return Err(StdError::generic_err("Phoenix-1 vault: local mock execution only until audited release."));
    }
    Ok(())
}
fn no_native_funds(info: &MessageInfo) -> StdResult<()> {
    if !info.funds.is_empty() {
        return Err(StdError::generic_err("Vault never accepts native LUNA through execute."));
    }
    Ok(())
}
fn token_balance(deps: Deps, env: &Env, cfg: &VaultConfig) -> StdResult<Uint128> {
    let response: TokenBalance = deps.querier.query_wasm_smart(
        cfg.amp_luna_token.clone(),
        &TokenQuery::Balance { address: env.contract.address.to_string() },
    )?;
    Ok(response.balance)
}

#[entry_point]
pub fn instantiate(deps: DepsMut, env: Env, info: MessageInfo, msg: InstantiateMsg) -> StdResult<Response> {
    ensure_test(&env)?;
    no_native_funds(&info)?;
    if msg.protocol_fee_recipient != PROTOCOL_FEE_RECIPIENT {
        return Err(StdError::generic_err("Protocol fee recipient must match the fixed deployment address."));
    }
    if env.block.chain_id == "phoenix-1"
        && msg.amp_luna_token != "terra1ecgazyd0waaj3g7l9cmy5gulhxkps2gmxu9ghducvuypjq68mq2s5lvsct" {
        return Err(StdError::generic_err("Expected published Phoenix-1 ampLUNA."));
    }
    let cfg = VaultConfig {
        principal_contract: deps.api.addr_validate(&msg.principal_contract)?,
        amp_luna_token: deps.api.addr_validate(&msg.amp_luna_token)?,
        protocol_fee_recipient: deps.api.addr_validate(PROTOCOL_FEE_RECIPIENT)?,
        protocol_fee_bps: PROTOCOL_FEE_BPS,
    };
    if cfg.principal_contract == cfg.amp_luna_token
        || cfg.principal_contract == env.contract.address
        || cfg.amp_luna_token == env.contract.address
        || cfg.protocol_fee_recipient == env.contract.address
        || cfg.protocol_fee_recipient == cfg.principal_contract
        || cfg.protocol_fee_recipient == cfg.amp_luna_token {
        return Err(StdError::generic_err("Principal, token, vault, and fee recipient must be distinct."));
    }
    // Confirm the configured token supports the CW20 balance query.
    token_balance(deps.as_ref(), &env, &cfg)?;
    CONFIG.save(deps.storage, &cfg)?;
    STORAGE_LAYOUT.save(deps.storage, &LAYOUT_VERSION)?;
    ACCOUNTED.save(deps.storage, &Uint128::zero())?;
    LAST_DRAW.save(deps.storage, &0)?;
    cw2::set_contract_version(deps.storage, "crates.io:hunter-pass-jackpot-dev", env!("CARGO_PKG_VERSION"))?;
    Ok(Response::new().add_attribute("action", "instantiate_dev_jackpot"))
}

fn inflows_open(deps: Deps, env: &Env, cfg: &VaultConfig) -> StdResult<()> {
    let status: PrincipalStatus = deps.querier.query_wasm_smart(cfg.principal_contract.clone(), &PrincipalQuery::GetDrawStatus {})?;
    if status.pending_draw.is_some() || env.block.time.seconds() >= status.next_draw_at
        || RESERVED.may_load(deps.storage)?.is_some() {
        return Err(StdError::generic_err("Draw cutoff: jackpot inflows reopen after settlement."));
    }
    Ok(())
}
fn require_principal(info: &MessageInfo, cfg: &VaultConfig) -> StdResult<()> {
    if info.sender != cfg.principal_contract {
        return Err(StdError::generic_err("Only principal contract may authorize draw settlement."));
    }
    Ok(())
}
fn available_balance(deps: Deps, env: &Env, cfg: &VaultConfig) -> StdResult<(Uint128, Uint128)> {
    let actual = token_balance(deps, env, cfg)?;
    let accounted = ACCOUNTED.load(deps.storage)?;
    if actual < accounted { return Err(StdError::generic_err("Vault balance below accounted funds.")); }
    Ok((actual, accounted))
}
fn reserved_amount(reserved: &ReservedDraw) -> StdResult<Uint128> {
    match reserved.share {
        None => Ok(reserved.pot),
        Some(share) => share.checked_mul(Uint128::from(reserved.remaining))
            .map_err(|_| StdError::generic_err("Reserved amount overflow.")),
    }
}
#[entry_point]
pub fn execute(deps: DepsMut, env: Env, info: MessageInfo, msg: ExecuteMsg) -> StdResult<Response> {
    ensure_test(&env)?;
    no_native_funds(&info)?;
    let cfg = CONFIG.load(deps.storage)?;
    match msg {
        ExecuteMsg::SyncDonations {} => {
            // Direct CW20 transfers cannot run hooks. Include their surplus
            // only before the scheduled cutoff, never after the beacon is known.
            inflows_open(deps.as_ref(), &env, &cfg)?;
            let (actual, accounted) = available_balance(deps.as_ref(), &env, &cfg)?;
            ACCOUNTED.save(deps.storage, &actual)?;
            Ok(Response::new().add_attribute("action", "sync_donations")
                .add_attribute("donated_amp", actual.checked_sub(accounted)?.to_string()))
        }
        ExecuteMsg::ReserveDraw { week, expected_pot } => {
            require_principal(&info, &cfg)?;
            if RESERVED.may_load(deps.storage)?.is_some() || week <= LAST_DRAW.load(deps.storage)? {
                return Err(StdError::generic_err("Draw already reserved or settled."));
            }
            let (_, accounted) = available_balance(deps.as_ref(), &env, &cfg)?;
            if expected_pot != accounted { return Err(StdError::generic_err("Jackpot snapshot mismatch.")); }
            RESERVED.save(deps.storage, &ReservedDraw {
                week, pot: accounted, share: None, remaining: 0, last_token_id: None,
            })?;
            Ok(Response::new().add_attribute("action", "reserve_draw").add_attribute("week", week.to_string()))
        }
        ExecuteMsg::SetWinners { week, winner_count } => {
            require_principal(&info, &cfg)?;
            let mut draw = RESERVED.load(deps.storage)?;
            if draw.week != week || draw.share.is_some() {
                return Err(StdError::generic_err("Wrong or already resolved draw."));
            }
            let share = if winner_count == 0 { Uint128::zero() } else {
                draw.pot.checked_div(Uint128::from(winner_count))
                    .map_err(|_| StdError::generic_err("Invalid winner count."))?
            };
            if share.is_zero() {
                RESERVED.remove(deps.storage);
                LAST_DRAW.save(deps.storage, &week)?;
            } else {
                draw.share = Some(share);
                draw.remaining = winner_count;
                RESERVED.save(deps.storage, &draw)?;
            }
            Ok(Response::new().add_attribute("action", "set_winners")
                .add_attribute("share_amp", share.to_string()))
        }
        ExecuteMsg::PayBatch { week, winners } => {
            require_principal(&info, &cfg)?;
            let mut draw = RESERVED.load(deps.storage)?;
            let share = draw.share.ok_or_else(|| StdError::generic_err("Draw has not been verified."))?;
            if week != draw.week || winners.is_empty() || winners.len() > MAX_PAYMENTS
                || winners.len() as u64 > draw.remaining {
                return Err(StdError::generic_err("Invalid payout batch."));
            }
            let (_, mut accounted) = available_balance(deps.as_ref(), &env, &cfg)?;
            let mut response = Response::new().add_attribute("action", "pay_batch").add_attribute("week", week.to_string());
            for winner in winners {
                if draw.last_token_id.map(|last| winner.token_id <= last).unwrap_or(winner.token_id == 0) {
                    return Err(StdError::generic_err("Duplicate or out-of-order winner."));
                }
                let recipient = deps.api.addr_validate(&winner.recipient)?;
                // A pass transferred to the vault itself cannot withdraw its
                // prize; its share stays in the jackpot instead of self-transferring.
                if recipient != env.contract.address {
                    accounted = accounted.checked_sub(share)?;
                    response = response.add_message(WasmMsg::Execute {
                        contract_addr: cfg.amp_luna_token.to_string(),
                        msg: to_json_binary(&TokenExecute::Transfer { recipient: recipient.to_string(), amount: share })?,
                        funds: vec![],
                    });
                }
                draw.last_token_id = Some(winner.token_id);
                draw.remaining -= 1;
                response = response.add_attribute("paid_token_id", winner.token_id.to_string());
            }
            ACCOUNTED.save(deps.storage, &accounted)?;
            if draw.remaining == 0 {
                RESERVED.remove(deps.storage);
                LAST_DRAW.save(deps.storage, &week)?;
            } else { RESERVED.save(deps.storage, &draw)?; }
            Ok(response)
        }
        ExecuteMsg::Receive(receive) => {
            if info.sender != cfg.amp_luna_token {
                return Err(StdError::generic_err("Unexpected CW20 contract."));
            }
            inflows_open(deps.as_ref(), &env, &cfg)?;
            let donor = deps.api.addr_validate(&receive.sender)?;
            if donor == env.contract.address || receive.amount.is_zero() {
                return Err(StdError::generic_err("Invalid deposit."));
            }
            let balance = token_balance(deps.as_ref(), &env, &cfg)?;
            let old = ACCOUNTED.load(deps.storage)?;
            if balance < old.checked_add(receive.amount)? {
                return Err(StdError::generic_err("Token balance below accounted deposit."));
            }
            if !receive.msg.is_empty() {
                match from_json::<ReceiveHook>(&receive.msg)? {
                    ReceiveHook::DonateJackpot {} => {
                        // The principal must not bypass its mandatory fee by
                        // designating converted staking rewards as donations.
                        if donor == cfg.principal_contract {
                            return Err(StdError::generic_err("Principal must use the reward hook."));
                        }
                        ACCOUNTED.save(deps.storage, &old.checked_add(receive.amount)?)?;
                        return Ok(Response::new()
                            .add_attribute("action", "donate_jackpot")
                            .add_attribute("donor", donor.as_str())
                            .add_attribute("donated_amp", receive.amount.to_string())
                            .add_attribute("protocol_fee_amp", "0")
                            .add_attribute("actual_token_balance", balance.to_string()));
                    }
                }
            }
            if donor != cfg.principal_contract {
                return Err(StdError::generic_err("Only configured principal contract may send reward hooks."));
            }
            // A verified CW20 Send from the principal contract denotes newly
            // converted staking rewards. Charge only this incoming amount.
            // Existing balance, direct CW20 Transfer donations and token
            // exchange-rate appreciation are never included in the fee base.
            let (jackpot, fee) = reward_split(receive.amount)?;
            ACCOUNTED.save(deps.storage, &old.checked_add(jackpot)?)?;
            let expected_after_fee = balance.checked_sub(fee)
                .map_err(|_| StdError::generic_err("Insufficient reward balance."))?;
            let mut response = Response::new()
                .add_attribute("action", "reward_received")
                .add_attribute("gross_reward_amp", receive.amount.to_string())
                .add_attribute("jackpot_added_amp", jackpot.to_string())
                .add_attribute("protocol_fee_amp", fee.to_string())
                .add_attribute("expected_balance_after_fee_amp", expected_after_fee.to_string());
            if !fee.is_zero() {
                // Recipient and token are immutable config, never keeper input.
                // If this transfer fails, the entire CW20 Send transaction rolls back.
                response = response.add_message(WasmMsg::Execute {
                    contract_addr: cfg.amp_luna_token.to_string(),
                    msg: to_json_binary(&TokenExecute::Transfer {
                        recipient: cfg.protocol_fee_recipient.to_string(),
                        amount: fee,
                    })?,
                    funds: vec![],
                });
            }
            Ok(response)
        }
    }
}

/// Compatible code upgrades keep the original token, fee wallet and all balances.
#[entry_point]
pub fn migrate(deps: DepsMut, env: Env, _msg: MigrateMsg) -> StdResult<Response> {
    ensure_test(&env)?;
    if STORAGE_LAYOUT.may_load(deps.storage)? != Some(LAYOUT_VERSION) {
        return Err(StdError::generic_err("Unknown vault layout; independently reviewed migration required."));
    }
    if RESERVED.may_load(deps.storage)?.is_some() {
        return Err(StdError::generic_err("Finish pending draw before migration."));
    }
    let cfg = CONFIG.load(deps.storage)?;
    if cfg.protocol_fee_bps != PROTOCOL_FEE_BPS || cfg.protocol_fee_recipient.as_str() != PROTOCOL_FEE_RECIPIENT {
        return Err(StdError::generic_err("Unexpected fixed fee configuration."));
    }
    available_balance(deps.as_ref(), &env, &cfg)?;
    cw2::set_contract_version(deps.storage, "crates.io:hunter-pass-jackpot-dev", env!("CARGO_PKG_VERSION"))?;
    Ok(Response::new().add_attribute("action", "compatible_vault_migration"))
}

#[entry_point]
pub fn query(deps: Deps, env: Env, msg: QueryMsg) -> StdResult<Binary> {
    let cfg = CONFIG.load(deps.storage)?;
    match msg {
        QueryMsg::Config {} => to_json_binary(&cfg),
        QueryMsg::JackpotBalance {} => {
            let (actual, accounted) = available_balance(deps, &env, &cfg)?;
            let reserved = RESERVED.may_load(deps.storage)?.as_ref().map(reserved_amount).transpose()?.unwrap_or_default();
            to_json_binary(&JackpotBalanceResponse {
                amp_luna_balance: actual,
                token: cfg.amp_luna_token,
                available_amp_luna: accounted.checked_sub(reserved)?,
                reserved_amp_luna: reserved,
                unallocated_amp_luna: actual.checked_sub(accounted)?,
                settlement_enabled: true,
            })
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmwasm_std::{coins, from_json, ContractResult, SystemResult, WasmQuery};
    use cosmwasm_std::testing::{mock_dependencies, mock_env, mock_info};

    #[test]
    fn reserved_jackpot_pays_only_once_and_keeps_dust_and_late_transfers() {
        let mut deps = mock_dependencies();
        let mut env = mock_env();
        env.block.chain_id = "hunter-pass-local".into();
        use std::sync::{Arc, Mutex};
        let actual = Arc::new(Mutex::new(100u128));
        let read = actual.clone();
        let due = Arc::new(Mutex::new(false));
        let read_due = due.clone();
        let now = env.block.time.seconds();
        deps.querier.update_wasm(move |q| {
            let data = match q {
                WasmQuery::Smart { contract_addr, .. } if contract_addr == "amplunatest" =>
                    to_json_binary(&TokenBalance { balance: Uint128::new(*read.lock().unwrap()) }).unwrap(),
                WasmQuery::Smart { contract_addr, .. } if contract_addr == "principal" => Binary::from(
                    format!(r#"{{"next_draw_at":{},"pending_draw":null}}"#, if *read_due.lock().unwrap() { now } else { now+1 }).into_bytes()
                ),
                _ => panic!("Unexpected query"),
            };
            SystemResult::Ok(ContractResult::Ok(data))
        });
        instantiate(deps.as_mut(), env.clone(), mock_info("creator", &[]), InstantiateMsg {
            principal_contract: "principal".into(), amp_luna_token: "amplunatest".into(),
            protocol_fee_recipient: PROTOCOL_FEE_RECIPIENT.into(),
        }).unwrap();
        execute(deps.as_mut(), env.clone(), mock_info("anyone", &[]), ExecuteMsg::SyncDonations {}).unwrap();
        *due.lock().unwrap() = true;
        *actual.lock().unwrap() = 150; // Late transfer must not enter this draw.
        assert!(execute(deps.as_mut(), env.clone(), mock_info("keeper", &[]), ExecuteMsg::SyncDonations {}).is_err());
        let reserve = ExecuteMsg::ReserveDraw { week: 1, expected_pot: Uint128::new(100) };
        assert!(execute(deps.as_mut(), env.clone(), mock_info("keeper", &[]), reserve.clone()).is_err());
        execute(deps.as_mut(), env.clone(), mock_info("principal", &[]), reserve.clone()).unwrap();
        assert!(execute(deps.as_mut(), env.clone(), mock_info("principal", &[]), reserve).is_err());
        execute(deps.as_mut(), env.clone(), mock_info("principal", &[]), ExecuteMsg::SetWinners { week: 1, winner_count: 3 }).unwrap();
        let q: JackpotBalanceResponse = from_json(query(deps.as_ref(), env.clone(), QueryMsg::JackpotBalance {}).unwrap()).unwrap();
        assert_eq!(q.reserved_amp_luna, Uint128::new(99));
        assert_eq!(q.available_amp_luna, Uint128::new(1));
        assert_eq!(q.unallocated_amp_luna, Uint128::new(50));
        assert!(migrate(deps.as_mut(), env.clone(), MigrateMsg {}).is_err());
        let pay = |id| ExecuteMsg::PayBatch { week: 1, winners: vec![WinnerPayment { token_id:id, recipient:"alice".into() }] };
        assert!(execute(deps.as_mut(), env.clone(), mock_info("keeper", &[]), pay(1)).is_err());
        let p = execute(deps.as_mut(), env.clone(), mock_info("principal", &[]), pay(1)).unwrap();
        assert_eq!(p.messages.len(), 1);
        *actual.lock().unwrap() = 117;
        assert!(execute(deps.as_mut(), env.clone(), mock_info("principal", &[]), pay(1)).is_err());
        execute(deps.as_mut(), env.clone(), mock_info("principal", &[]), pay(2)).unwrap();
        *actual.lock().unwrap() = 84;
        execute(deps.as_mut(), env.clone(), mock_info("principal", &[]), pay(3)).unwrap();
        *actual.lock().unwrap() = 51;
        assert!(execute(deps.as_mut(), env.clone(), mock_info("principal", &[]), pay(3)).is_err());
        let q: JackpotBalanceResponse = from_json(query(deps.as_ref(), env.clone(), QueryMsg::JackpotBalance {}).unwrap()).unwrap();
        assert_eq!(q.reserved_amp_luna, Uint128::zero());
        assert_eq!(q.available_amp_luna, Uint128::new(1));
        assert_eq!(q.unallocated_amp_luna, Uint128::new(50));
        *due.lock().unwrap() = false;
        execute(deps.as_mut(), env.clone(), mock_info("anyone", &[]), ExecuteMsg::SyncDonations {}).unwrap();
        migrate(deps.as_mut(), env.clone(), MigrateMsg {}).unwrap();
        let q: JackpotBalanceResponse = from_json(query(deps.as_ref(), env, QueryMsg::JackpotBalance {}).unwrap()).unwrap();
        assert_eq!(q.available_amp_luna, Uint128::new(51));
        assert_eq!(LAST_DRAW.load(deps.as_ref().storage).unwrap(), 1);
    }

    #[test]
    fn fixed_fee_conservation_and_rounding() {
        for gross in [0u128, 1, 9, 10, 11, 1_000_000_000, u128::MAX] {
            let gross = Uint128::new(gross);
            let (jackpot, fee) = reward_split(gross).unwrap();
            assert_eq!(fee, Uint128::new(gross.u128() / 10));
            assert_eq!(jackpot.checked_add(fee).unwrap(), gross);
        }
        assert_eq!(reward_split(Uint128::new(1_000_000_000)).unwrap(),
            (Uint128::new(900_000_000), Uint128::new(100_000_000)));
    }

    #[test]
    fn token_and_principal_are_fixed_and_balance_is_queried() {
        let mut deps = mock_dependencies();
        let mut env = mock_env();
        env.block.chain_id = "hunter-pass-local".into();
        deps.querier.update_wasm(|q| match q {
            WasmQuery::Smart { contract_addr, .. } if contract_addr == "amplunatest" =>
                SystemResult::Ok(ContractResult::Ok(to_json_binary(&TokenBalance {
                    balance: Uint128::new(250_000_000),
                }).unwrap())),
            WasmQuery::Smart { contract_addr, .. } if contract_addr == "principal" =>
                SystemResult::Ok(ContractResult::Ok(Binary::from(br#"{"next_draw_at":9999999999,"pending_draw":null}"#.to_vec()))),
            _ => panic!("Unexpected token query"),
        });
        let msg = InstantiateMsg { principal_contract: "principal".into(), amp_luna_token: "amplunatest".into(), protocol_fee_recipient: PROTOCOL_FEE_RECIPIENT.into() };
        assert!(instantiate(deps.as_mut(), env.clone(), mock_info("creator", &coins(1,"uluna")), msg.clone()).is_err());
        let mut mainnet = env.clone();
        mainnet.block.chain_id = "phoenix-1".into();
        assert!(instantiate(deps.as_mut(), mainnet, mock_info("creator", &[]), msg.clone()).is_err());
        let mut invalid = msg.clone();
        invalid.protocol_fee_recipient = "anotherwallet".into();
        assert!(instantiate(deps.as_mut(), env.clone(), mock_info("creator", &[]), invalid).is_err());
        instantiate(deps.as_mut(), env.clone(), mock_info("creator", &[]), msg).unwrap();
        let receive = ExecuteMsg::Receive(Cw20ReceiveMsg { sender: "principal".into(), amount: Uint128::new(10), msg: Binary::default() });
        assert!(execute(deps.as_mut(), env.clone(), mock_info("bot", &[]), receive.clone()).is_err());
        let impostor = ExecuteMsg::Receive(Cw20ReceiveMsg { sender: "bot".into(), amount: Uint128::new(10), msg: Binary::default() });
        assert!(execute(deps.as_mut(), env.clone(), mock_info("amplunatest", &[]), impostor).is_err());
        assert!(execute(deps.as_mut(), env.clone(), mock_info("amplunatest", &coins(1,"uluna")), receive.clone()).is_err());
        let res = execute(deps.as_mut(), env.clone(), mock_info("amplunatest", &[]), receive).unwrap();
        assert_eq!(res.messages.len(), 1);
        match &res.messages[0].msg {
            cosmwasm_std::CosmosMsg::Wasm(WasmMsg::Execute { contract_addr, msg, funds }) => {
                assert_eq!(contract_addr, "amplunatest");
                assert!(funds.is_empty());
                let transfer: TokenExecute = from_json(msg).unwrap();
                assert_eq!(transfer, TokenExecute::Transfer {
                    recipient: PROTOCOL_FEE_RECIPIENT.into(), amount: Uint128::new(1),
                });
            }
            _ => panic!("Only the fixed CW20 fee transfer is permitted."),
        }
        // The queried mock balance is not an executed CW20 transfer.
        // No fake debit is made in the vault's query response.
        let result: JackpotBalanceResponse = from_json(query(deps.as_ref(), env, QueryMsg::JackpotBalance {}).unwrap()).unwrap();
        assert_eq!(result.amp_luna_balance, Uint128::new(250_000_000));
        assert!(result.settlement_enabled);
        assert_eq!(result.available_amp_luna, Uint128::new(9));
        let mut donation_env = mock_env();
        donation_env.block.chain_id = "hunter-pass-local".into();
        let donate = |sender: &str, amount: u128| ExecuteMsg::Receive(Cw20ReceiveMsg {
            sender: sender.into(), amount: Uint128::new(amount),
            msg: to_json_binary(&ReceiveHook::DonateJackpot {}).unwrap(),
        });
        assert!(execute(deps.as_mut(), donation_env.clone(), mock_info("bot", &[]), donate("alice", 100)).is_err());
        assert!(execute(deps.as_mut(), donation_env.clone(), mock_info("amplunatest", &[]), donate("principal", 100)).is_err());
        assert!(execute(deps.as_mut(), donation_env.clone(), mock_info("amplunatest", &[]), donate("alice", 0)).is_err());
        let donation = execute(deps.as_mut(), donation_env, mock_info("amplunatest", &[]), donate("alice", 100)).unwrap();
        assert!(donation.messages.is_empty());
        assert!(donation.attributes.iter().any(|a| a.key == "protocol_fee_amp" && a.value == "0"));
        let cfg: VaultConfig = from_json(query(deps.as_ref(), {
            let mut e = mock_env();
            e.block.chain_id = "hunter-pass-local".into();
            e
        }, QueryMsg::Config {}).unwrap()).unwrap();
        assert_eq!(cfg.protocol_fee_bps, 1000);
        assert_eq!(cfg.protocol_fee_recipient.as_str(), PROTOCOL_FEE_RECIPIENT);
    }
}
