use std::{collections::BTreeMap, str::FromStr};

use edr_block_api::{GenesisBlockFactory, GenesisBlockOptions};
use edr_block_header::BlockConfig;
use edr_blockchain_api::{BlockchainMetadata as _, StateAtBlock as _};
use edr_blockchain_local::LocalBlockchain;
use edr_chain_l1::{L1ChainSpec, L1_BASE_FEE_PARAMS};
use edr_chain_spec::{ChainSpec, ProtocolHardforkChainSpec};
use edr_chain_spec_evm::{
    config::EvmConfig,
    result::{ExecutionResult, Output},
};
use edr_chain_spec_provider::ProviderChainSpec as _;
use edr_chain_spec_receipt::ReceiptChainSpec;
use edr_coverage::CoverageHitCollector;
use edr_evm::{dry_run, dry_run_with_inspector, ExecutionResultAndStateWithMetadata};
use edr_primitives::{bytes, Address, Bytes, HashMap, HashSet, B256, U256};
use edr_signer::public_key_to_address;
use edr_state_api::{AccountModifierFn, DynState, StateDiff};
use edr_test_utils::secret_key::secret_key_from_str;
use edr_transaction::TxKind;
use revm_context::BlockEnv;

const CHAIN_ID: u64 = 31337;

const INCREMENT_DEPLOYMENT_BYTECODE: &str =
    include_str!("../../../../data/deployment_bytecode/Increment.bin");

type LocalBlockchainForChainSpec<ChainSpecT> = LocalBlockchain<
    <ChainSpecT as ReceiptChainSpec>::Receipt,
    <ChainSpecT as ProtocolHardforkChainSpec>::ProtocolHardfork,
    <ChainSpecT as GenesisBlockFactory>::LocalBlock,
    <ChainSpecT as ChainSpec>::SignedTransaction,
>;

fn deploy_contract(
    blockchain: &LocalBlockchainForChainSpec<L1ChainSpec>,
    state: &mut dyn DynState,
    bytecode: Bytes,
) -> anyhow::Result<Address> {
    let secret_key = secret_key_from_str(edr_defaults::SECRET_KEYS[0])?;
    let caller = public_key_to_address(secret_key.public_key());

    let nonce = state.basic(caller)?.map_or(0, |info| info.nonce);
    let request = edr_chain_l1::request::Eip1559 {
        chain_id: CHAIN_ID,
        nonce,
        max_priority_fee_per_gas: 1_000,
        max_fee_per_gas: 1_000,
        gas_limit: 1_000_000,
        kind: TxKind::Create,
        value: U256::ZERO,
        input: bytecode,
        access_list: Vec::new(),
    };

    let signed = request.sign(&secret_key)?;

    let evm_config = EvmConfig::with_chain_id(blockchain.chain_id());
    let block_env = BlockEnv {
        number: U256::from(1),
        ..BlockEnv::default()
    };

    let ExecutionResultAndStateWithMetadata {
        result,
        state: state_diff,
        ..
    } = dry_run::<L1ChainSpec, _, _, _>(
        blockchain,
        &*state,
        evm_config.to_cfg_env(blockchain.hardfork()),
        signed.into(),
        block_env,
        &HashMap::default(),
    )?;
    state.commit(state_diff);

    let address = if let ExecutionResult::Success {
        output: Output::Create(_, Some(address)),
        ..
    } = result
    {
        address
    } else {
        panic!("Expected a contract creation, but got: {result:?}");
    };

    Ok(address)
}

