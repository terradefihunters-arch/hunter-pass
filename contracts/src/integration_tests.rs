//! Transaction-level local chain simulation. The two Hunter Pass contracts
//! are real Rust entrypoints; Eris is a controlled mock hub with real CW20-base.
//! The historical Quicknet proof is injected as a test fixture ONLY after the
//! actual weekly StartDraw reserves the jackpot. No production override exists.
use super::*;
use crate::jackpot_vault as vault;
use cosmwasm_std::{coins, Addr, Api, Decimal, Storage, Timestamp, Validator};
use cw_multi_test::{AddressGenerator, AppBuilder, ContractWrapper, Executor, StakingInfo, WasmKeeper};
use cw_multi_test::error::AnyResult;
use cw20::{BalanceResponse, Cw20Coin, Cw20ExecuteMsg, Cw20QueryMsg, MinterResponse};
const FEE: &str = "terra1crqergz7hcqmtf7fltz07q73th9skzmdq3rs9y";
const DRAW: u64 = 1798999200;
const SIG: &str = "b75c69d0b72a5d906e854e808ba7e2accb1542ac355ae486d591aa9d43765482e26cd02df835d3546d23c4b13e0dfc92";

struct TestAddresses;
impl AddressGenerator for TestAddresses {
    fn contract_address(&self, _api: &dyn Api, _storage: &mut dyn Storage, code_id: u64, instance_id: u64) -> AnyResult<Addr> {
        Ok(Addr::unchecked(match code_id {
            1 => ERIS_MAINNET_TOKEN.to_string(),
            2 => ERIS_MAINNET_HUB.to_string(),
            _ => format!("contract{instance_id}"),
        }))
    }
}
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
enum HubMsg { Bond { receiver: Option<String> }, SetFailure { enabled: bool } }
const FAIL: Item<bool> = Item::new("mock_failure");
fn hub_init(deps: DepsMut, _: Env, _: MessageInfo, _: Empty) -> StdResult<Response> {
    FAIL.save(deps.storage, &false)?;
    Ok(Response::new())
}
fn hub_query(_: Deps, _: Env, _: ErisQuery) -> StdResult<Binary> {
    to_json_binary(&ErisConfigResponse { stake_token: ERIS_MAINNET_TOKEN.into() })
}
fn hub_exec(deps: DepsMut, _: Env, info: MessageInfo, msg: HubMsg) -> StdResult<Response> {
    match msg {
        HubMsg::SetFailure { enabled } => {
            if info.sender.as_str() != "admin" || !info.funds.is_empty() {
                return Err(StdError::generic_err("Fixture admin only"));
            }
            FAIL.save(deps.storage, &enabled)?;
            Ok(Response::new())
        }
        HubMsg::Bond { receiver } => {
            if FAIL.load(deps.storage)? { return Err(StdError::generic_err("Simulated Eris outage")); }
            if info.funds.len()!=1 || info.funds[0].denom!="uluna" {
                return Err(StdError::generic_err("Expected LUNA"));
            }
            let recipient=receiver.unwrap_or_else(||info.sender.to_string());
            let amount=info.funds[0].amount.multiply_ratio(4u128,5u128);
            Ok(Response::new().add_message(WasmMsg::Execute {
                contract_addr: ERIS_MAINNET_TOKEN.into(),
                msg: to_json_binary(&Cw20ExecuteMsg::Mint {recipient,amount})?,
                funds: vec![],
            }))
        }
    }
}
// Test-only wrapper selects a historical valid proof; all other messages
// execute the unmodified principal contract, including payout and replies.
fn fixture_execute(mut deps: DepsMut, env: Env, info: MessageInfo, msg: ExecuteMsg) -> StdResult<Response> {
    let is_start=matches!(&msg,ExecuteMsg::StartDraw {});
    let res=execute(deps.branch(),env,info,msg)?;
    if is_start {
        if let Some(mut pending)=PENDING_DRAW.may_load(deps.storage)? {
            pending.target_round=123;
            PENDING_DRAW.save(deps.storage,&pending)?;
        }
    }
    Ok(res)
}

