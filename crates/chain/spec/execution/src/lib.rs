//! Chain specification for running transactions.

use edr_blockchain_api::BlockHashByNumber;
use edr_chain_spec::{BlockEnvChainSpec, BlockEnvForHardfork, ChainSpec, TransactionValidation};
use edr_chain_spec_evm::{CfgEnv, DatabaseComponentError, TransactionError};
use edr_evm::ExecutionResultAndStateWithMetadata;
use edr_observability::{
    DebugTraceRequest, DebugTracedExecution, DebugTracedExecutionErrorForChainSpec,
    EvmObserverConfig, ObservedExecution, ObservedExecutionErrorForChainSpec,
};
use edr_precompile::PrecompileFn;
use edr_primitives::{Address, HashMap};
use edr_state_api::State;

/// Runs transactions in a chain's EVM, optionally observed as described by an
/// [`EvmObserverConfig`].
pub trait ExecutionChainSpec: BlockEnvChainSpec + ChainSpec {
    /// Runs a transaction without committing the state.
    // The result type cannot be meaningfully simplified further
    #[allow(clippy::type_complexity)]
    fn dry_run<
        'block,
        BlockHeaderT: 'block + BlockEnvForHardfork<Self::ProtocolHardfork>,
        BlockchainT: BlockHashByNumber<Error: 'static + std::error::Error + Send + Sync>,
        StateT: State<Error: 'static + std::error::Error + Send + Sync>,
    >(
        blockchain: BlockchainT,
        state: StateT,
        cfg: CfgEnv<Self::ProtocolHardfork>,
        transaction: Self::SignedTransaction,
        block: &Self::BlockEnv<'block, BlockHeaderT>,
        custom_precompiles: &HashMap<Address, PrecompileFn>,
    ) -> Result<
        ExecutionResultAndStateWithMetadata<Self::HaltReason>,
        TransactionError<
            DatabaseComponentError<BlockchainT::Error, StateT::Error>,
            <Self::SignedTransaction as TransactionValidation>::ValidationError,
        >,
    >;

    /// Runs a transaction without committing the state, observing it and
    /// tracing it with a Geth debug tracer.
    #[allow(clippy::too_many_arguments)]
    // The result type cannot be meaningfully simplified further
    #[allow(clippy::type_complexity)]
    fn dry_run_debug_traced<
        'block,
        BlockHeaderT: 'block + BlockEnvForHardfork<Self::ProtocolHardfork>,
        BlockchainT: BlockHashByNumber<Error: 'static + std::error::Error + Send + Sync>,
        StateT: State<Error: 'static + std::error::Error + Send + Sync>,
    >(
        blockchain: BlockchainT,
        state: StateT,
        cfg: CfgEnv<Self::ProtocolHardfork>,
        transaction: Self::SignedTransaction,
        block: &Self::BlockEnv<'block, BlockHeaderT>,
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
        'block,
        BlockHeaderT: 'block + BlockEnvForHardfork<Self::ProtocolHardfork>,
        BlockchainT: BlockHashByNumber<Error: 'static + std::error::Error + Send + Sync>,
        StateT: State<Error: 'static + std::error::Error + Send + Sync>,
    >(
        blockchain: BlockchainT,
        state: StateT,
        cfg: CfgEnv<Self::ProtocolHardfork>,
        transaction: Self::SignedTransaction,
        block: &Self::BlockEnv<'block, BlockHeaderT>,
        custom_precompiles: &HashMap<Address, PrecompileFn>,
        observer_config: EvmObserverConfig,
    ) -> Result<
        ObservedExecution<Self::HaltReason>,
        ObservedExecutionErrorForChainSpec<Self, BlockchainT::Error, StateT::Error>,
    >;
}
