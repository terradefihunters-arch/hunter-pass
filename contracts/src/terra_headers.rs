//! Permissionless transport for authenticated Terra consensus headers.
//! No RPC trust: the checkpoint is pinned at instantiation, then advanced using
//! the upstream Tendermint light-client verifier and its trust assumptions.
use super::{AnchorBlock, SudoMsg};
use cosmwasm_std::{Binary, Env, StdError, StdResult};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tendermint::{block::{Header, signed_header::SignedHeader}, validator::Set};
use tendermint_light_client_verifier::{
    options::Options, types::{TrustedBlockState, UntrustedBlockState},
    Verdict, Verifier,
};

#[cfg(not(target_arch = "wasm32"))]
type ChainVerifier = tendermint_light_client_verifier::ProdVerifier;

// On-chain use CosmWasm's native cryptography gas schedule, not a crypto
// implementation interpreted inside the WASM guest. Keep the upstream vote
// tally, canonical sign bytes, set transitions and structural predicates.
#[cfg(target_arch = "wasm32")]
struct HostSignature;
#[cfg(target_arch = "wasm32")]
impl tendermint::crypto::signature::Verifier for HostSignature {
    fn verify(key: tendermint::PublicKey, message: &[u8], signature: &tendermint::Signature)
        -> Result<(), tendermint::crypto::signature::Error>
    {
        use cosmwasm_std::Api;
        use tendermint::crypto::signature::Error;
        let key = key.ed25519().ok_or(Error::UnsupportedKeyType)?;
        match cosmwasm_std::ExternalApi::new().ed25519_verify(message, signature.as_bytes(), key.as_bytes()) {
            Ok(true) => Ok(()),
            _ => Err(Error::VerificationFailed),
        }
    }
}
#[cfg(target_arch = "wasm32")]
type ChainVerifier = tendermint_light_client_verifier::PredicateVerifier<
    tendermint_light_client_verifier::predicates::ProdPredicates,
    tendermint_light_client_verifier::operations::ProvidedVotingPowerCalculator<HostSignature>,
    tendermint_light_client_verifier::operations::ProdCommitValidator,
>;

pub(crate) const TRUSTING_PERIOD: Duration = Duration::from_secs(14 * 24 * 60 * 60);
const MAX_VALIDATORS: usize = 150;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct HeaderProof {
    pub signed_header: SignedHeader,
    pub validators: Set,
    pub trusted_next_validators: Set,
}

fn bad(reason: &str) -> StdError { StdError::generic_err(reason) }

fn bounded_set(set: &Set) -> bool {
    let v = set.validators();
    !v.is_empty() && v.len() <= MAX_VALIDATORS &&
        v.iter().all(|x| x.pub_key.ed25519().is_some()
            && x.address == tendermint::account::Id::from(x.pub_key)
            && x.power.value() > 0)
        && v.iter().map(|x| x.address).collect::<std::collections::BTreeSet<_>>().len() == v.len()
}

fn host_time(env: &Env) -> StdResult<tendermint::Time> {
    tendermint::Time::from_unix_timestamp(
        env.block.time.seconds() as i64, (env.block.time.nanos() % 1_000_000_000) as u32,
    ).map_err(|_| bad("Invalid chain time"))
}

pub(crate) fn check_checkpoint(env: &Env, header: &Header, cutoff: u64) -> StdResult<()> {
    let now = host_time(env)?;
    let expires = (header.time + TRUSTING_PERIOD).map_err(|_| bad("Invalid checkpoint expiry"))?;
    if header.chain_id.as_str() != env.block.chain_id
        || header.height.value() >= env.block.height
        || header.time > now || now >= expires
        || seconds(header)? >= cutoff
        || header.next_validators_hash.as_bytes().len() != 32 {
        return Err(bad("Invalid initial trust checkpoint"));
    }
    Ok(())
}

pub(crate) fn verify_update(env: &Env, trusted: &Header, proof: &HeaderProof) -> StdResult<()> {
    let incoming = &proof.signed_header.header;
    let old = &proof.trusted_next_validators;
    let current = &proof.validators;
    if incoming.chain_id.as_str() != env.block.chain_id
        || incoming.height <= trusted.height || incoming.height.value() >= env.block.height
        || incoming.time > host_time(env)? || incoming.time <= trusted.time
        || !bounded_set(old) || !bounded_set(current)
        || proof.signed_header.commit.signatures.len() != current.validators().len()
        || incoming.next_validators_hash.as_bytes().len() != 32
        || old.hash() != trusted.next_validators_hash {
        return Err(bad("Invalid Terra proof or trust checkpoint"));
    }
    let options = Options {
        trust_threshold: tendermint::trust_threshold::TrustThresholdFraction::ONE_THIRD,
        trusting_period: TRUSTING_PERIOD,
        clock_drift: Duration::ZERO,
    };
    let verdict = ChainVerifier::default().verify_update_header(
        UntrustedBlockState { signed_header: &proof.signed_header, validators: current, next_validators: None },
        TrustedBlockState {
            chain_id: &trusted.chain_id, header_time: trusted.time, height: trusted.height,
            next_validators: old, next_validators_hash: trusted.next_validators_hash,
        },
        &options, host_time(env)?,
    );
    if !matches!(verdict, Verdict::Success) {
        return Err(bad("Terra light-client verification failed"));
    }
    Ok(())
}

