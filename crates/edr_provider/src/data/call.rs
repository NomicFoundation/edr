use edr_block_header::BlockHeader;
use edr_blockchain_api::{r#dyn::DynBlockchainError, BlockHashByNumber};
use edr_chain_spec::BlockContext;
use edr_chain_spec_evm::CfgEnv;
use edr_chain_spec_provider::ProviderChainSpec;
use edr_evm::set_guarantees;
use edr_observability::{ObservedExecution, ObservedExecutionError};
use edr_precompile::PrecompileFn;
use edr_primitives::{Address, HashMap};
use edr_state_api::{State, StateError};

use crate::{error::ProviderErrorForChainSpec, observability::EvmObserverConfig, ProviderError};

/// Returns a copy of `header` with a base fee of zero, if it has one.
///
/// Geth also runs calls without a gas price with a base fee of zero.
pub(super) fn header_with_zero_base_fee(header: &BlockHeader) -> BlockHeader {
    BlockHeader {
        base_fee_per_gas: header.base_fee_per_gas.map(|_| 0),
        ..header.clone()
    }
}

/// Executes a transaction as a call in `block_context`, with a base fee of
/// zero, observed as described by `observer_config`.
pub(super) fn run_call<ChainSpecT, BlockchainT, StateT>(
    blockchain: BlockchainT,
    block_context: &BlockContext<'_, BlockHeader>,
    state: StateT,
    mut cfg_env: CfgEnv<ChainSpecT::ProtocolHardfork>,
    transaction: ChainSpecT::SignedTransaction,
    custom_precompiles: &HashMap<Address, PrecompileFn>,
    observer_config: &EvmObserverConfig,
) -> Result<ObservedExecution<ChainSpecT::HaltReason>, ProviderErrorForChainSpec<ChainSpecT>>
where
    BlockchainT: BlockHashByNumber<Error = DynBlockchainError>,
    ChainSpecT: ProviderChainSpec,
    StateT: State<Error = StateError>,
{
    let header = header_with_zero_base_fee(block_context.header);
    let block_context = BlockContext {
        header: &header,
        scheduled_blob_params: block_context.scheduled_blob_params,
    };

    set_guarantees(&mut cfg_env);

    ChainSpecT::dry_run_observed(
        &blockchain,
        &state,
        cfg_env,
        transaction,
        &block_context,
        custom_precompiles,
        observer_config.clone(),
    )
    .map_err(|error| match error {
        ObservedExecutionError::Transaction(error) => ProviderError::RunTransaction(error),
        ObservedExecutionError::ObservedDataCollection(error) => ProviderError::from(error),
    })
}