fn call_inc_by(
    blockchain: &LocalBlockchainForChainSpec<L1ChainSpec>,
    state: &dyn DynState,
    deployed_address: Address,
    increment: U256,
) -> anyhow::Result<HashSet<Bytes>> {
    // > cast sig 'incBy(uint)'
    const SELECTOR: &str = "0x70119d06";

    // > cast calldata 'function incBy(uint)' 1
    // 0x70119d060000000000000000000000000000000000000000000000000000000000000001
    let encoded = format!("{SELECTOR}{increment:0>64x}");

    let secret_key = secret_key_from_str(edr_defaults::SECRET_KEYS[0])?;
    let caller = public_key_to_address(secret_key.public_key());

    let nonce = state.basic(caller)?.map_or(0, |info| info.nonce);
    let request = edr_chain_l1::request::Eip1559 {
        chain_id: CHAIN_ID,
        nonce,
        max_priority_fee_per_gas: 1_000,
        max_fee_per_gas: 1_000,
        gas_limit: 1_000_000,
        kind: TxKind::Call(deployed_address),
        value: U256::ZERO,
        input: Bytes::from_str(&encoded).expect("Failed to parse hex"),
        access_list: Vec::new(),
    };

    let signed = request.sign(&secret_key)?;

    let evm_config = EvmConfig::with_chain_id(blockchain.chain_id());
    let block_env = BlockEnv {
        number: U256::from(1),
        ..BlockEnv::default()
    };

    let mut coverage_collector = CoverageHitCollector::default();
    let result = dry_run_with_inspector::<L1ChainSpec, _, _, _, _>(
        blockchain,
        state,
        evm_config.to_cfg_env(blockchain.hardfork()),
        signed.into(),
        block_env,
        &HashMap::default(),
        &mut coverage_collector,
    )?;

    assert!(
        !result.result.is_halt(),
        "Expected success or revert, but got: {:?}",
        result.result
    );

    Ok(coverage_collector.into_hits())
}

#[test]
fn record_hits() -> anyhow::Result<()> {
    let block_config = BlockConfig {
        base_fee_params: L1_BASE_FEE_PARAMS.clone(),
        default_difficulty_fn: L1ChainSpec::default_block_difficulty,
        hardfork: edr_chain_l1::Hardfork::Cancun,
        scheduled_blob_params: None,
    };

    let genesis_diff = StateDiff::default();
    let genesis_block = L1ChainSpec::genesis_block(
        genesis_diff.clone(),
        &block_config,
        GenesisBlockOptions {
            mix_hash: Some(B256::random()),
            ..GenesisBlockOptions::default()
        },
    )?;

    let blockchain = LocalBlockchainForChainSpec::<L1ChainSpec>::new(
        genesis_block,
        genesis_diff,
        CHAIN_ID,
        block_config.hardfork,
    )?;

    let secret_key = secret_key_from_str(edr_defaults::SECRET_KEYS[0])?;
    let caller = public_key_to_address(secret_key.public_key());

    let mut state = blockchain.state_at_block_number(0, &BTreeMap::new())?;
    state.modify_account(
        caller,
        AccountModifierFn::new(Box::new(|balance, _nonce, _code| {
            *balance = U256::from(100_000_000_000_000u128);
        })),
    )?;

    let increment = deploy_contract(
        &blockchain,
        &mut state,
        Bytes::from_str(INCREMENT_DEPLOYMENT_BYTECODE).expect("Invalid bytecode"),
    )
    .expect("Failed to deploy");

    // Trigger a revert after we've collected the first hit
    let hits = call_inc_by(&blockchain, &state, increment, U256::ZERO)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(
        hits,
        [bytes!(
            "0x0000000000000000000000000000000000000000000000000000000000000001"
        )]
        .into_iter()
        .collect()
    );

    // Successfully execute the `incBy` function, resulting in two hits.
    let hits = call_inc_by(&blockchain, &state, increment, U256::from(1))?;
    assert_eq!(hits.len(), 2);
    assert_eq!(
        hits,
        [
            bytes!("0x0000000000000000000000000000000000000000000000000000000000000001"),
            bytes!("0x0000000000000000000000000000000000000000000000000000000000000002")
        ]
        .into_iter()
        .collect()
    );

    Ok(())
}
