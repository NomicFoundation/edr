//! Observation of transaction execution, requested as data.
//!
//! Callers describe what to observe with an [`EvmObserverConfig`], optionally
//! with a [`DebugTraceRequest`], and receive an [`ObservedExecution`]. Each
//! chain drives its engine's inspectors behind `ObservableEvmChainSpec`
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

pub(crate) use self::observer::EvmObserver;
pub use self::{
    call_override::{CallOverrideResult, SyncCallOverride},
    observer::{EvmObservedData, EvmObserverCollectionError, EvmObserverConfig},
};

/// A Geth debug tracer request, as used by `debug_trace*`.
pub struct DebugTraceRequest {
    /// Where the transaction sits in its block, if it was mined.
    pub context: Option<DebugTraceContext>,
    /// Options of the Geth debug tracer to run.
    pub options: GethDebugTracingOptions,
}

/// Position of a traced transaction in its block.
#[derive(Debug)]
pub struct DebugTraceContext {
    /// Hash of the block that contains the transaction.
    pub block_hash: B256,
    /// Hash of the traced transaction.
    pub transaction_hash: B256,
    /// Index of the transaction in its block.
    pub transaction_index: usize,
}

/// The result of an observed execution and what was observed.
pub struct ObservedExecution<HaltReasonT> {
    /// The execution's result, state changes and precompile addresses.
    pub execution: ExecutionResultAndStateWithMetadata<HaltReasonT>,
    /// What was observed during the execution.
    pub observed: EvmObservedData,
}

/// An observed execution that was also traced by a Geth debug tracer.
pub struct DebugTracedExecution<HaltReasonT> {
    /// The trace produced by the Geth debug tracer.
    pub geth_trace: GethTrace,
    /// The execution and what was observed during it.
    pub observed_execution: ObservedExecution<HaltReasonT>,
}

impl<HaltReasonT> ObservedExecution<HaltReasonT> {
    /// Returns the execution's result.
    pub fn result(&self) -> &ExecutionResult<HaltReasonT> {
        &self.execution.result
    }
}

/// Error from the debug tracer.
#[derive(Debug, thiserror::Error)]
pub enum DebugTracerError {
    /// The tracer config is invalid for the requested tracer.
    #[error("invalid tracer config")]
    InvalidTracerConfig,
    /// The requested tracer isn't built in, and JavaScript tracers aren't
    /// supported.
    #[error("JS Tracer is not enabled")]
    JsTracerNotEnabled,
    /// The `muxTracer` config is invalid. Holds the error message.
    #[error("{0}")]
    MuxInspector(String),
    /// The requested built-in tracer isn't supported.
    #[error("unsupported tracer")]
    UnsupportedTracer,
}

/// Error from an observed execution.
#[derive(Debug, thiserror::Error)]
pub enum ObservedExecutionError<DatabaseErrorT, TransactionValidationErrorT> {
    /// Error while collecting the observed data.
    #[error(transparent)]
    ObservedDataCollection(#[from] EvmObserverCollectionError),
    /// Error while executing the transaction.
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
    /// Error while creating the debug tracer.
    #[error(transparent)]
    DebugTracer(#[from] DebugTracerError),
    /// Error while collecting the observed data.
    #[error(transparent)]
    ObservedDataCollection(#[from] EvmObserverCollectionError),
    /// Error while executing the transaction.
    #[error(transparent)]
    Transaction(TransactionError<DatabaseErrorT, TransactionValidationErrorT>),
}

/// Helper type for a chain-specific [`DebugTracedExecutionError`].
pub type DebugTracedExecutionErrorForChainSpec<ChainSpecT, BlockchainErrorT, StateErrorT> =
    DebugTracedExecutionError<
        DatabaseComponentError<BlockchainErrorT, StateErrorT>,
        <<ChainSpecT as ChainSpec>::SignedTransaction as TransactionValidation>::ValidationError,
    >;
