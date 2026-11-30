//! Observation of transaction execution, requested as data.
//!
//! Callers describe what to observe with an [`EvmObserverConfig`], optionally
//! with a [`DebugTraceRequest`], and receive an [`ObservedExecution`]. Each
//! chain drives its engine's inspectors behind `ObservableChainSpec`
//! (`edr_chain_spec_observable`), so no inspector type crosses the chain
//! boundary.

mod call_override;
mod console_log;
mod observer;
pub mod revm;

use alloy_rpc_types_trace::geth::{GethDebugTracingOptions, GethTrace};
use edr_chain_spec::{ChainSpec, TransactionValidation};
use edr_chain_spec_evm::{result::ExecutionResult, DatabaseComponentError, TransactionError};
use edr_evm::ExecutionResultAndStateWithMetadata;
use edr_primitives::B256;

pub use self::{
    call_override::{CallOverrideResult, Mocker, SyncCallOverride},
    console_log::ConsoleLogCollector,
    observer::{EvmObservedData, EvmObserver, EvmObserverCollectionError, EvmObserverConfig},
};

/// A Geth debug tracer request, as used by `debug_trace*`.
pub struct DebugTraceRequest {
    /// Where the transaction sits in its block, if it was mined.
    pub context: Option<DebugTraceContext>,
    pub options: GethDebugTracingOptions,
}

/// Position of a traced transaction in its block.
#[derive(Clone, Copy, Debug, Default)]
pub struct DebugTraceContext {
    pub block_hash: Option<B256>,
    pub transaction_hash: Option<B256>,
    pub transaction_index: Option<usize>,
}

/// The result of an observed execution and what was observed.
pub struct ObservedExecution<HaltReasonT> {
    pub execution: ExecutionResultAndStateWithMetadata<HaltReasonT>,
    pub observed: EvmObservedData,
}

/// An observed execution that was also traced by a Geth debug tracer.
pub struct DebugTracedExecution<HaltReasonT> {
    pub geth_trace: GethTrace,
    pub observed_execution: ObservedExecution<HaltReasonT>,
}

impl<HaltReasonT> ObservedExecution<HaltReasonT> {
    pub fn result(&self) -> &ExecutionResult<HaltReasonT> {
        &self.execution.result
    }
}

/// Error from the debug tracer.
#[derive(Debug, thiserror::Error)]
pub enum DebugTracerError {
    #[error("invalid tracer config")]
    InvalidTracerConfig,
    #[error("JS Tracer is not enabled")]
    JsTracerNotEnabled,
    #[error("{0}")]
    MuxInspector(String),
    #[error("unsupported tracer")]
    UnsupportedTracer,
}

/// Error from an observed execution.
#[derive(Debug, thiserror::Error)]
pub enum ObservedExecutionError<DatabaseErrorT, TransactionValidationErrorT> {
    #[error(transparent)]
    ObservedDataCollection(#[from] EvmObserverCollectionError),
    #[error(transparent)]
    Transaction(TransactionError<DatabaseErrorT, TransactionValidationErrorT>),
}

/// Helper type for a chain-specific [`ObservedExecutionError`].
pub type ObservedExecutionErrorForChainSpec<ChainSpecT, BlockchainErrorT, StateErrorT> =
    ObservedExecutionError<
        DatabaseComponentError<BlockchainErrorT, StateErrorT>,
        <<ChainSpecT as ChainSpec>::SignedTransaction as TransactionValidation>::ValidationError,
    >;

/// Error from a debug-traced execution.
#[derive(Debug, thiserror::Error)]
pub enum DebugTracedExecutionError<DatabaseErrorT, TransactionValidationErrorT> {
    /// Database error while building the debug trace.
    #[error(transparent)]
    Database(DatabaseErrorT),
    #[error(transparent)]
    DebugTracer(#[from] DebugTracerError),
    #[error(transparent)]
    ObservedDataCollection(#[from] EvmObserverCollectionError),
    #[error(transparent)]
    Transaction(TransactionError<DatabaseErrorT, TransactionValidationErrorT>),
}

/// Helper type for a chain-specific [`DebugTracedExecutionError`].
pub type DebugTracedExecutionErrorForChainSpec<ChainSpecT, BlockchainErrorT, StateErrorT> =
    DebugTracedExecutionError<
        DatabaseComponentError<BlockchainErrorT, StateErrorT>,
        <<ChainSpecT as ChainSpec>::SignedTransaction as TransactionValidation>::ValidationError,
    >;
