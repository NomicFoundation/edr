//! Validation that several RPC methods apply to a transaction before running
//! it.
#![cfg(feature = "test-utils")]

use edr_chain_l1::{
    request::Legacy,
    rpc::{call::L1CallRequest, TransactionRequest},
    L1ChainSpec, L1SignedTransaction,
};
use edr_chain_spec::EvmSpecId;
use edr_primitives::{address, Address, Bytes, U256};
use edr_protocol::transaction::{intrinsic_gas, IntrinsicGasError};
use edr_provider::{
    MethodInvocation, ProviderError, ProviderErrorForChainSpec, ProviderRequest,
    ResponseWithCallTraces, TransactionCreationError,
};
use edr_transaction::TxKind;

use crate::common::provider::new_provider;

const SENDER: Address = address!("0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266");
const RECIPIENT: Address = address!("0x70997970C51812dc3A010C7d01b50e0d17dc79C8");

type RequestResult = Result<ResponseWithCallTraces, ProviderErrorForChainSpec<L1ChainSpec>>;

/// Intrinsic gas of a zero-value call from `from` to `to` carrying `input`.
fn call_intrinsic_gas(from: Address, to: Address, input: Bytes, spec_id: EvmSpecId) -> u64 {
    // Intrinsic gas ignores the nonce, gas price and gas limit.
    let transaction: L1SignedTransaction = Legacy {
        nonce: 0,
        gas_price: 0,
        gas_limit: 0,
        kind: TxKind::Call(to),
        value: U256::ZERO,
        input,
    }
    .fake_sign(from)
    .into();

    intrinsic_gas(&transaction, spec_id)
}

mod calldata_floor {
    use super::*;

    /// Nonzero bytes cost more under the EIP-7623 floor than in the standard
    /// intrinsic gas, so the floor exceeds the intrinsic gas.
    fn nonzero_calldata() -> Bytes {
        Bytes::from(vec![0xff; 100])
    }

    /// Sends a call carrying [`nonzero_calldata`] with a gas limit of exactly
    /// its intrinsic gas.
    fn send_with_only_the_intrinsic_gas(hardfork: edr_chain_l1::Hardfork) -> RequestResult {
        let provider = new_provider(hardfork).expect("provider should be created");
        let gas = call_intrinsic_gas(SENDER, RECIPIENT, nonzero_calldata(), hardfork.into());

        provider.handle_request(ProviderRequest::with_single(
            MethodInvocation::SendTransaction(TransactionRequest {
                from: SENDER,
                to: Some(RECIPIENT),
                data: Some(nonzero_calldata()),
                gas: Some(gas),
                ..TransactionRequest::default()
            }),
        ))
    }

    /// Requirement: `request-validation.calldata-floor`
    #[tokio::test(flavor = "multi_thread")]
    async fn rejects_a_gas_limit_below_the_floor_from_prague() -> anyhow::Result<()> {
        let result = send_with_only_the_intrinsic_gas(edr_chain_l1::Hardfork::Prague);
        assert!(
            matches!(
                result,
                Err(ProviderError::TransactionCreationError(
                    TransactionCreationError::IntrinsicGas(
                        IntrinsicGasError::GasFloorTooHigh { .. }
                    )
                ))
            ),
            "a gas limit below the calldata floor should be rejected: {result:?}"
        );

        // Before Prague there is no floor: the intrinsic gas suffices.
        send_with_only_the_intrinsic_gas(edr_chain_l1::Hardfork::Cancun)?;

        Ok(())
    }
}

mod contract_creation_without_data {
    use super::*;

    /// Requirement: `request-validation.contract-creation-without-data`
    #[tokio::test(flavor = "multi_thread")]
    async fn is_rejected_by_call_requests() -> anyhow::Result<()> {
        let provider = new_provider(edr_chain_l1::Hardfork::default())?;
        let request = L1CallRequest {
            from: Some(SENDER),
            ..L1CallRequest::default()
        };

        for invocation in [
            MethodInvocation::Call(request.clone(), None, None),
            MethodInvocation::EstimateGas(request.clone(), None),
            MethodInvocation::DebugTraceCall(request.clone(), None, None),
        ] {
            let method = invocation.method_name();
            let result = provider.handle_request(ProviderRequest::with_single(invocation));

            assert!(
                matches!(
                    result,
                    Err(ProviderError::TransactionCreationError(
                        TransactionCreationError::ContractMissingData
                    ))
                ),
                "{method} should reject a contract creation without data: {result:?}"
            );
        }

        Ok(())
    }
}

#[cfg(feature = "test-remote")]
mod remote_block_hardfork {
    use edr_eth::BlockSpec;
    use edr_signer::public_key_to_address;

    use super::*;
    use crate::common::provider::{
        mainnet_fork_config, new_provider_from_config, OSAKA_MAINNET_BLOCK_NUMBER,
    };

    /// A call at a remote Osaka block on an Amsterdam provider is validated
    /// against Osaka's intrinsic gas, not Amsterdam's lower one.
    ///
    /// Requirement: `request-validation.intrinsic-gas`
    #[tokio::test(flavor = "multi_thread")]
    async fn call_requests_validate_against_the_remote_block_hardfork() -> anyhow::Result<()> {
        let mut config = mainnet_fork_config(OSAKA_MAINNET_BLOCK_NUMBER);
        config.hardfork = edr_chain_l1::Hardfork::Amsterdam;
        let from = public_key_to_address(
            config
                .owned_accounts
                .first()
                .expect("config should have an account")
                .public_key(),
        );
        let provider = new_provider_from_config(config)?;

        let to = Address::repeat_byte(0xee);
        let amsterdam_intrinsic_gas =
            call_intrinsic_gas(from, to, Bytes::new(), EvmSpecId::AMSTERDAM);
        let osaka_intrinsic_gas = call_intrinsic_gas(from, to, Bytes::new(), EvmSpecId::OSAKA);
        assert!(amsterdam_intrinsic_gas < osaka_intrinsic_gas);

        let request = L1CallRequest {
            from: Some(from),
            to: Some(to),
            gas: Some(amsterdam_intrinsic_gas),
            ..L1CallRequest::default()
        };

        let osaka_block = Some(BlockSpec::Number(OSAKA_MAINNET_BLOCK_NUMBER));
        for invocation in [
            MethodInvocation::Call(request.clone(), osaka_block.clone(), None),
            MethodInvocation::EstimateGas(request.clone(), osaka_block.clone()),
            MethodInvocation::DebugTraceCall(request.clone(), osaka_block.clone(), None),
        ] {
            let method = invocation.method_name();
            let result = provider.handle_request(ProviderRequest::with_single(invocation));

            assert!(
                matches!(
                    result,
                    Err(ProviderError::TransactionCreationError(
                        TransactionCreationError::IntrinsicGas(IntrinsicGasError::InsufficientGas {
                            initial_gas_cost,
                            ..
                        })
                    )) if initial_gas_cost == osaka_intrinsic_gas
                ),
                "{method} at the Osaka block should require Osaka's intrinsic gas: {result:?}"
            );
        }

        // At `pending`, the provider's Amsterdam hardfork applies.
        provider.handle_request(ProviderRequest::with_single(MethodInvocation::Call(
            request,
            Some(BlockSpec::pending()),
            None,
        )))?;

        Ok(())
    }
}
