//! Chain specification for running observed transactions.

use edr_blockchain_api::BlockHashByNumber;
use edr_chain_spec::{ChainSpec, ProtocolHardforkChainSpec};
use edr_chain_spec_evm::{BlockEnvTrait, CfgEnv};
use edr_observability::{
    DebugTraceRequest, DebugTracedExecution, DebugTracedExecutionErrorForChainSpec,
    EvmObserverConfig, ObservedExecution, ObservedExecutionErrorForChainSpec,
};
use edr_precompile::PrecompileFn;
use edr_primitives::{Address, HashMap};
use edr_state_api::State;

/// Runs a transaction in a chain's EVM, observed as described by an
/// [`EvmObserverConfig`].
pub trait ObservableEvmChainSpec: ChainSpec + ProtocolHardforkChainSpec {
    /// Runs a transaction without committing the state, observing it and
    /// tracing it with a Geth debug tracer.
    #[allow(clippy::too_many_arguments)]
    // The result type cannot be meaningfully simplified further
    #[allow(clippy::type_complexity)]
    fn dry_run_debug_traced<
        BlockT: BlockEnvTrait,
        BlockchainT: BlockHashByNumber<Error: 'static + std::error::Error + Send + Sync>,
        StateT: State<Error: 'static + std::error::Error + Send + Sync>,
    >(
        blockchain: BlockchainT,
        state: StateT,
        cfg: CfgEnv<Self::ProtocolHardfork>,
        transaction: Self::SignedTransaction,
        block: BlockT,
        custom_precompiles: &HashMap<Address, PrecompileFn>,
        observer_config: EvmObserverConfig,
        debug_trace: DebugTraceRequest,
    ) -> Result<
        DebugTracedExecution<Self::HaltReason>,
        DebugTracedExecutionErrorForChainSpec<Self, BlockchainT::Error, StateT::Error>,
    >;

    /// Runs a transaction without committing the state, observing it.
    // The result type cannot be meaningfully simplified further
    #[allow(clippy::type_complexity)]
    fn dry_run_observed<
        BlockT: BlockEnvTrait,
        BlockchainT: BlockHashByNumber<Error: 'static + std::error::Error + Send + Sync>,
        StateT: State<Error: 'static + std::error::Error + Send + Sync>,
    >(
        blockchain: BlockchainT,
        state: StateT,
        cfg: CfgEnv<Self::ProtocolHardfork>,
        transaction: Self::SignedTransaction,
        block: BlockT,
        custom_precompiles: &HashMap<Address, PrecompileFn>,
        observer_config: EvmObserverConfig,
    ) -> Result<
        ObservedExecution<Self::HaltReason>,
        ObservedExecutionErrorForChainSpec<Self, BlockchainT::Error, StateT::Error>,
    >;
}
