//! Experimental Pietrzak-style repeated squaring VDF, not audited.
//! The public RSA-2048 challenge modulus is an experimental fixture.
//! It does NOT fix entropy bias or guarantee a delay against fast hardware.
//! No production use before a cryptographic review and Terra gas measurements.
use cosmwasm_std::{Binary, StdError, StdResult};
use num_bigint::BigUint;
use sha2::{Digest, Sha256};

// Long-delay candidate: ~73 minutes evaluation on one measured native CPU.
// This is a benchmark-based candidate, NOT a guaranteed security delay.
pub const LONG_STEPS: u64 = 1u64 << 32;
pub const TEST_STEPS: u64 = 1u64 << 16;
// Short computation only in the Rust unit-test binary; compiled WASM always
// uses LONG_STEPS, and never accepts the short fixture proof.
#[cfg(not(test))]
pub const STEPS: u64 = LONG_STEPS;
#[cfg(test)]
pub const STEPS: u64 = TEST_STEPS;
pub const PROOF_LEN: usize = STEPS.trailing_zeros() as usize;
const WIDTH: usize = 256;
const MODULUS: &str = "25195908475657893494027183240048398571429282126204032027777137836043662020707595556264018525880784406918290641249515082189298559149176184502808489120072844992687392807287776735971418347270261896375014971824691165077613379859095700097330459748808428401797429100642458691817195118746121515172654632282216869987549182422433637259085141865462043576798423387184774447920739934236584823824281198163815010674810451660377306056201619676256133844143603833904414952634432190114657544454178424020924616515723350778707749817125772467962926386356373289912154831438167899885040445364023527381951378636564391212010397122822120720357";
fn err() -> StdError { StdError::generic_err("Invalid experimental VDF proof") }
fn modulus() -> BigUint { BigUint::parse_bytes(MODULUS.as_bytes(), 10).expect("fixed modulus") }
pub fn hash(data: &[u8]) -> [u8; 32] { Sha256::digest(data).into() }
fn enc(x: &BigUint) -> [u8; WIDTH] {
    let b = x.to_bytes_be();
    let mut out = [0u8; WIDTH];
    out[WIDTH-b.len()..].copy_from_slice(&b);
    out
}
fn unit(x: &BigUint, n: &BigUint) -> bool {
    if x <= &BigUint::from(1u8) || x >= n { return false; }
    let (mut a, mut b) = (n.clone(), x.clone());
    while b != BigUint::from(0u8) { let r = &a % &b; a = b; b = r; }
    a == BigUint::from(1u8)
}
fn decode(b: &Binary, n: &BigUint) -> StdResult<BigUint> {
    if b.len() != WIDTH { return Err(err()); }
    let x = BigUint::from_bytes_be(b.as_slice());
    if !unit(&x, n) { return Err(err()); }
    Ok(x)
}
fn base(seed: &[u8], n: &BigUint) -> StdResult<BigUint> {
    if seed.len() != 32 { return Err(err()); }
    let h = BigUint::from_bytes_be(seed);
    let x = (&h * &h) % n;
    if !unit(&x, n) { return Err(err()); }
    Ok(x)
}
fn challenge(x: &BigUint, y: &BigUint, v: &BigUint, t: u64, n: &BigUint) -> BigUint {
    let mut h = Sha256::new();
    h.update(b"HunterPass/VDF/research/v1");
    h.update(enc(n)); h.update(t.to_be_bytes());
    h.update(enc(x)); h.update(enc(y)); h.update(enc(v));
    BigUint::from_bytes_be(&h.finalize()[..16])
}
pub fn verify(seed: &[u8], output: &Binary, proof: &[Binary]) -> StdResult<[u8; 32]> {
    verify_at_steps(seed, output, proof, STEPS)
}
fn verify_at_steps(seed: &[u8], output: &Binary, proof: &[Binary], steps: u64) -> StdResult<[u8; 32]> {
    if (steps != LONG_STEPS && steps != TEST_STEPS) || proof.len() != steps.trailing_zeros() as usize { return Err(err()); }
    let n = modulus();
    let mut x = base(seed, &n)?;
    let mut y = decode(output, &n)?;
    let mut t = steps;
    for part in proof {
        let v = decode(part, &n)?;
        let r = challenge(&x, &y, &v, t, &n);
        x = (x.modpow(&r, &n) * &v) % &n;
        y = (v.modpow(&r, &n) * &y) % &n;
        t /= 2;
    }
    if t != 1 || (&x * &x) % &n != y { return Err(err()); }
    // A separate domain prevents confusing a VDF transcript with a draw seed.
    let mut out = b"HunterPass/experimental-vdf/output/v1".to_vec();
    out.extend_from_slice(seed); out.extend_from_slice(output.as_slice());
    Ok(hash(&out))
}

#[cfg(test)]
pub fn prove(seed: &[u8]) -> (Binary, Vec<Binary>) {
    fn square(mut x: BigUint, t: u64, n: &BigUint) -> BigUint {
        for _ in 0..t { x = (&x * &x) % n; }
        x
    }
    let n = modulus();
    let mut x = base(seed, &n).unwrap();
    let mut y = square(x.clone(), STEPS, &n);
    let output = Binary::from(enc(&y).to_vec());
    let mut t = STEPS;
    let mut proof = vec![];
    while t > 1 {
        let v = square(x.clone(), t/2, &n);
        proof.push(Binary::from(enc(&v).to_vec()));
        let r = challenge(&x, &y, &v, t, &n);
        x = (x.modpow(&r, &n) * &v) % &n;
        y = (v.modpow(&r, &n) * &y) % &n;
        t /= 2;
    }
    (output, proof)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_parameter_rejects_short_proof() {
        assert_eq!(LONG_STEPS, 4_294_967_296);
        assert_eq!(LONG_STEPS.trailing_zeros(), 32);
        let seed = hash(b"Hunter Pass synthetic test week 1");
        let (output, proof) = prove(&seed);
        assert_eq!(proof.len(), 16);
        assert!(verify_at_steps(&seed, &output, &proof, LONG_STEPS).is_err());
    }
    #[test]
    fn proof_roundtrip_and_tampering() {
        let seed = hash(b"Hunter Pass synthetic test week 1");
        let (output, proof) = prove(&seed);
        assert!(verify(&seed, &output, &proof).is_ok());
        assert!(verify(&hash(b"other week"), &output, &proof).is_err());
        assert!(verify(&seed, &output, &proof[..15]).is_err());
        assert!(verify(&seed, &Binary::from(vec![0; WIDTH]), &proof).is_err());
        let mut bad = proof.clone();
        let mut bytes = bad[0].to_vec(); bytes[WIDTH-1] ^= 1;
        bad[0] = Binary::from(bytes);
        assert!(verify(&seed, &output, &bad).is_err());
    }
}
