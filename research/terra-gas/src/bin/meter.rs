use cosmwasm_std::{from_json, to_json_vec, Timestamp};
use cosmwasm_vm::{call_query_raw, testing::{mock_env,mock_instance_with_gas_limit}};
use hunter_pass_terra_gas::{Probe,SudoMsg};
fn main() {
    let path=std::env::args().nth(1).expect("probe WASM path");
    let wasm=std::fs::read(path).unwrap();
    let data=include_bytes!("../../../../contracts/testdata/phoenix1-sunday-2026-12-13.json");
    let sample:Probe=from_json(data).unwrap();
    let env = {
        let mut json=serde_json::to_value(mock_env()).unwrap();
        json["block"]["chain_id"]=serde_json::json!("phoenix-1");
        json["block"]["height"]=serde_json::json!(24180496);
        json["block"]["time"]=serde_json::json!(Timestamp::from_seconds(sample.cutoff+60).nanos().to_string());
        serde_json::to_vec(&json).unwrap()
    };
    let mut vm=mock_instance_with_gas_limit(&wasm,10_000_000_000_000);
    let before=vm.get_gas_left();
    let out=call_query_raw(&mut vm,&env,&to_json_vec(&sample).unwrap()).unwrap();
    let used=before-vm.get_gas_left();
    let outer:cosmwasm_std::ContractResult<cosmwasm_std::Binary>=from_json(out).unwrap();
    let a:SudoMsg=from_json(outer.unwrap()).unwrap();
    assert_eq!(a.blocks.map(|b| b.height),[24180484,24180485,24180486]);
    let mut malformed=sample;
    malformed.predecessors.swap(1,2);
    let out=call_query_raw(&mut vm,&env,&to_json_vec(&malformed).unwrap()).unwrap();
    let outer:cosmwasm_std::ContractResult<cosmwasm_std::Binary>=from_json(out).unwrap();
    assert!(matches!(outer,cosmwasm_std::ContractResult::Err(_)));
    println!("signed real header, exact three blocks, raw_vm_gas={used}; reordered headers rejected");
    println!("This excludes transaction overhead, checkpoint storage, VDF settlement and live Phoenix-1 parameters.");
}
