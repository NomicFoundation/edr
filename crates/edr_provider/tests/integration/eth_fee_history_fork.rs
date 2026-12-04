#![cfg(all(feature = "test-remote", feature = "test-utils"))]

use std::sync::Arc;

use edr_chain_l1::{rpc::block::L1RpcBlock, L1ChainSpec};
use edr_eth::{fee_history::FeeHistoryResult, BlockSpec, PreEip1898BlockSpec};
use edr_primitives::{HashMap, B256, U256};
use edr_provider::{
    config::ForkConfig,
    test_utils::{create_test_config_with, MinimalProviderConfig},
    time::CurrentTime,
    MethodInvocation, NoopLogger, Provider, ProviderRequest,
};
use edr_solidity::contract_decoder::ContractDecoder;
use edr_test_utils::env::json_rpc_url_provider;
use parking_lot::RwLock;
use tokio::runtime;

const FORK_BLOCK_NUMBER: u64 = 22_559_592;

fn new_forked_provider() -> anyhow::Result<Provider<L1ChainSpec>> {
    let config = create_test_config_with(MinimalProviderConfig::fork_empty(ForkConfig {
        block_number: Some(FORK_BLOCK_NUMBER),
        cache_dir: edr_defaults::CACHE_DIR.into(),
        chain_overrides: HashMap::default(),
        http_headers: None,
        url: json_rpc_url_provider::ethereum_mainnet(),
    }));

    let provider = Provider::new(
        runtime::Handle::current(),
        Box::new(NoopLogger::<L1ChainSpec>::default()),
        Box::new(|_event| {}),
        config,
        Arc::new(RwLock::<ContractDecoder>::default()),
        CurrentTime,
    )?;

    Ok(provider)
}

fn fee_history(
    provider: &Provider<L1ChainSpec>,
    block_count: u64,
    newest_block: BlockSpec,
) -> anyhow::Result<FeeHistoryResult> {
    let response = provider.handle_request(ProviderRequest::with_single(
        MethodInvocation::FeeHistory(U256::from(block_count), newest_block, Vec::new()),
    ))?;

    Ok(serde_json::from_str(response.result.get())?)
}

fn base_fee_of_block(provider: &Provider<L1ChainSpec>, block_number: u64) -> anyhow::Result<u128> {
    let response = provider.handle_request(ProviderRequest::with_single(
        MethodInvocation::GetBlockByNumber(PreEip1898BlockSpec::Number(block_number), false),
    ))?;
    let block: L1RpcBlock<B256> = serde_json::from_str(response.result.get())?;

    block
        .base_fee_per_gas
        .ok_or_else(|| anyhow::anyhow!("block {block_number} should have a base fee"))
}

/// Requirement: `eth_feeHistory.forked-range-covers-requested-blocks`
#[tokio::test(flavor = "multi_thread")]
async fn fee_history_of_fork_block() -> anyhow::Result<()> {
    let provider = new_forked_provider()?;

    let result = fee_history(&provider, 1, BlockSpec::latest())?;

    assert_eq!(result.oldest_block, FORK_BLOCK_NUMBER);
    assert_eq!(result.gas_used_ratio.len(), 1);
    assert_eq!(result.base_fee_per_gas.len(), 2);
    assert_eq!(
        result.base_fee_per_gas[0],
        base_fee_of_block(&provider, FORK_BLOCK_NUMBER)?
    );

    Ok(())
}

/// Requirement: `eth_feeHistory.forked-range-covers-requested-blocks`
#[tokio::test(flavor = "multi_thread")]
async fn fee_history_of_blocks_before_fork_block() -> anyhow::Result<()> {
    let provider = new_forked_provider()?;

    let newest_block = FORK_BLOCK_NUMBER - 10;
    let result = fee_history(&provider, 3, BlockSpec::Number(newest_block))?;

    assert_eq!(result.oldest_block, newest_block - 2);
    assert_eq!(result.gas_used_ratio.len(), 3);
    let expected_base_fees = (newest_block - 2..=newest_block + 1)
        .map(|block_number| base_fee_of_block(&provider, block_number))
        .collect::<anyhow::Result<Vec<_>>>()?;
    assert_eq!(result.base_fee_per_gas, expected_base_fees);

    Ok(())
}

/// Requirement: `eth_feeHistory.forked-range-covers-requested-blocks`
#[tokio::test(flavor = "multi_thread")]
async fn fee_history_of_remote_and_local_blocks() -> anyhow::Result<()> {
    let provider = new_forked_provider()?;

    provider.handle_request(ProviderRequest::with_single(MethodInvocation::EvmMine(
        None,
    )))?;
    provider.handle_request(ProviderRequest::with_single(MethodInvocation::EvmMine(
        None,
    )))?;

    // Two remote blocks and two local blocks
    let result = fee_history(&provider, 4, BlockSpec::latest())?;

    assert_eq!(result.oldest_block, FORK_BLOCK_NUMBER - 1);
    assert_eq!(result.gas_used_ratio.len(), 4);
    assert_eq!(result.base_fee_per_gas.len(), 5);
    let expected_base_fees = (FORK_BLOCK_NUMBER - 1..=FORK_BLOCK_NUMBER + 2)
        .map(|block_number| base_fee_of_block(&provider, block_number))
        .collect::<anyhow::Result<Vec<_>>>()?;
    assert_eq!(result.base_fee_per_gas[..4], expected_base_fees[..]);

    Ok(())
}
