// The deeply nested async futures in this crate exceed the default
// layout-computation recursion limit of 128.
#![recursion_limit = "256"]

/// Types for configuring the provider.
pub mod config;
mod console_log;
mod data;
mod debug_trace;
mod error;
mod event_loop;
mod filter;
mod logger;
mod mock;
/// Types for runtime observability.
pub mod observability;
mod pending;
mod provider;
/// Type for RPC requests.
pub mod requests;
mod snapshot;
/// Types for provider-related chain specification.
pub mod spec;
mod subscribe;
/// Utilities for testing
#[cfg(any(test, feature = "test-utils"))]
pub mod test_utils;
/// Types for temporal operations
pub mod time;
mod utils;

use core::fmt::Debug;

pub use edr_block_miner::{MineBlockResultWithMetadata, MineBlockResultWithMetadataForChainSpec};
use edr_primitives::HashSet;
use edr_solidity::recorded_trace_arena::RecordedTraceArena;
use lazy_static::lazy_static;

pub use self::{
    config::AccountOverride,
    data::{CallResult, CallResultWithMetadata, ProviderData},
    debug_trace::DebugTraceError,
    error::{
        EstimateGasFailure, ProviderError, ProviderErrorForChainSpec, TransactionCreationError,
        TransactionFailure, TransactionFailureReason,
    },
    logger::{Logger, NoopLogger, SyncLogger},
    mock::{CallOverrideResult, SyncCallOverride},
    provider::Provider,
    requests::{
        eth::calculate_eip1559_fee_parameters, hardhat::rpc_types as hardhat_rpc_types,
        IntervalConfig as IntervalConfigRequest, InvalidRequestReason, MethodInvocation,
        ProviderRequest, Timestamp,
    },
    spec::{ProviderSpec, SyncProviderSpec},
    subscribe::*,
};
use crate::time::TimeSinceEpoch;

lazy_static! {
    pub static ref PRIVATE_RPC_METHODS: HashSet<&'static str> =
        ["hardhat_setLoggingEnabled",].into_iter().collect();
}

pub type ProviderResultWithCallTraces<T, ChainSpecT> =
    Result<(T, Vec<RecordedTraceArena>), ProviderErrorForChainSpec<ChainSpecT>>;

#[derive(Clone, Debug)]
pub struct ResponseWithCallTraces {
    /// The serialized JSON-RPC result.
    pub result: Box<serde_json::value::RawValue>,
    pub execution_traces: Vec<RecordedTraceArena>,
}

impl ResponseWithCallTraces {
    /// Parses the result on each call.
    pub fn deserialize_result<T: serde::de::DeserializeOwned>(
        &self,
    ) -> Result<T, serde_json::Error> {
        serde_json::from_str(self.result.get())
    }
}

fn to_json<
    T: serde::Serialize,
    ChainSpecT: ProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch,
>(
    value: T,
) -> Result<ResponseWithCallTraces, ProviderErrorForChainSpec<ChainSpecT>> {
    let response = serde_json::value::to_raw_value(&value).map_err(ProviderError::Serialization)?;

    Ok(ResponseWithCallTraces {
        result: response,
        execution_traces: Vec::new(),
    })
}

fn to_json_with_trace<
    T: serde::Serialize,
    ChainSpecT: ProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch,
>(
    value: (T, Option<RecordedTraceArena>),
) -> Result<ResponseWithCallTraces, ProviderErrorForChainSpec<ChainSpecT>> {
    let response =
        serde_json::value::to_raw_value(&value.0).map_err(ProviderError::Serialization)?;

    Ok(ResponseWithCallTraces {
        result: response,
        execution_traces: value.1.into_iter().collect(),
    })
}

fn to_json_with_traces<
    T: serde::Serialize,
    ChainSpecT: ProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch,
>(
    value: (T, Vec<RecordedTraceArena>),
) -> Result<ResponseWithCallTraces, ProviderErrorForChainSpec<ChainSpecT>> {
    let response =
        serde_json::value::to_raw_value(&value.0).map_err(ProviderError::Serialization)?;

    Ok(ResponseWithCallTraces {
        result: response,
        execution_traces: value.1,
    })
}
