//! Transaction-level local chain simulation of the single Hunter Pass contract.
//! Eris is a controlled mock hub with real CW20-base.
//! Uses a genuine one-participant commit/reveal challenge and short test VDF.
use super::*;
use cosmwasm_std::{coins, Addr, Api, Decimal, Storage, Timestamp, Validator};
use cw_multi_test::{AddressGenerator, AppBuilder, ContractWrapper, Executor, StakingInfo, WasmKeeper};
use cw_multi_test::error::AnyResult;
use cw20::{BalanceResponse, Cw20Coin, Cw20ExecuteMsg, Cw20QueryMsg, MinterResponse};
const FEE: &str = "terra1crqergz7hcqmtf7fltz07q73th9skzmdq3rs9y";
const DRAW: u64 = 1798999200;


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
// Exercise immutable deployment verification and the actual draw logic.
fn fixture_execute(deps: DepsMut, env: Env, info: MessageInfo, msg: ExecuteMsg) -> StdResult<Response> {
    require_no_migration_admin(deps.as_ref(), &env)?;
    execute(deps,env,info,msg)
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
                router.bank.init_balance(storage,owner,coins(2_000_000_000,"uluna")).unwrap();
            }
        });
    app.update_block(|b|{b.chain_id="hunter-pass-local".into();b.time=Timestamp::from_seconds(DRAW-2*DAY_SECS);});
    let token_id=app.store_code(Box::new(ContractWrapper::new(cw20_base::contract::execute,cw20_base::contract::instantiate,cw20_base::contract::query)));
    let hub_id=app.store_code(Box::new(ContractWrapper::new(hub_exec,hub_init,hub_query)));
    let principal_id=app.store_code(Box::new(ContractWrapper::new(fixture_execute,instantiate,query).with_reply(reply).with_migrate(migrate)));
    let token=app.instantiate_contract(token_id,admin.clone(),&cw20_base::msg::InstantiateMsg{
        name:"Mock ampLUNA".into(),symbol:"ampLUNA".into(),decimals:6,
        initial_balances:vec![Cw20Coin{address:bob.to_string(),amount:Uint128::new(100_000_001)}],
        mint:Some(MinterResponse{minter:ERIS_MAINNET_HUB.into(),cap:None}),marketing:None,
    },&[],"mock eris token",None).unwrap();
    let hub=app.instantiate_contract(hub_id,admin.clone(),&Empty{},&[],"mock eris hub",None).unwrap();
    assert_eq!(token.as_str(),ERIS_MAINNET_TOKEN);
    assert_eq!(hub.as_str(),ERIS_MAINNET_HUB);
    let p=app.instantiate_contract(principal_id,admin.clone(),&InstantiateMsg {
        admin:None,validator:"validator".into(),validators:None,denom:None,nft_name:None,nft_symbol:None,
        base_token_uri:None,entry_deposit_uluna:None,exit_return_uluna:None,extra_stake_secs:None,unbonding_secs:None,
    },&[],"principal",None).unwrap();
    assert!(app.wrap().query_wasm_contract_info(p.clone()).unwrap().admin.is_none());
    let migration = MigrateMsg {new_entry_deposit_uluna:None,new_exit_return_uluna:None,
        new_extra_stake_secs:None,new_unbonding_secs:None,new_validator:None,new_next_draw_at:None};
    assert!(app.migrate_contract(admin.clone(),p.clone(),&migration,principal_id).is_err());
    let secret=Binary::from(vec![77u8;64]);
    let env=Env{block:app.block_info(),transaction:None,contract:cosmwasm_std::ContractInfo{address:p.clone()}};
    let commitment=Binary::from(entropy_digest(b"HunterPass/commit/v1",&env,1,alice.as_str(),secret.as_slice()).to_vec());
    let acc=entropy_digest(b"HunterPass/contribution/v1",&env,1,alice.as_str(),secret.as_slice());
    let seed=pool_seed(&env,&EntropyPool{week:1,committed:1,revealed:1,accumulator:acc});
    app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::CommitEntropy{commitment},&[]).unwrap();
    let (output,proof)=vdf::prove(&seed);
    let numbers=sample_six(vdf::verify(&seed,&output,&proof).unwrap()).unwrap();
    let other=if numbers==[1,2,3,4,5,6]{[1,2,3,4,5,7]}else{[1,2,3,4,5,6]};
    for (owner,nums) in [(&alice,numbers),(&bob,numbers),(&alice,numbers),(&bob,other)] {
        app.execute_contract(owner.clone(),p.clone(),&ExecuteMsg::MintPass{numbers:nums},&coins(DEFAULT_ENTRY_DEPOSIT_ULUNA,"uluna")).unwrap();
    }
    app.execute_contract(bob.clone(),p.clone(),&ExecuteMsg::DonateAndStake{},&coins(50_000_000,"uluna")).unwrap();
    app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::BurnPass{token_id:3},&[]).unwrap();
    assert!(app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::ClaimRedemption{token_id:3},&[]).is_err());
    app.execute_contract(bob.clone(),token.clone(),&Cw20ExecuteMsg::Send{
        contract:p.to_string(),amount:Uint128::new(100_000_001),msg:to_json_binary(&ReceiveHook::DonateJackpot{}).unwrap()
    },&[]).unwrap();
    let vault_data=|app:&cw_multi_test::App| -> JackpotBalanceResponse {
        app.wrap().query_wasm_smart(p.clone(),&QueryMsg::JackpotBalance{}).unwrap()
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
    let retained=Uint128::new(earned.u128()/10).min(Uint128::new(DRAW_BOUNTY_ULUNA));
    let spent=earned-retained;
    let gross=spent.multiply_ratio(4u128,5u128);
    let fee=gross.multiply_ratio(Uint128::new(earned.u128()/10)-retained,spent);
    let bounty=|app:&cw_multi_test::App| -> Uint128 {app.wrap().query_wasm_smart(p.clone(),&QueryMsg::GetDrawBounty{}).unwrap()};
    assert_eq!(bounty(&app),retained);
    let pot=Uint128::new(100_000_001)+gross-fee;
    assert_eq!(reward(&app),Uint128::zero());
    assert_eq!(vault_data(&app).available_amp_luna,pot);
    assert_eq!(balance(&app,&Addr::unchecked(FEE)),fee);
    assert_eq!(balance(&app,&p),pot);
    app.update_block(|b|{b.time=Timestamp::from_seconds(DRAW-MINT_CLOSE_BEFORE_SECS);b.height+=1;});
    assert!(app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::StartDraw{},&[]).is_err());
    app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::RevealEntropy{secret},&[]).unwrap();
    app.update_block(|b|{b.time=Timestamp::from_seconds(DRAW-MINT_CLOSE_BEFORE_SECS+REVEAL_WINDOW_SECS);b.height+=1;});
    app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::StartDraw{},&[]).unwrap();
    assert_eq!(vault_data(&app).reserved_amp_luna,pot);
    let challenge:Option<VdfChallenge>=app.wrap().query_wasm_smart(p.clone(),&QueryMsg::GetVdfChallenge{}).unwrap();
    let challenge=challenge.unwrap();
    assert_eq!(challenge.seed.as_slice(),&seed);
    assert_eq!(challenge.revealed,1);
    assert!(app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::ResolveDraw{output:Binary::from(vec![0u8;256]),proof:proof.clone()},&[]).is_err());
    assert_eq!(vault_data(&app).reserved_amp_luna,pot);
    assert_eq!(bounty(&app),retained);
    let keeper_before=app.wrap().query_balance(keeper.clone(),"uluna").unwrap().amount;
    let resolve=ExecuteMsg::ResolveDraw{output,proof};
    app.execute_contract(keeper.clone(),p.clone(),&resolve,&[]).unwrap();
    assert_eq!(app.wrap().query_balance(keeper.clone(),"uluna").unwrap().amount,keeper_before+retained);
    assert_eq!(bounty(&app),Uint128::zero());
    assert!(app.execute_contract(keeper.clone(),p.clone(),&resolve,&[]).is_err());
    assert!(app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::SyncDonations{},&[]).is_err());
    app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::ProcessPayouts{},&[]).unwrap();
    let share=Uint128::new(pot.u128()/2);
    assert_eq!(balance(&app,&alice),share);
    assert_eq!(balance(&app,&bob),share);
    assert_eq!(vault_data(&app).available_amp_luna,pot-share-share);
    assert_eq!(vault_data(&app).reserved_amp_luna,Uint128::zero());
    assert!(app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::ProcessPayouts{},&[]).is_err());
    let counts:NftCountsResponse=app.wrap().query_wasm_smart(p.clone(),&QueryMsg::GetNftCounts{}).unwrap();
    assert_eq!(counts.active,3);
    app.update_block(|b|{b.time=Timestamp::from_seconds(DRAW+2*DAY_SECS+21);b.height+=1;});
    app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::ProcessDueUnstakes{limit:None},&[]).unwrap();
    let cfg:Config=app.wrap().query_wasm_smart(p.clone(),&QueryMsg::GetConfig{}).unwrap();
    assert_eq!(cfg.total_staked_uluna,Uint128::new(360_000_000));
    assert_eq!(cfg.pending_claim_uluna,Uint128::new(90_000_000));
    let liquid_before=app.wrap().query_balance(p.clone(),"uluna").unwrap().amount;
    app.update_block(|b|{b.time=b.time.plus_seconds(TERRA_UNBONDING_SECS+1);b.height+=1;});
    // cw-multi-test 0.20.1 processes staking queue against the OLD block
    // before updating time. An additional block actually releases principal.
    assert!(app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::ClaimRedemption{token_id:3},&[]).is_err());
    app.update_block(|b|{b.height+=1;});
    assert_eq!(app.wrap().query_balance(p.clone(),"uluna").unwrap().amount,liquid_before+Uint128::new(90_000_000));
    let alice_before=app.wrap().query_balance(alice.clone(),"uluna").unwrap().amount;
    assert!(app.execute_contract(bob.clone(),p.clone(),&ExecuteMsg::ClaimRedemption{token_id:3},&[]).is_err());
    app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::ClaimRedemption{token_id:3},&[]).unwrap();
    assert_eq!(app.wrap().query_balance(alice.clone(),"uluna").unwrap().amount,alice_before+Uint128::new(90_000_000));
    assert!(app.execute_contract(alice,p.clone(),&ExecuteMsg::ClaimRedemption{token_id:3},&[]).is_err());
    assert_eq!(vault_data(&app).available_amp_luna,pot-share-share);
    let cfg:Config=app.wrap().query_wasm_smart(p.clone(),&QueryMsg::GetConfig{}).unwrap();
    assert_eq!(cfg.pending_claim_uluna,Uint128::zero());
    assert_eq!(balance(&app,&p),pot-share-share);
    assert!(app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::Receive(cw20::Cw20ReceiveMsg {sender:keeper.to_string(),amount:Uint128::new(1),msg:to_json_binary(&ReceiveHook::DonateJackpot{}).unwrap()}),&[]).is_err());
    println!("Integrated transaction flow: mint, stake donation, fee-free CW20 donation, harvest, failed/successful Bond, VDF proof, real CW20 payouts, unbond, claim and replay rejection passed");
}


