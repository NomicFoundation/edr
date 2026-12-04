use edr_chain_spec::{EvmSpecId, TransactionValidation};
use edr_eth::BlockSpec;
use edr_primitives::Bytes;
use edr_rpc_eth::StateOverrideOptions;
use edr_runtime::overrides::StateOverrides;
use edr_signer::FakeSign as _;
use edr_solidity::recorded_trace_arena::RecordedTraceArena;

use crate::{
    data::ProviderData,
    error::ProviderErrorForChainSpec,
    requests::validation::validate_transaction,
    spec::{CallContext, FromRpcType, MaybeSender as _, SyncProviderSpec},
    time::TimeSinceEpoch,
    ProviderError,
};

pub fn handle_call_request<
    ChainSpecT: SyncProviderSpec<
        TimerT,
        SignedTransaction: Clone + Default + TransactionValidation<ValidationError: PartialEq>,
    >,
    TimerT: Clone + TimeSinceEpoch,
>(
    data: &mut ProviderData<ChainSpecT, TimerT>,
    request: ChainSpecT::RpcCallRequest,
    block_spec: Option<BlockSpec>,
    state_overrides: Option<StateOverrideOptions>,
) -> Result<(Bytes, Option<RecordedTraceArena>), ProviderErrorForChainSpec<ChainSpecT>> {
    let block_spec = resolve_block_spec_for_call_request(block_spec);

    let state_overrides =
        state_overrides.map_or(Ok(StateOverrides::default()), StateOverrides::try_from)?;

    let transaction = resolve_call_request(data, request, &block_spec, &state_overrides)?;
    let result = data.run_call(transaction, &block_spec, &state_overrides)?;

    let output = result.execution_result.into_output().unwrap_or_default();
    Ok((output, result.execution_trace))
}

pub(crate) fn resolve_block_spec_for_call_request(block_spec: Option<BlockSpec>) -> BlockSpec {
    block_spec.unwrap_or_else(BlockSpec::latest)
}

pub(crate) fn resolve_call_request<
    ChainSpecT: SyncProviderSpec<
        TimerT,
        SignedTransaction: Default + TransactionValidation<ValidationError: PartialEq>,
    >,
    TimerT: Clone + TimeSinceEpoch,
>(
    data: &mut ProviderData<ChainSpecT, TimerT>,
    request: ChainSpecT::RpcCallRequest,
    block_spec: &BlockSpec,
    state_overrides: &StateOverrides,
) -> Result<ChainSpecT::SignedTransaction, ProviderErrorForChainSpec<ChainSpecT>> {
    let sender = request
        .maybe_sender()
        .copied()
        .unwrap_or_else(|| data.default_caller());

    let context = CallContext {
        data,
        block_spec,
        state_overrides,
        default_gas_price_fn: |_data| Ok(0),
        max_fees_fn: |_data, _block_spec, max_fee_per_gas, max_priority_fee_per_gas| {
            let max_fee_per_gas = max_fee_per_gas.or(max_priority_fee_per_gas).unwrap_or(0);

            let max_priority_fee_per_gas = max_priority_fee_per_gas.unwrap_or(0);

            Ok((max_fee_per_gas, max_priority_fee_per_gas))
        },
    };

    let request = ChainSpecT::TransactionRequest::from_rpc_type(request, context)?;
    let transaction = request.fake_sign(sender);

    let evm_spec_id: EvmSpecId = data.hardfork_at_block_spec(block_spec)?.into();
    let execution_gas_bound = data.transaction_execution_gas_bound_at_hardfork(evm_spec_id);
    validate_transaction(transaction, evm_spec_id, execution_gas_bound)
        .map_err(ProviderError::TransactionCreationError)
}
