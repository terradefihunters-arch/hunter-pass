//! Isolated no-funds gas probe for the same verification code used by Hunter Pass.
//! This binary is not the Hunter Pass deployment artifact.
use cosmwasm_std::{entry_point, to_json_binary, Binary, Deps, Env, StdResult};
use serde::{Deserialize, Serialize};
use tendermint::block::Header;
#[path = "../../../contracts/src/terra_headers.rs"]
mod terra_headers;
use terra_headers::HeaderProof;

#[derive(Serialize, Deserialize)]
pub struct AnchorBlock { pub height: u64, pub time: u64, pub hash: Binary }
#[derive(Serialize, Deserialize)]
pub struct SudoMsg { pub scheduled_at: u64, pub prior_height: u64, pub prior_time: u64, pub blocks: [AnchorBlock; 3] }
#[derive(Serialize, Deserialize, Clone)]
pub struct Probe { pub cutoff: u64, pub predecessors: [Header; 3], pub proof: HeaderProof }

#[entry_point]
pub fn query(_: Deps, env: Env, p: Probe) -> StdResult<Binary> {
    let checkpoint = &p.predecessors[0];
    terra_headers::check_checkpoint(&env, checkpoint, p.cutoff)?;
    let a = terra_headers::draw_anchor(&env,p.cutoff,p.cutoff+7200,&p.predecessors,&p.proof.signed_header.header)?;
    terra_headers::verify_update(&env,checkpoint,&p.proof)?;
    to_json_binary(&a)
}