// Tests real staking module redelegation, pending exits on both sides of the
// move, owner protection and immutable chain admin. No Eris mock is needed.
#[test]
fn validator_only_manager_moves_bonded_pool_without_touching_exits_or_wallets() {
    let admin=Addr::unchecked("admin");
    let alice=Addr::unchecked("alice");
    let keeper=Addr::unchecked("keeper");
    let start=DRAW-6*DAY_SECS;
    let mut app=AppBuilder::new().build(|router,api,storage|{
        let mut block=cosmwasm_std::testing::mock_env().block;
        block.time=Timestamp::from_seconds(start);
        block.chain_id="hunter-pass-local".into();
        router.staking.setup(storage,StakingInfo{bonded_denom:"uluna".into(),unbonding_time:TERRA_UNBONDING_SECS,apr:Decimal::percent(15)}).unwrap();
        for address in ["validator","validatornext","validatorthird"] {
            router.staking.add_validator(api,storage,&block,Validator{address:address.into(),commission:Decimal::zero(),max_commission:Decimal::one(),max_change_rate:Decimal::one()}).unwrap();
        }
        for owner in [&admin,&alice,&keeper]{
            router.bank.init_balance(storage,owner,coins(2_000_000_000,"uluna")).unwrap();
        }
    });
    app.update_block(|b|{b.chain_id="hunter-pass-local".into();b.time=Timestamp::from_seconds(start);});
    let code=app.store_code(Box::new(ContractWrapper::new(fixture_execute,instantiate,query).with_reply(reply).with_migrate(migrate)));
    let p=app.instantiate_contract(code,admin.clone(),&InstantiateMsg {
        admin:Some(admin.to_string()),validator:"validator".into(),validators:None,denom:None,nft_name:None,nft_symbol:None,
        base_token_uri:None,entry_deposit_uluna:None,exit_return_uluna:None,extra_stake_secs:None,unbonding_secs:None,
    },&[],"immutable",None).unwrap();
    assert!(app.wrap().query_wasm_contract_info(p.clone()).unwrap().admin.is_none());
    let config=|app:&cw_multi_test::App| -> Config {app.wrap().query_wasm_smart(p.clone(),&QueryMsg::GetConfig{}).unwrap()};
    let redemption=|app:&cw_multi_test::App,id:u64| -> RedemptionEntry {
        app.wrap().query_wasm_smart::<RedemptionResponse>(p.clone(),&QueryMsg::GetRedemption{token_id:id}).unwrap().entry.unwrap()
    };
    let staked=|app:&cw_multi_test::App,validator:&str| -> Uint128 {
        app.wrap().query_delegation(p.clone(),validator).unwrap().map(|d|d.amount.amount).unwrap_or_default()
    };
    for _ in 0..3 {
        app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::MintPass{numbers:[1,2,3,4,5,6]},&coins(100_000_000,"uluna")).unwrap();
    }
    app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::BurnPass{token_id:1},&[]).unwrap();
    app.update_block(|b|{b.time=b.time.plus_seconds(4*DAY_SECS+1);b.height+=1;});
    app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::ProcessDueUnstakes{limit:None},&[]).unwrap();
    let old_exit=redemption(&app,1);
    assert!(old_exit.unstaked_triggered);
    assert_eq!(old_exit.validator,"validator");
    app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::BurnPass{token_id:2},&[]).unwrap();
    let before=config(&app);
    let admin_before=app.wrap().query_balance(admin.clone(),"uluna").unwrap().amount;
    let alice_before=app.wrap().query_balance(alice.clone(),"uluna").unwrap().amount;
    let move_msg=ExecuteMsg::UpdateValidator{new_validator:"validatornext".into()};
    assert!(app.execute_contract(keeper.clone(),p.clone(),&move_msg,&[]).is_err());
    assert!(app.execute_contract(admin.clone(),p.clone(),&move_msg,&coins(1,"uluna")).is_err());
    assert!(app.execute_contract(admin.clone(),p.clone(),&ExecuteMsg::UpdateValidator{new_validator:"unknownvalidator".into()},&[]).is_err());
    assert!(app.execute_contract(admin.clone(),p.clone(),&ExecuteMsg::UpdateValidator{new_validator:"validator".into()},&[]).is_err());
    assert_eq!(config(&app),before);
    assert_eq!(staked(&app,"validator"),Uint128::new(210_000_000));
    app.execute_contract(admin.clone(),p.clone(),&move_msg,&[]).unwrap();
    let mut expected=before;expected.validator="validatornext".into();expected.validators=vec!["validatornext".into()];
    assert_eq!(config(&app),expected);
    assert_eq!(staked(&app,"validator"),Uint128::zero());
    assert_eq!(staked(&app,"validatornext"),Uint128::new(210_000_000));
    assert_eq!(app.wrap().query_balance(admin.clone(),"uluna").unwrap().amount,admin_before);
    assert_eq!(app.wrap().query_balance(alice.clone(),"uluna").unwrap().amount,alice_before);
    assert_eq!(redemption(&app,1),old_exit);
    assert_eq!(redemption(&app,2).validator,"validatornext");
    let reserve:Uint128=app.wrap().query_wasm_smart(p.clone(),&QueryMsg::GetRewardReserve{}).unwrap();
    assert!(!reserve.is_zero());
    assert!(app.execute_contract(admin.clone(),p.clone(),&ExecuteMsg::UpdateValidator{new_validator:"validatorthird".into()},&[]).is_err());
    assert_eq!(config(&app),expected);
    // The last active NFT was minted before the validator change.
    app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::BurnPass{token_id:3},&[]).unwrap();
    assert_eq!(redemption(&app,3).validator,"validatornext");
    app.update_block(|b|{b.time=b.time.plus_seconds(4*DAY_SECS+1);b.height+=1;});
    app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::ProcessDueUnstakes{limit:None},&[]).unwrap();
    assert_eq!(staked(&app,"validatornext"),Uint128::new(30_000_000));
    assert_eq!(config(&app).pending_claim_uluna,Uint128::new(270_000_000));
    assert_eq!(redemption(&app,2).validator,"validatornext");
    assert_eq!(redemption(&app,3).validator,"validatornext");
    app.update_block(|b|{b.time=b.time.plus_seconds(TERRA_UNBONDING_SECS+1);b.height+=1;});
    app.update_block(|b|{b.height+=1;});
    for id in 1..=3 {
        app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::ClaimRedemption{token_id:id},&[]).unwrap();
    }
    assert_eq!(app.wrap().query_balance(alice.clone(),"uluna").unwrap().amount,alice_before+Uint128::new(270_000_000));
    assert_eq!(config(&app).pending_claim_uluna,Uint128::zero());
    assert_eq!(config(&app).permanent_pool_uluna,Uint128::new(30_000_000));
    assert_eq!(app.wrap().query_balance(admin,"uluna").unwrap().amount,admin_before);
}