#[test]
fn full_transaction_flow_with_atomic_rollback_and_real_cw20_transfers() {
    let admin=Addr::unchecked("admin");
    let alice=Addr::unchecked("alice");
    let bob=Addr::unchecked("bobby");
    let keeper=Addr::unchecked("keeper");
    let mut app=AppBuilder::new().with_wasm(WasmKeeper::new().with_address_generator(TestAddresses))
        .build(|router,api,storage|{
            let mut block=cosmwasm_std::testing::mock_env().block;
            block.time=Timestamp::from_seconds(DRAW-2*DAY_SECS);
            block.chain_id="hunter-pass-local".into();
            router.staking.setup(storage,StakingInfo{bonded_denom:"uluna".into(),unbonding_time:TERRA_UNBONDING_SECS,apr:Decimal::percent(15)}).unwrap();
            router.staking.add_validator(api,storage,&block,Validator{address:"validator".into(),commission:Decimal::zero(),max_commission:Decimal::one(),max_change_rate:Decimal::one()}).unwrap();
            for owner in [&admin,&alice,&bob,&keeper]{
                router.bank.init_balance(storage,owner,&coins(2_000_000_000,"uluna")).unwrap();
            }
        });
    app.update_block(|b|{b.chain_id="hunter-pass-local".into();b.time=Timestamp::from_seconds(DRAW-2*DAY_SECS);});
    let token_id=app.store_code(Box::new(ContractWrapper::new(cw20_base::contract::execute,cw20_base::contract::instantiate,cw20_base::contract::query)));
    let hub_id=app.store_code(Box::new(ContractWrapper::new(hub_exec,hub_init,hub_query)));
    let principal_id=app.store_code(Box::new(ContractWrapper::new(fixture_execute,instantiate,query).with_reply(reply).with_migrate(migrate)));
    let vault_id=app.store_code(Box::new(ContractWrapper::new(vault::execute,vault::instantiate,vault::query).with_migrate(vault::migrate)));
    let token=app.instantiate_contract(token_id,admin.clone(),&cw20_base::msg::InstantiateMsg{
        name:"Mock ampLUNA".into(),symbol:"ampLUNA".into(),decimals:6,
        initial_balances:vec![Cw20Coin{address:bob.to_string(),amount:Uint128::new(100_000_001)}],
        mint:Some(MinterResponse{minter:ERIS_MAINNET_HUB.into(),cap:None}),marketing:None,
    },&[],"mock eris token",None).unwrap();
    let hub=app.instantiate_contract(hub_id,admin.clone(),&Empty{},&[],"mock eris hub",None).unwrap();
    assert_eq!(token.as_str(),ERIS_MAINNET_TOKEN);
    assert_eq!(hub.as_str(),ERIS_MAINNET_HUB);
    let p=app.instantiate_contract(principal_id,admin.clone(),&InstantiateMsg {
        admin:None,validator:"validator".into(),denom:None,nft_name:None,nft_symbol:None,
        base_token_uri:None,entry_deposit_uluna:None,exit_return_uluna:None,extra_stake_secs:None,unbonding_secs:None,
    },&[],"principal",Some(admin.to_string())).unwrap();
    let v=app.instantiate_contract(vault_id,admin.clone(),&vault::InstantiateMsg{
        principal_contract:p.to_string(),amp_luna_token:token.to_string(),protocol_fee_recipient:FEE.into(),
    },&[],"jackpot",Some(admin.to_string())).unwrap();
    assert!(app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::BindJackpotVault{vault:v.to_string()},&[]).is_err());
    app.execute_contract(admin.clone(),p.clone(),&ExecuteMsg::BindJackpotVault{vault:v.to_string()},&[]).unwrap();
    let sig=Binary::from(hex::decode(SIG).unwrap());
    let numbers=sample_six(verify_quicknet(123,&sig).unwrap()).unwrap();
    let other=if numbers==[1,2,3,4,5,6]{[1,2,3,4,5,7]}else{[1,2,3,4,5,6]};
    for (owner,nums) in [(&alice,numbers),(&bob,numbers),(&alice,numbers),(&bob,other)] {
        app.execute_contract(owner.clone(),p.clone(),&ExecuteMsg::MintPass{numbers:nums},&coins(DEFAULT_ENTRY_DEPOSIT_ULUNA,"uluna")).unwrap();
    }
    app.execute_contract(bob.clone(),p.clone(),&ExecuteMsg::DonateAndStake{},&coins(50_000_000,"uluna")).unwrap();
    app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::BurnPass{token_id:3},&[]).unwrap();
    assert!(app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::ClaimRedemption{token_id:3},&[]).is_err());
    app.execute_contract(bob.clone(),token.clone(),&Cw20ExecuteMsg::Send{
        contract:v.to_string(),amount:Uint128::new(100_000_001),msg:to_json_binary(&vault::ReceiveHook::DonateJackpot{}).unwrap()
    },&[]).unwrap();
    let vault_data=|app:&cw_multi_test::App| -> vault::JackpotBalanceResponse {
        app.wrap().query_wasm_smart(v.clone(),&vault::QueryMsg::JackpotBalance{}).unwrap()
    };
    let balance=|app:&cw_multi_test::App,addr:&Addr| -> Uint128 {
        app.wrap().query_wasm_smart::<BalanceResponse>(token.clone(),&Cw20QueryMsg::Balance{address:addr.to_string()}).unwrap().balance
    };
    let reward=|app:&cw_multi_test::App| -> Uint128 {app.wrap().query_wasm_smart(p.clone(),&QueryMsg::GetRewardReserve{}).unwrap()};
    assert_eq!(vault_data(&app).available_amp_luna,Uint128::new(100_000_001));
    assert_eq!(balance(&app,&Addr::unchecked(FEE)),Uint128::zero());
    app.update_block(|b|{b.time=b.time.plus_seconds(DAY_SECS);b.height+=1;});
    app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::HarvestRewards{},&[]).unwrap();
    let earned=reward(&app);assert!(!earned.is_zero());
    let native=app.wrap().query_balance(p.clone(),"uluna").unwrap().amount;
    app.execute_contract(admin.clone(),hub.clone(),&HubMsg::SetFailure{enabled:true},&[]).unwrap();
    assert!(app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::ConvertRewards{},&[]).is_err());
    assert_eq!(reward(&app),earned);
    assert_eq!(app.wrap().query_balance(p.clone(),"uluna").unwrap().amount,native);
    assert_eq!(vault_data(&app).available_amp_luna,Uint128::new(100_000_001));
    app.execute_contract(admin.clone(),hub,&HubMsg::SetFailure{enabled:false},&[]).unwrap();
    app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::ConvertRewards{},&[]).unwrap();
    let gross=earned.multiply_ratio(4u128,5u128);
    let fee=Uint128::new(gross.u128()/10);
    let pot=Uint128::new(100_000_001)+gross-fee;
    assert_eq!(reward(&app),Uint128::zero());
    assert_eq!(vault_data(&app).available_amp_luna,pot);
    assert_eq!(balance(&app,&Addr::unchecked(FEE)),fee);
    assert_eq!(balance(&app,&p),Uint128::zero());
    app.update_block(|b|{b.time=Timestamp::from_seconds(DRAW);b.height+=1;});
    app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::StartDraw{},&[]).unwrap();
    assert_eq!(vault_data(&app).reserved_amp_luna,pot);
    assert!(app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::ResolveDraw{signature:Binary::from(vec![0u8;48])},&[]).is_err());
    assert_eq!(vault_data(&app).reserved_amp_luna,pot);
    app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::ResolveDraw{signature:sig},&[]).unwrap();
    assert!(app.execute_contract(keeper.clone(),v.clone(),&vault::ExecuteMsg::PayBatch{week:1,winners:vec![vault::WinnerPayment{token_id:1,recipient:keeper.to_string()}]},&[]).is_err());
    app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::ProcessPayouts{},&[]).unwrap();
    let share=Uint128::new(pot.u128()/2);
    assert_eq!(balance(&app,&alice),share);
    assert_eq!(balance(&app,&bob),share);
    assert_eq!(vault_data(&app).available_amp_luna,pot-share-share);
    assert_eq!(vault_data(&app).reserved_amp_luna,Uint128::zero());
    assert!(app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::ProcessPayouts{},&[]).is_err());
    let counts:NftCountsResponse=app.wrap().query_wasm_smart(p.clone(),&QueryMsg::GetNftCounts{}).unwrap();
    assert_eq!(counts.active,3);
    app.update_block(|b|{b.time=b.time.plus_seconds(2*DAY_SECS+1);b.height+=1;});
    app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::ProcessDueUnstakes{limit:None},&[]).unwrap();
    let cfg:Config=app.wrap().query_wasm_smart(p.clone(),&QueryMsg::GetConfig{}).unwrap();
    assert_eq!(cfg.total_staked_uluna,Uint128::new(360_000_000));
    assert_eq!(cfg.pending_claim_uluna,Uint128::new(90_000_000));
    app.update_block(|b|{b.time=b.time.plus_seconds(TERRA_UNBONDING_SECS+1);b.height+=1;});
    let alice_before=app.wrap().query_balance(alice.clone(),"uluna").unwrap().amount;
    assert!(app.execute_contract(bob.clone(),p.clone(),&ExecuteMsg::ClaimRedemption{token_id:3},&[]).is_err());
    app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::ClaimRedemption{token_id:3},&[]).unwrap();
    assert_eq!(app.wrap().query_balance(alice.clone(),"uluna").unwrap().amount,alice_before+Uint128::new(90_000_000));
    assert!(app.execute_contract(alice,p.clone(),&ExecuteMsg::ClaimRedemption{token_id:3},&[]).is_err());
    assert_eq!(vault_data(&app).available_amp_luna,pot-share-share);
    let cfg:Config=app.wrap().query_wasm_smart(p,&QueryMsg::GetConfig{}).unwrap();
    assert_eq!(cfg.pending_claim_uluna,Uint128::zero());
    println!("Integrated transaction flow: mint, stake donation, fee-free CW20 donation, harvest, failed/successful Bond, BLS proof, real CW20 payouts, unbond, claim and replay rejection passed");
}