pub(crate) fn seconds(h: &Header) -> StdResult<u64> {
    u64::try_from(h.time.unix_timestamp()).map_err(|_| bad("Negative block time"))
}

pub(crate) fn draw_anchor(
    env: &Env, cutoff: u64, scheduled_at: u64, predecessors: &[Header; 3], finalized: &Header,
) -> StdResult<SudoMsg> {
    let [prior, first, second] = predecessors;
    let mut prev = prior;
    if seconds(prior)? >= cutoff { return Err(bad("Predecessor is not before cutoff")); }
    for next in [first, second, finalized] {
        if prev.chain_id != next.chain_id || next.chain_id.as_str() != env.block.chain_id
            || prev.height.value().checked_add(1) != Some(next.height.value())
            || next.time <= prev.time || seconds(next)? < cutoff
            || next.last_block_id.map(|id| id.hash) != Some(prev.hash()) {
            return Err(bad("Invalid consecutive Terra draw headers"));
        }
        prev = next;
    }
    let from = |h: &Header| -> StdResult<AnchorBlock> {
        Ok(AnchorBlock { height: h.height.value(), time: seconds(h)?, hash: Binary::from(h.hash().as_bytes()) })
    };
    Ok(SudoMsg {
        scheduled_at, prior_height: prior.height.value(), prior_time: seconds(prior)?,
        blocks: [from(first)?, from(second)?, from(finalized)?],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmwasm_std::{testing::mock_env, Timestamp};

    #[derive(Deserialize)]
    struct Fixture { cutoff: u64, predecessors: [Header; 3], proof: HeaderProof }

    fn fixture() -> (Env, Fixture) {
        let f: Fixture = cosmwasm_std::from_json(include_bytes!("../testdata/phoenix1-sunday-2026-12-13.json")).unwrap();
        let mut env = mock_env();
        env.block.chain_id = "phoenix-1".into();
        env.block.height = f.proof.signed_header.header.height.value() + 10;
        env.block.time = Timestamp::from_seconds(f.cutoff + 60);
        (env, f)
    }

    #[test]
    fn verifies_real_phoenix1_sunday_and_locks_exact_three_hashes() {
        let (env, f) = fixture();
        check_checkpoint(&env, &f.predecessors[0], f.cutoff).unwrap();
        verify_update(&env, &f.predecessors[0], &f.proof).unwrap();
        let a = draw_anchor(&env, f.cutoff, f.cutoff + 7200, &f.predecessors, &f.proof.signed_header.header).unwrap();
        assert_eq!(a.prior_height, 24180483);
        assert_eq!(a.blocks.map(|b| b.height), [24180484, 24180485, 24180486]);
        assert_eq!(f.proof.signed_header.header.hash().to_string(),
                   "C1176F1F1EBCCF2F3BEE788ED6727F4383636213EAB357CEDFC33557A17B7341");
    }

    #[test]
    fn rejects_tampered_headers_votes_and_expired_checkpoint() {
        let (mut env, f) = fixture();
        let mut bad_headers = f.predecessors.clone();
        bad_headers.swap(1, 2);
        assert!(draw_anchor(&env,f.cutoff,f.cutoff+7200,&bad_headers,&f.proof.signed_header.header).is_err());
        let mut changed = f.proof.clone();
        changed.signed_header.header.time = tendermint::Time::from_unix_timestamp((f.cutoff+19) as i64,0).unwrap();
        assert!(verify_update(&env, &f.predecessors[0], &changed).is_err());
        let mut changed = f.proof.clone();
        changed.signed_header.commit.signatures.fill(tendermint::block::CommitSig::BlockIdFlagAbsent);
        assert!(verify_update(&env, &f.predecessors[0], &changed).is_err());
        env.block.time = Timestamp::from_seconds(f.cutoff + TRUSTING_PERIOD.as_secs());
        assert!(verify_update(&env, &f.predecessors[0], &f.proof).is_err());
    }
}
