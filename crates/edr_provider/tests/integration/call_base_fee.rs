#![cfg(feature = "test-utils")]

//! `eth_call`, `eth_estimateGas` and `debug_traceCall` run with a base fee of
//! zero.

use edr_chain_l1::{
    rpc::{block::L1RpcBlock, call::L1CallRequest},
    L1ChainSpec,
};
use edr_eth::BlockSpec;
use edr_primitives::{address, Address, Bytes, B256, U256};
use edr_provider::{
    test_utils::{deploy_contract, get_latest_block},
    MethodInvocation, Provider, ProviderRequest,
};
use edr_test_utils::bytecode::{opcode::BASEFEE, BytecodeBuilder};

use crate::common::provider::new_provider;

const SENDER: Address = address!("0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266");

/// Init bytecode for a contract that returns the block's base fee as a 32-byte
/// word.
fn base_fee_contract() -> Bytes {
    let mut contract = BytecodeBuilder::default();
    contract.opcode(BASEFEE).return_top_word();
    contract.deployable()
}

fn latest_block_base_fee(provider: &Provider<L1ChainSpec>) -> u128 {
    let block: L1RpcBlock<B256> = serde_json::from_value(get_latest_block(provider))
        .expect("latest block should deserialize");

    block
        .base_fee_per_gas
        .expect("post-London block should have a base fee")
}

/// Requirement: `call-base-fee.zero`
#[tokio::test(flavor = "multi_thread")]
async fn eth_call_uses_zero_base_fee() -> anyhow::Result<()> {
    let provider = new_provider(edr_chain_l1::Hardfork::Osaka)?;
    let contract_address = deploy_contract(&provider, SENDER, base_fee_contract())?;
    assert_ne!(latest_block_base_fee(&provider), 0);

    let response =
        provider.handle_request(ProviderRequest::with_single(MethodInvocation::Call(
            L1CallRequest {
                from: Some(SENDER),
                to: Some(contract_address),
                ..L1CallRequest::default()
            },
            None,
            None,
        )))?;

    let output: Bytes = response.deserialize_result()?;
    assert_eq!(U256::from_be_slice(&output), U256::ZERO);

    Ok(())
}

/// Requirement: `call-base-fee.zero`
#[tokio::test(flavor = "multi_thread")]
async fn debug_trace_call_uses_zero_base_fee() -> anyhow::Result<()> {
    let provider = new_provider(edr_chain_l1::Hardfork::Osaka)?;
    let contract_address = deploy_contract(&provider, SENDER, base_fee_contract())?;
    assert_ne!(latest_block_base_fee(&provider), 0);

    let response = provider.handle_request(ProviderRequest::with_single(
        MethodInvocation::DebugTraceCall(
            L1CallRequest {
                from: Some(SENDER),
                to: Some(contract_address),
                ..L1CallRequest::default()
            },
            None,
            None,
        ),
    ))?;

    let trace: serde_json::Value = response.deserialize_result()?;
    let output: Bytes = serde_json::from_value(trace["returnValue"].clone())?;
    assert_eq!(U256::from_be_slice(&output), U256::ZERO);

    Ok(())
}

/// A zero gas price only passes the base fee check if the base fee is zero.
///
/// Requirement: `call-base-fee.zero`
#[tokio::test(flavor = "multi_thread")]
async fn estimate_gas_uses_zero_base_fee() -> anyhow::Result<()> {
    let provider = new_provider(edr_chain_l1::Hardfork::Osaka)?;
    let contract_address = deploy_contract(&provider, SENDER, base_fee_contract())?;
    assert_ne!(latest_block_base_fee(&provider), 0);

    provider.handle_request(ProviderRequest::with_single(MethodInvocation::EstimateGas(
        L1CallRequest {
            from: Some(SENDER),
            to: Some(contract_address),
            gas_price: Some(0),
            ..L1CallRequest::default()
        },
        Some(BlockSpec::latest()),
    )))?;

    Ok(())
}
