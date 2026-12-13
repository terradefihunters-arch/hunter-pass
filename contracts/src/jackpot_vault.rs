//! Independent, TEST-ONLY CW20 custody boundary.
//! No payout or arbitrary transfer entrypoint. Never send production assets.
//! The real Eris adapter and audited draw settlement are intentionally absent.
use cosmwasm_std::{
    entry_point, to_json_binary, Addr, Binary, Deps, DepsMut, Env, MessageInfo,
    Response, StdError, StdResult, Uint128,
};
use cw_storage_plus::Item;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct InstantiateMsg {
    pub principal_contract: String,
    pub amp_luna_token: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct VaultConfig {
    pub principal_contract: Addr,
    pub amp_luna_token: Addr,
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
    let cfg = VaultConfig {
        principal_contract: deps.api.addr_validate(&msg.principal_contract)?,
        amp_luna_token: deps.api.addr_validate(&msg.amp_luna_token)?,
    };
    if cfg.principal_contract == cfg.amp_luna_token
        || cfg.principal_contract == env.contract.address
        || cfg.amp_luna_token == env.contract.address {
        return Err(StdError::generic_err("Principal, token, and vault must be distinct."));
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
            if deps.api.addr_validate(&receive.sender)? != cfg.principal_contract {
                return Err(StdError::generic_err("Only configured principal contract may send reward hooks."));
            }
            if receive.amount.is_zero() || !receive.msg.is_empty() {
                return Err(StdError::generic_err("Invalid reward deposit."));
            }
            // Actual balance, not a caller-supplied or estimated jackpot.
            let balance = token_balance(deps.as_ref(), &env, &cfg)?;
            if balance < receive.amount {
                return Err(StdError::generic_err("Token balance below reported deposit."));
            }
            Ok(Response::new().add_attribute("action", "reward_received")
                .add_attribute("amount", receive.amount.to_string())
                .add_attribute("actual_token_balance", balance.to_string()))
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
        let msg = InstantiateMsg { principal_contract: "principal".into(), amp_luna_token: "amplunatest".into() };
        assert!(instantiate(deps.as_mut(), env.clone(), mock_info("creator", &coins(1,"uluna")), msg.clone()).is_err());
        let mut mainnet = env.clone();
        mainnet.block.chain_id = "phoenix-1".into();
        assert!(instantiate(deps.as_mut(), mainnet, mock_info("creator", &[]), msg.clone()).is_err());
        instantiate(deps.as_mut(), env.clone(), mock_info("creator", &[]), msg).unwrap();
        let receive = ExecuteMsg::Receive(Cw20ReceiveMsg { sender: "principal".into(), amount: Uint128::new(10), msg: Binary::default() });
        assert!(execute(deps.as_mut(), env.clone(), mock_info("bot", &[]), receive.clone()).is_err());
        let impostor = ExecuteMsg::Receive(Cw20ReceiveMsg { sender: "bot".into(), amount: Uint128::new(10), msg: Binary::default() });
        assert!(execute(deps.as_mut(), env.clone(), mock_info("amplunatest", &[]), impostor).is_err());
        assert!(execute(deps.as_mut(), env.clone(), mock_info("amplunatest", &coins(1,"uluna")), receive.clone()).is_err());
        let res = execute(deps.as_mut(), env.clone(), mock_info("amplunatest", &[]), receive).unwrap();
        assert!(res.messages.is_empty());
        let result: JackpotBalanceResponse = from_json(query(deps.as_ref(), env, QueryMsg::JackpotBalance {}).unwrap()).unwrap();
        assert_eq!(result.amp_luna_balance, Uint128::new(250_000_000));
        assert!(!result.settlement_enabled);
    }
}
