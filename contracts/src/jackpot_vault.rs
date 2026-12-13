//! Independent, TEST-ONLY CW20 custody boundary.
//! Fixed 10% fee on principal reward hooks only; no prize payout or arbitrary transfer.
//! Never send production assets.
//! The real Eris adapter and audited draw settlement are intentionally absent.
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
    // Deliberate deny-by-default for real Terra mainnet. This module is
    // not an audited settlement contract and has no withdrawal path.
    if !matches!(env.block.chain_id.as_str(), "pisco-1" | "cosmos-testnet-14002" | "hunter-pass-local") {
        return Err(StdError::generic_err("Development vault: unsupported chain."));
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
    cw2::set_contract_version(deps.storage, "crates.io:hunter-pass-jackpot-dev", env!("CARGO_PKG_VERSION"))?;
    Ok(Response::new().add_attribute("action", "instantiate_dev_jackpot"))
}

#[entry_point]
pub fn execute(deps: DepsMut, env: Env, info: MessageInfo, msg: ExecuteMsg) -> StdResult<Response> {
    ensure_test(&env)?;
    no_native_funds(&info)?;
    let cfg = CONFIG.load(deps.storage)?;
    match msg {
        ExecuteMsg::Receive(receive) => {
            if info.sender != cfg.amp_luna_token {
                return Err(StdError::generic_err("Unexpected CW20 contract."));
            }
            let donor = deps.api.addr_validate(&receive.sender)?;
            if donor == env.contract.address || receive.amount.is_zero() {
                return Err(StdError::generic_err("Invalid deposit."));
            }
            let balance = token_balance(deps.as_ref(), &env, &cfg)?;
            if balance < receive.amount {
                return Err(StdError::generic_err("Token balance below reported deposit."));
            }
            if !receive.msg.is_empty() {
                match from_json::<ReceiveHook>(&receive.msg)? {
                    ReceiveHook::DonateJackpot {} => {
                        // The principal must not bypass its mandatory fee by
                        // designating converted staking rewards as donations.
                        if donor == cfg.principal_contract {
                            return Err(StdError::generic_err("Principal must use the reward hook."));
                        }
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

#[entry_point]
pub fn query(deps: Deps, env: Env, msg: QueryMsg) -> StdResult<Binary> {
    let cfg = CONFIG.load(deps.storage)?;
    match msg {
        QueryMsg::Config {} => to_json_binary(&cfg),
        QueryMsg::JackpotBalance {} => to_json_binary(&JackpotBalanceResponse {
            amp_luna_balance: token_balance(deps, &env, &cfg)?,
            token: cfg.amp_luna_token,
            settlement_enabled: false,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmwasm_std::{coins, from_json, ContractResult, SystemResult, WasmQuery};
    use cosmwasm_std::testing::{mock_dependencies, mock_env, mock_info};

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
        assert!(!result.settlement_enabled);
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
