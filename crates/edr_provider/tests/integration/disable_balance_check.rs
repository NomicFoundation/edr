//! `eth_call`, `eth_estimateGas` and `debug_traceCall` don't check the
//! sender's balance, as in Hardhat Network, so that any address can be
//! simulated, funded or not.

#![cfg(feature = "test-utils")]

use std::sync::Arc;

use edr_chain_l1::{rpc::call::L1CallRequest, L1ChainSpec};
use edr_defaults::SECRET_KEYS;
use edr_primitives::{address, bytes, Address, U256};
use edr_provider::{
    test_utils::create_test_config, time::CurrentTime, MethodInvocation, NoopLogger, Provider,
    ProviderRequest,
};
use edr_signer::public_key_to_address;
use edr_solidity::contract_decoder::ContractDecoder;
use edr_test_utils::secret_key::secret_key_to_address;
use parking_lot::RwLock;
use tokio::runtime;

use crate::common::provider::new_provider_with_config;

#[tokio::test(flavor = "multi_thread")]
async fn estimate_gas() -> anyhow::Result<()> {
    let mut config = create_test_config();

    let from = {
        let secret_key = config
            .owned_accounts
            .first_mut()
            .expect("should have an account");

        let address = public_key_to_address(secret_key.public_key());

        let account = config
            .genesis_state
            .get_mut(&address)
            .expect("Account should be present in genesis state");

        // Lower the balance to zero. This should not trigger an `OutOfFunds` error in
        // REVM when estimating gas.
        account.balance = Some(U256::from(0u64));

        address
    };

    let logger = Box::new(NoopLogger::<L1ChainSpec>::default());
    let subscriber = Box::new(|_event| {});
    let provider = Provider::new(
        runtime::Handle::current(),
        logger,
        subscriber,
        config,
        Arc::new(RwLock::<ContractDecoder>::default()),
        CurrentTime,
    )?;

    let _response =
        provider.handle_request(ProviderRequest::with_single(MethodInvocation::EstimateGas(
            L1CallRequest {
                from: Some(from),
                to: Some(address!("0xdf951d2061b12922bfbf22cb17b17f3b39183570")),
                data: Some(bytes!("0x3e6fec0490f79bf6eb2c4f870365e785982e1f101e93b906")),
                ..L1CallRequest::default()
            },
            None,
        )))?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn estimate_gas_with_value() -> anyhow::Result<()> {
    let value = U256::from(0xau64);

    let mut config = create_test_config();

    let from = {
        let secret_key = config
            .owned_accounts
            .first_mut()
            .expect("should have an account");

        let address = public_key_to_address(secret_key.public_key());

        let account = config
            .genesis_state
            .get_mut(&address)
            .expect("Account should be present in genesis state");

        // Lower the balance to zero. This should not trigger an `OutOfFunds` error in
        // REVM when estimating gas.
        account.balance = Some(U256::from(0u64));

        address
    };

    let logger = Box::new(NoopLogger::<L1ChainSpec>::default());
    let subscriber = Box::new(|_event| {});
    let provider = Provider::new(
        runtime::Handle::current(),
        logger,
        subscriber,
        config,
        Arc::new(RwLock::<ContractDecoder>::default()),
        CurrentTime,
    )?;

    let _response =
        provider.handle_request(ProviderRequest::with_single(MethodInvocation::EstimateGas(
            L1CallRequest {
                from: Some(from),
                to: Some(address!("0xdf951d2061b12922bfbf22cb17b17f3b39183570")),
                value: Some(value),
                data: Some(bytes!("0x3e6fec0490f79bf6eb2c4f870365e785982e1f101e93b906")),
                ..L1CallRequest::default()
            },
            None,
        )))?;

    Ok(())
}

/// Returns a provider whose first owned account has a zero balance, and that
/// account.
fn provider_with_unfunded_sender() -> anyhow::Result<(Provider<L1ChainSpec>, Address)> {
    let from = secret_key_to_address(SECRET_KEYS[0])?;
    let provider = new_provider_with_config(|config| {
        config
            .genesis_state
            .get_mut(&from)
            .expect("Account should be present in genesis state")
            .balance = Some(U256::ZERO);
    })?;

    Ok((provider, from))
}

/// A call that transfers more value than the sender holds.
fn value_transfer_request(from: Address) -> L1CallRequest {
    L1CallRequest {
        from: Some(from),
        to: Some(address!("0xdf951d2061b12922bfbf22cb17b17f3b39183570")),
        value: Some(U256::from(0xau64)),
        ..L1CallRequest::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn call_with_value_without_funds_should_succeed() -> anyhow::Result<()> {
    let (provider, from) = provider_with_unfunded_sender()?;

    provider.handle_request(ProviderRequest::with_single(MethodInvocation::Call(
        value_transfer_request(from),
        None,
        None,
    )))?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn debug_trace_call_with_value_without_funds_should_succeed() -> anyhow::Result<()> {
    let (provider, from) = provider_with_unfunded_sender()?;

    provider.handle_request(ProviderRequest::with_single(
        MethodInvocation::DebugTraceCall(value_transfer_request(from), None, None),
    ))?;

    Ok(())
}
