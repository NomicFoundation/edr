//! [`ObservableChainSpec`](crate::ObservableChainSpec) implementation shared by
//! chains that run on revm.

use edr_blockchain_api::BlockHashByNumber;
use edr_chain_spec_evm::{result::ExecutionResultAndState, BlockEnvTrait, CfgEnv, EvmChainSpec};
use edr_database_components::{DatabaseComponents, WrapDatabaseRef};
use edr_evm::{dry_run_with_inspector, ExecutionResultAndStateWithMetadata};
use edr_precompile::PrecompileFn;
use edr_primitives::{Address, HashMap};
use edr_runtime::inspector::DualInspector;
use edr_state_api::State;
use revm_inspectors::tracing::{DebugInspector, DebugInspectorError, TransactionContext};

use crate::{
    DebugTraceRequest, DebugTracedExecution, DebugTracedExecutionError,
    DebugTracedExecutionErrorForChainSpec, DebugTracerError, EvmObserver, EvmObserverConfig,
    ObservedExecution, ObservedExecutionError, ObservedExecutionErrorForChainSpec,
};

/// Runs a transaction on revm without committing the state, observing it.
#[allow(clippy::type_complexity)]
pub fn dry_run_observed<
    ChainSpecT: EvmChainSpec,
    BlockT: BlockEnvTrait,
    BlockchainT: BlockHashByNumber<Error: 'static + std::error::Error + Send + Sync>,
    StateT: State<Error: 'static + std::error::Error + Send + Sync>,
>(
    blockchain: BlockchainT,
    state: StateT,
    cfg: CfgEnv<ChainSpecT::ProtocolHardfork>,
    transaction: ChainSpecT::SignedTransaction,
    block: BlockT,
    custom_precompiles: &HashMap<Address, PrecompileFn>,
    observer_config: EvmObserverConfig,
) -> Result<
    ObservedExecution<ChainSpecT::HaltReason>,
    ObservedExecutionErrorForChainSpec<ChainSpecT, BlockchainT::Error, StateT::Error>,
> {
    let mut observer = EvmObserver::new(observer_config);

    let execution = dry_run_with_inspector::<ChainSpecT, _, _, _, _>(
        blockchain,
        state,
        cfg,
        transaction,
        &block,
        custom_precompiles,
        &mut observer,
    )
    .map_err(ObservedExecutionError::Transaction)?;

    let observed = observer.collect_and_report(&execution.precompile_addresses)?;

    Ok(ObservedExecution {
        execution,
        observed,
    })
}

/// Runs a transaction on revm without committing the state, observing it and
/// tracing it with a Geth debug tracer.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn dry_run_debug_traced<
    ChainSpecT: EvmChainSpec<SignedTransaction: Clone>,
    BlockT: BlockEnvTrait,
    BlockchainT: BlockHashByNumber<Error: 'static + std::error::Error + Send + Sync> + Clone,
    StateT: State<Error: 'static + std::error::Error + Send + Sync> + Clone,
>(
    blockchain: BlockchainT,
    state: StateT,
    cfg: CfgEnv<ChainSpecT::ProtocolHardfork>,
    transaction: ChainSpecT::SignedTransaction,
    block: BlockT,
    custom_precompiles: &HashMap<Address, PrecompileFn>,
    observer_config: EvmObserverConfig,
    debug_trace: DebugTraceRequest,
) -> Result<
    DebugTracedExecution<ChainSpecT::HaltReason>,
    DebugTracedExecutionErrorForChainSpec<ChainSpecT, BlockchainT::Error, StateT::Error>,
> {
    let DebugTraceRequest { options, context } = debug_trace;

    let mut observer = EvmObserver::new(observer_config);
    let mut debug_inspector = DebugInspector::new(options).map_err(from_creation_error)?;

    let execution = dry_run_with_inspector::<ChainSpecT, _, _, _, _>(
        blockchain.clone(),
        state.clone(),
        cfg,
        transaction.clone(),
        &block,
        custom_precompiles,
        &mut DualInspector::new(&mut debug_inspector, &mut observer),
    )
    .map_err(DebugTracedExecutionError::Transaction)?;

    let observed = observer.collect_and_report(&execution.precompile_addresses)?;

    let ExecutionResultAndStateWithMetadata {
        precompile_addresses,
        result,
        state: state_diff,
    } = execution;
    let result_and_state = ExecutionResultAndState {
        result,
        state: state_diff,
    };

    let mut database = WrapDatabaseRef(DatabaseComponents { blockchain, state });
    let geth_trace = debug_inspector
        .get_result(
            context.map(|context| TransactionContext {
                block_hash: context.block_hash,
                tx_index: context.transaction_index,
                tx_hash: context.transaction_hash,
            }),
            &transaction,
            &block,
            &result_and_state,
            &mut database,
        )
        .map_err(|error| match error {
            DebugInspectorError::Database(error) => DebugTracedExecutionError::Database(error),
            DebugInspectorError::InvalidTracerConfig
            | DebugInspectorError::JsTracerNotEnabled
            | DebugInspectorError::MuxInspector(_)
            | DebugInspectorError::UnsupportedTracer => {
                unreachable!("only database errors occur while building the debug trace")
            }
        })?;

    Ok(DebugTracedExecution {
        observed_execution: ObservedExecution {
            execution: ExecutionResultAndStateWithMetadata::new(
                result_and_state,
                precompile_addresses,
            ),
            observed,
        },
        geth_trace,
    })
}

fn from_creation_error<DatabaseErrorT>(
    error: DebugInspectorError<DatabaseErrorT>,
) -> DebugTracerError {
    match error {
        DebugInspectorError::InvalidTracerConfig => DebugTracerError::InvalidTracerConfig,
        DebugInspectorError::JsTracerNotEnabled => DebugTracerError::JsTracerNotEnabled,
        DebugInspectorError::MuxInspector(error) => {
            DebugTracerError::MuxInspector(error.to_string())
        }
        DebugInspectorError::UnsupportedTracer => DebugTracerError::UnsupportedTracer,
        DebugInspectorError::Database(_) => {
            unreachable!("database errors do not occur while creating the debug tracer")
        }
    }
}