#[test]
fn three_validator_pool_split_harvest_exit_and_replace_slot() {
    let admin=Addr::unchecked("admin");
    let alice=Addr::unchecked("alice");
    let keeper=Addr::unchecked("keeper");
    let start=DRAW-6*DAY_SECS;
    let mut app=AppBuilder::new().build(|router,api,storage|{
        let mut block=cosmwasm_std::testing::mock_env().block;
        block.time=Timestamp::from_seconds(start);
        block.chain_id="hunter-pass-local".into();
        router.staking.setup(storage,StakingInfo{bonded_denom:"uluna".into(),unbonding_time:TERRA_UNBONDING_SECS,apr:Decimal::percent(15)}).unwrap();
        for address in ["validator","validatornext","validatorthird","validatorfourth"] {
            router.staking.add_validator(api,storage,&block,Validator{address:address.into(),commission:Decimal::zero(),max_commission:Decimal::one(),max_change_rate:Decimal::one()}).unwrap();
        }
        for owner in [&admin,&alice,&keeper] { router.bank.init_balance(storage,owner,coins(2_000_000_000,"uluna")).unwrap(); }
    });
    app.update_block(|b|{b.chain_id="hunter-pass-local".into();b.time=Timestamp::from_seconds(start);});
    let code=app.store_code(Box::new(ContractWrapper::new(fixture_execute,instantiate,query).with_reply(reply).with_migrate(migrate)));
    let msg=InstantiateMsg{admin:Some(admin.to_string()),validator:"validator".into(),validators:Some(["validator".into(),"validatornext".into(),"validatorthird".into()]),denom:None,nft_name:None,nft_symbol:None,base_token_uri:None,entry_deposit_uluna:None,exit_return_uluna:None,extra_stake_secs:None,unbonding_secs:None};
    let mut invalid=msg.clone();invalid.validators=Some(["validator".into(),"validator".into(),"validatorthird".into()]);
    assert!(app.instantiate_contract(code,admin.clone(),&invalid,&[],"duplicate",None).is_err());
    let p=app.instantiate_contract(code,admin.clone(),&msg,&[],"three-pool",None).unwrap();
    let staked=|app:&cw_multi_test::App,v:&str|app.wrap().query_delegation(p.clone(),v).unwrap().map(|d|d.amount.amount).unwrap_or_default();
    let cfg=|app:&cw_multi_test::App| -> Config {app.wrap().query_wasm_smart(p.clone(),&QueryMsg::GetConfig{}).unwrap()};
    for _ in 0..3 {app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::MintPass{numbers:[1,2,3,4,5,6]},&coins(100_000_000,"uluna")).unwrap();}
    for v in ["validator","validatornext","validatorthird"] {assert_eq!(staked(&app,v),Uint128::new(100_000_000));}
    app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::BurnPass{token_id:1},&[]).unwrap();
    app.update_block(|b|{b.time=b.time.plus_seconds(4*DAY_SECS+1);b.height+=1;});
    app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::HarvestRewards{},&[]).unwrap();
    let reward:Uint128=app.wrap().query_wasm_smart(p.clone(),&QueryMsg::GetRewardReserve{}).unwrap();
    assert!(!reward.is_zero());
    app.execute_contract(keeper.clone(),p.clone(),&ExecuteMsg::ProcessDueUnstakes{limit:None},&[]).unwrap();
    for v in ["validator","validatornext","validatorthird"] {assert_eq!(staked(&app,v),Uint128::new(70_000_000));}
    assert_eq!(cfg(&app).pending_claim_uluna,Uint128::new(90_000_000));
    let change=ExecuteMsg::UpdateValidatorSlot{slot:1,new_validator:"validatorfourth".into()};
    assert!(app.execute_contract(keeper.clone(),p.clone(),&change,&[]).is_err());
    assert!(app.execute_contract(admin.clone(),p.clone(),&ExecuteMsg::UpdateValidatorSlot{slot:1,new_validator:"validator".into()},&[]).is_err());
    assert!(app.execute_contract(admin.clone(),p.clone(),&ExecuteMsg::UpdateValidator{new_validator:"validatorfourth".into()},&[]).is_err());
    let admin_before=app.wrap().query_balance(admin.clone(),"uluna").unwrap().amount;
    app.execute_contract(admin.clone(),p.clone(),&change,&[]).unwrap();
    assert_eq!(staked(&app,"validatornext"),Uint128::zero());
    for v in ["validator","validatorfourth","validatorthird"] {assert_eq!(staked(&app,v),Uint128::new(70_000_000));}
    assert_eq!(cfg(&app).validators,vec!["validator".to_string(),"validatorfourth".to_string(),"validatorthird".to_string()]);
    assert!(app.execute_contract(admin.clone(),p.clone(),&ExecuteMsg::UpdateValidatorSlot{slot:0,new_validator:"validatornext".into()},&[]).is_err());
    assert_eq!(app.wrap().query_balance(admin,"uluna").unwrap().amount,admin_before);
    app.update_block(|b|{b.time=b.time.plus_seconds(TERRA_UNBONDING_SECS+1);b.height+=1;});
    app.update_block(|b|{b.height+=1;});
    let before=app.wrap().query_balance(alice.clone(),"uluna").unwrap().amount;
    app.execute_contract(alice.clone(),p.clone(),&ExecuteMsg::ClaimRedemption{token_id:1},&[]).unwrap();
    assert_eq!(app.wrap().query_balance(alice,"uluna").unwrap().amount,before+Uint128::new(90_000_000));
    assert_eq!(cfg(&app).pending_claim_uluna,Uint128::zero());
}
