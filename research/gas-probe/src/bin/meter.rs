//! Measures raw CosmWasm VM gas, NOT full Terra SDK transaction gas.
use cosmwasm_std::{Binary, to_json_vec, from_json};
use cosmwasm_vm::{call_query, testing::{mock_env,mock_instance_with_gas_limit}};
use hunter_pass_gas_probe::Query;
use sha2::{Digest,Sha512};
fn main() {
    let path=std::env::args().nth(1).expect("pass optimized probe WASM path");
    let wasm=std::fs::read(path).unwrap();
    for steps in [0u32,1,10,100,1000,10000] {
        let mut vm=mock_instance_with_gas_limit(&wasm,100_000_000_000_000);
        let seed=[7u8;64];
        let msg=to_json_vec(&Query{seed:Binary::from(seed.to_vec()),steps}).unwrap();
        let before=vm.get_gas_left();
        let output=call_query(&mut vm,&mock_env(),&msg).unwrap().unwrap();
        let used=before-vm.get_gas_left();
        let actual:Binary=from_json(output).unwrap();
        let mut expected=seed;
        for _ in 0..steps {expected=Sha512::digest(expected).into();}
        assert_eq!(actual.as_slice(),&expected);
        println!("steps={steps} wasm_vm_gas={used} verified=true");
    }
    println!("No STARK verifier measured; VM gas is not a live Terra fee.");
}
