//! Non-production query-only measurement contract. Never handles funds.
use cosmwasm_std::{entry_point, Binary, Deps, DepsMut, Env, MessageInfo, Response, StdError, StdResult, to_json_binary};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
#[derive(Serialize, Deserialize)]
pub struct Query { pub seed: Binary, pub steps: u32 }
#[entry_point]
pub fn instantiate(_: DepsMut, _: Env, info: MessageInfo, _: cosmwasm_std::Empty) -> StdResult<Response> {
    if !info.funds.is_empty() { return Err(StdError::generic_err("No funds accepted")); }
    Ok(Response::new())
}
#[entry_point]
pub fn query(_: Deps, _: Env, msg: Query) -> StdResult<Binary> {
    if msg.seed.len()!=64 || msg.steps>10000 { return Err(StdError::generic_err("Probe bounds")); }
    let mut x=[0u8;64];x.copy_from_slice(msg.seed.as_slice());
    for _ in 0..msg.steps { x=Sha512::digest(x).into(); }
    to_json_binary(&Binary::from(x.to_vec()))
}
