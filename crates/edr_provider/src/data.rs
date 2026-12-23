mod call;
mod gas;

use std::{
    cmp::{self, Ordering},
    collections::BTreeMap,
    fmt::Debug,
    num::{NonZeroU64, NonZeroUsize},
    sync::Arc,
    time::{Duration, Instant, UNIX_EPOCH},
};

use alloy_dyn_abi::eip712::TypedData;
use alloy_rpc_types::EIP1186AccountProofResponse;
use alloy_rpc_types_trace::geth::GethDebugTracingOptions;
use edr_block_api::{
    Block, BlockAndTotalDifficulty, FetchBlockReceipts as _, GenesisBlockFactory,
    GenesisBlockOptions,
};
use edr_block_builder_api::{BlockTransactionError, BuiltBlockAndState};
use edr_block_header::{
    calculate_next_base_fee_per_blob_gas, BlockConfig, BlockHeader, HeaderOverrides,
};
use edr_block_miner::{
    mine_block, mine_block_with_single_transaction, MineBlockResultAndStateWithMetadata,
    MineBlockResultWithMetadata, MineBlockResultWithMetadataForChainSpec, MineOrdering,
    MineTransactionError,
};
use edr_blockchain_api::{
    r#dyn::{DynBlockchain, DynBlockchainError},
    BlockHashByNumber, BlockchainMetadata, GetBlockchainBlock as _, StateAtBlock as _,
};
use edr_blockchain_fork::ForkedBlockchainCreationError as ForkedCreationError;
use edr_chain_config::{ChainConfig, ChainOverride};
use edr_chain_spec::{
    BlockEnvConstructor as _, ChainSpec, EvmSpecId, ExecutableTransaction, HaltReasonTrait,
    TransactionValidation,
};
use edr_chain_spec_block::BlockChainSpec;
use edr_chain_spec_evm::{config::EvmConfig, result::ExecutionResult, CfgEnv};
use edr_chain_spec_provider::ProviderChainSpec;
use edr_eip1559::BaseFeeParams;
use edr_eip7892::ScheduledBlobParams;
use edr_eip8037::TransactionGasBounds;
use edr_eth::{
    fee_history::FeeHistoryResult,
    filter::{FilteredEvents, LogOutput, SubscriptionType},
    reward_percentile::RewardPercentile,
    BlockSpec, BlockTag, Eip1898BlockSpec,
};
use edr_gas_report::{GasReport, GasReportCreationError, SyncOnCollectedGasReportCallback};
use edr_mem_pool::{account_next_nonce, MemPool, OrderedTransaction};
use edr_observability::{
    DebugTraceRequest, DebugTracedExecution, DebugTracedExecutionError, ObservedExecution,
    SyncCallOverride,
};
use edr_precompile::PrecompileFn;
use edr_primitives::{
    Address, Bytecode, Bytes, ChainId, HashMap, HashSet, StorageKey, B256, KECCAK_EMPTY, U256,
};
use edr_protocol::transaction;
use edr_receipt::{log::FilterLog, ExecutionReceipt, ReceiptTrait as _};
use edr_rpc_eth::client::{EthRpcClient, EthRpcClientForChainSpec, HeaderMap};
use edr_runtime::overrides::{StateOverrides, StateRefOverrider};
use edr_signer::{
    public_key_to_address, FakeSign as _, RecoveryMessage, Sign as _, SignatureWithRecoveryId,
};
use edr_solidity::{
    config::IncludeTraces, contract_decoder::ContractDecoder,
    recorded_trace_arena::RecordedTraceArena,
};
use edr_state_api::{
    account::{Account, AccountInfo, AccountStatus},
    irregular::IrregularState,
    AccountModifierFn, DynState, EvmState, EvmStorageSlot, StateDiff, StateOverride, TransactionId,
};
use edr_transaction::{
    request::TransactionRequestAndSender, BlockDataForTransaction, IsEip4844, IsSupported as _,
    TransactionAndBlock, TransactionMut, TransactionType, TxKind,
};
use edr_utils::{random::RandomHashGenerator, CastArcInto};
use gas::gas_used_ratio;
use indexmap::IndexMap;
use itertools::izip;
use lru::LruCache;
use parking_lot::RwLock;
use rpds::HashTrieMapSync;
use tokio::runtime;

use crate::{
    config::{
        ConfigOption, ForkConfig, GasEstimationMode, IntervalConfig, LocalConfig, MemPoolConfig,
        MiningConfig, NetworkConfig, ProviderConfig,
    },
    data::{
        call::BlockEnvWithZeroBaseFee,
        gas::{compute_rewards, EstimateGasResult},
    },
    debug_trace::{debug_trace_transaction, DebugTraceResultWithCallTraces},
    error::{
        CreationError, CreationErrorForChainSpec, ProviderErrorForChainSpec, TransactionFailure,
        TransactionFailureWithCallTraces,
    },
    filter::{bloom_contains_log_filter, filter_logs, Filter, FilterData, LogFilter},
    logger::SyncLogger,
    observability::{evm_observer_config, EvmObservedData, EvmObserverConfig, ObservabilityConfig},
    pending::BlockchainWithPending,
    requests::{hardhat::rpc_types::ForkMetadata, validation::validate_transaction},
    snapshot::Snapshot,
    spec::{
        ForkedBlockchainForChainSpec, LocalBlockchainForChainSpec, ProviderSpec,
        SyncBlockchainForChainSpec, SyncProviderSpec, TransactionAndBlockForChainSpec,
    },
    time::{CurrentTime, TimeSinceEpoch},
    DebugTraceError, ProviderError, SubscriptionEvent, SubscriptionEventData,
    SyncSubscriberCallback,
};

const DEFAULT_INITIAL_BASE_FEE_PER_GAS: u128 = 1_000_000_000;
const EDR_MAX_CACHED_STATES_ENV_VAR: &str = "__EDR_MAX_CACHED_STATES";
const DEFAULT_MAX_CACHED_STATES: usize = 100_000;
const EDR_UNSAFE_SKIP_UNSUPPORTED_TRANSACTION_TYPES: &str =
    "__EDR_UNSAFE_SKIP_UNSUPPORTED_TRANSACTION_TYPES";
const DEFAULT_SKIP_UNSUPPORTED_TRANSACTION_TYPES: bool = false;

/// The result of executing an `eth_call`.
#[derive(Clone, Debug)]
pub struct CallResult<HaltReasonT: HaltReasonTrait> {
    pub execution_trace: Option<RecordedTraceArena>,
    pub execution_result: ExecutionResult<HaltReasonT>,
}

pub struct CallResultWithMetadata<HaltReasonT: HaltReasonTrait> {
    /// Mapping of contract address to executed bytecode
    pub address_to_executed_code: HashMap<Address, Bytes>,
    pub execution_trace: RecordedTraceArena,
    pub console_log_inputs: Vec<Bytes>,
    pub execution_result: ExecutionResult<HaltReasonT>,
    /// The set of precompile addresses that were available during execution.
    pub precompile_addresses: HashSet<Address>,
}

impl<HaltReasonT: HaltReasonTrait> CallResultWithMetadata<HaltReasonT> {
    /// Converts into a [`CallResult`], discarding metadata.
    pub fn into_call_result(self, include_traces: IncludeTraces) -> CallResult<HaltReasonT> {
        CallResult {
            execution_trace: include_traces
                .should_include(|| !self.execution_result.is_success())
                .then_some(self.execution_trace),
            execution_result: self.execution_result,
        }
    }

    /// Returns the call traces if they should be included, consuming `self`.
    pub fn into_call_traces(self, include_traces: IncludeTraces) -> Option<RecordedTraceArena> {
        include_traces
            .should_include(|| !self.execution_result.is_success())
            .then_some(self.execution_trace)
    }
}

impl<HaltReasonT: HaltReasonTrait> From<ObservedExecution<HaltReasonT>>
    for CallResultWithMetadata<HaltReasonT>
{
    fn from(value: ObservedExecution<HaltReasonT>) -> Self {
        Self {
            address_to_executed_code: value.observed.address_to_executed_code,
            execution_trace: value.observed.execution_trace,
            console_log_inputs: value.observed.encoded_console_logs,
            execution_result: value.execution.result,
            precompile_addresses: value.execution.precompile_addresses,
        }
    }
}

/// Helper type for a chain-specific [`SendTransactionResult`].
pub type SendTransactionResultForChainSpec<ChainSpecT> = SendTransactionResult<
    Arc<<ChainSpecT as BlockChainSpec>::Block>,
    <ChainSpecT as ChainSpec>::HaltReason,
    <ChainSpecT as ChainSpec>::SignedTransaction,
>;

#[derive(Debug)]
pub struct SendTransactionResult<BlockT, HaltReasonT: HaltReasonTrait, SignedTransactionT> {
    pub transaction_hash: B256,
    pub mining_results: Vec<MineBlockResultWithMetadata<BlockT, HaltReasonT, SignedTransactionT>>,
}

impl<BlockT, HaltReasonT: HaltReasonTrait, SignedTransactionT>
    SendTransactionResult<BlockT, HaltReasonT, SignedTransactionT>
{
    pub fn into_hash_and_call_traces(
        self,
        include_call_traces: IncludeTraces,
    ) -> (B256, Vec<RecordedTraceArena>) {
        let Self {
            transaction_hash,
            mining_results,
        } = self;

        let traces = mining_results
            .into_iter()
            .flat_map(|result| {
                result
                    .observed_data
                    .into_iter()
                    .zip(result.transaction_results)
                    .filter_map(|(observed_data, transaction_result)| {
                        observed_data
                            .into_call_traces(include_call_traces, transaction_result.is_success())
                    })
            })
            .collect();

        (transaction_hash, traces)
    }
}

impl<
        BlockT: Block<SignedTransactionT>,
        HaltReasonT: HaltReasonTrait,
        SignedTransactionT: ExecutableTransaction,
    > SendTransactionResult<BlockT, HaltReasonT, SignedTransactionT>
{
    /// Present if the transaction was auto-mined.
    pub fn transaction_result_and_observed_data(
        &self,
    ) -> Option<ExecutionResultAndObservedData<'_, HaltReasonT>> {
        self.mining_results.iter().find_map(|result| {
            izip!(
                result.block.transactions().iter(),
                result.transaction_results.iter(),
                result.observed_data.iter()
            )
            .find_map(|(transaction, exec_result, trace)| {
                if *transaction.transaction_hash() == self.transaction_hash {
                    Some((exec_result, trace))
                } else {
                    None
                }
            })
        })
    }
}

/// The result of executing a transaction.
pub type ExecutionResultAndObservedData<'provider, HaltReasonT> = (
    &'provider ExecutionResult<HaltReasonT>,
    &'provider EvmObservedData,
);

/// Returns the protocol's transaction gas bounds for `hardfork`, with the
/// configured transaction gas cap applied.
fn transaction_gas_bounds_for_hardfork<HardforkT: Into<EvmSpecId>>(
    transaction_gas_cap: &ConfigOption<u64>,
    hardfork: HardforkT,
) -> TransactionGasBounds {
    match transaction_gas_cap {
        ConfigOption::Default => TransactionGasBounds::for_hardfork(hardfork),
        ConfigOption::Custom(transaction_gas_cap) => {
            TransactionGasBounds::custom(hardfork, *transaction_gas_cap)
        }
        ConfigOption::Disable => TransactionGasBounds::disabled(hardfork),
    }
}

/// Returns `block_gas_limit`, capped by the bound on a transaction's gas limit
/// in a block with the given hardfork.
fn transaction_gas_limit_within_bound<HardforkT: Into<EvmSpecId>>(
    block_gas_limit: u64,
    transaction_gas_cap: &ConfigOption<u64>,
    hardfork: HardforkT,
) -> u64 {
    transaction_gas_bounds_for_hardfork(transaction_gas_cap, hardfork)
        .total_transaction_gas
        .map_or(block_gas_limit, |bound| block_gas_limit.min(bound))
}

pub struct ProviderData<
    ChainSpecT: ProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch = CurrentTime,
> {
    runtime_handle: runtime::Handle,
    /// Whether to return an `Err` when `eth_call` fails
    bail_on_call_failure: bool,
    /// Whether to return an `Err` when a `eth_sendTransaction` fails
    bail_on_transaction_failure: bool,
    beneficiary: Address,
    transaction_gas_cap: ConfigOption<u64>,
    blockchain: Box<dyn SyncBlockchainForChainSpec<ChainSpecT>>,
    block_config: BlockConfig<ChainSpecT::ProtocolHardfork>,
    default_transaction_gas_limit: Option<NonZeroU64>,
    gas_estimation_mode: GasEstimationMode,
    is_auto_mining: bool,
    interval_config: Option<IntervalConfig>,
    /// Signals the event loop to restart the interval-mining timer.
    interval_reconfigured: bool,
    pub irregular_state: IrregularState,
    mem_pool: MemPool<ChainSpecT::SignedTransaction>,
    mining_order: MineOrdering,
    network_id: u64,
    observability: ObservabilityConfig,
    precompile_overrides: HashMap<Address, PrecompileFn>,
    min_gas_price: u128,
    parent_beacon_block_root_generator: RandomHashGenerator,
    prev_randao_generator: RandomHashGenerator,
    block_time_offset_seconds: i64,
    fork_metadata: Option<ForkMetadata>,
    // Must be set if the provider is created with a fork config.
    // Hack to get around the type erasure with the dyn blockchain trait.
    rpc_client: Option<Arc<EthRpcClientForChainSpec<ChainSpecT>>>,
    instance_id: B256,
    next_block_base_fee_per_gas: Option<u128>,
    base_fee_params: Option<BaseFeeParams<ChainSpecT::ProtocolHardfork>>,
    next_block_timestamp: Option<u64>,
    next_snapshot_id: u64,
    snapshots: BTreeMap<u64, Snapshot<ChainSpecT::SignedTransaction>>,
    allow_blocks_with_same_timestamp: bool,
    allow_unlimited_contract_size: bool,
    // Skip unsupported transaction types in `debugTraceTransaction` instead of throwing an error
    skip_unsupported_transaction_types: bool,
    // IndexMap to preserve account order for logging.
    local_accounts: IndexMap<Address, k256::SecretKey>,
    filters: HashMap<U256, Filter>,
    last_filter_id: U256,
    logger: Box<dyn SyncLogger<ChainSpecT, TimerT>>,
    impersonated_accounts: HashSet<Address>,
    subscriber_callback:
        Box<dyn SyncSubscriberCallback<ChainSpecT::Block, ChainSpecT::SignedTransaction>>,
    timer: TimerT,
    // We need the Arc to let us avoid returning references to the cache entries which need &mut
    // self to get.
    block_state_cache: LruCache<StateId, Arc<Box<dyn DynState>>>,
    current_state_id: StateId,
    block_number_to_state_id: HashTrieMapSync<u64, StateId>,
    contract_decoder: Arc<RwLock<ContractDecoder>>,
}

impl<ChainSpecT, TimerT> ProviderData<ChainSpecT, TimerT>
where
    ChainSpecT: ProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch,
{
    pub fn accounts(&self) -> impl Iterator<Item = &Address> {
        self.local_accounts.keys()
    }

    /// Adds a filter for new pending transactions to the provider.
    pub fn add_pending_transaction_filter<const IS_SUBSCRIPTION: bool>(&mut self) -> U256 {
        let filter_id = self.next_filter_id();
        self.filters.insert(
            filter_id,
            Filter::new_pending_transaction_filter(IS_SUBSCRIPTION),
        );
        filter_id
    }

    pub fn allow_unlimited_initcode_size(&self) -> bool {
        self.allow_unlimited_contract_size
    }

    /// Whether the provider is configured to bail on call failures.
    pub fn bail_on_call_failure(&self) -> bool {
        self.bail_on_call_failure
    }

    /// Whether the provider is configured to bail on transaction failures.
    pub fn bail_on_transaction_failure(&self) -> bool {
        self.bail_on_transaction_failure
    }

    pub fn coinbase(&self) -> Address {
        self.beneficiary
    }

    /// Get the contract decoder lock.
    pub fn contract_decoder(&self) -> &RwLock<ContractDecoder> {
        &self.contract_decoder
    }

    /// Returns the default caller.
    pub fn default_caller(&self) -> Address {
        self.local_accounts
            .keys()
            .next()
            .copied()
            .unwrap_or(Address::ZERO)
    }

    /// Returns the metadata of the forked blockchain, if it exists.
    pub fn fork_metadata(&self) -> Option<&ForkMetadata> {
        self.fork_metadata.as_ref()
    }

    pub fn get_filter_changes(&mut self, filter_id: &U256) -> Option<FilteredEvents> {
        self.filters.get_mut(filter_id).map(Filter::take_events)
    }

    pub fn impersonate_account(&mut self, address: Address) {
        self.impersonated_accounts.insert(address);
    }

    pub fn include_call_traces(&self) -> IncludeTraces {
        self.observability.include_call_traces
    }

    pub fn increase_block_time(&mut self, increment: u64) -> i64 {
        self.block_time_offset_seconds += i64::try_from(increment).expect("increment too large");
        self.block_time_offset_seconds
    }

    pub fn instance_id(&self) -> &B256 {
        &self.instance_id
    }

    /// Returns the interval mining configuration, if enabled.
    pub fn interval_config(&self) -> Option<&IntervalConfig> {
        self.interval_config.as_ref()
    }

    /// Returns whether the miner is mining automatically.
    pub fn is_auto_mining(&self) -> bool {
        self.is_auto_mining
    }

    pub fn logger_mut(&mut self) -> &mut dyn SyncLogger<ChainSpecT, TimerT> {
        &mut *self.logger
    }

    /// Returns the instance's network ID.
    pub fn network_id(&self) -> String {
        self.network_id.to_string()
    }

    pub fn pending_transactions(&self) -> impl Iterator<Item = &ChainSpecT::SignedTransaction> {
        self.mem_pool.transactions()
    }

    pub fn remove_filter(&mut self, filter_id: &U256) -> bool {
        self.remove_filter_impl::</* IS_SUBSCRIPTION */ false>(filter_id)
    }

    pub fn remove_subscription(&mut self, filter_id: &U256) -> bool {
        self.remove_filter_impl::</* IS_SUBSCRIPTION */ true>(filter_id)
    }

    /// Removes the transaction with the provided hash from the mem pool, if it
    /// exists.
    pub fn remove_pending_transaction(
        &mut self,
        transaction_hash: &B256,
    ) -> Option<OrderedTransaction<ChainSpecT::SignedTransaction>> {
        self.mem_pool.remove_transaction(transaction_hash)
    }

    /// Retrieves the runtime handle.
    pub fn runtime(&self) -> &runtime::Handle {
        &self.runtime_handle
    }

    /// Sets whether the miner should mine automatically.
    pub fn set_auto_mining(&mut self, enabled: bool) {
        self.is_auto_mining = enabled;
    }

    pub fn set_call_override_callback(&mut self, call_override: Option<Arc<dyn SyncCallOverride>>) {
        self.observability.call_override = call_override;
    }

    /// Sets the interval mining configuration. `None` disables interval
    /// mining.
    ///
    /// Always signals a restart of the interval-mining timer, including for the
    /// configuration that is already set: a range draws a new interval before
    /// each block, so an unchanged configuration does not imply an unchanged
    /// schedule.
    pub fn set_interval_config(&mut self, interval_config: Option<IntervalConfig>) {
        self.interval_config = interval_config;
        self.interval_reconfigured = true;
    }

    /// Sets the coinbase.
    pub fn set_coinbase(&mut self, coinbase: Address) {
        self.beneficiary = coinbase;
    }

    pub fn set_verbose_tracing(&mut self, verbose_tracing: bool) {
        self.observability.verbose_raw_tracing = verbose_tracing;
    }

    pub fn stop_impersonating_account(&mut self, address: Address) -> bool {
        self.impersonated_accounts.remove(&address)
    }

    /// Returns whether [`Self::set_interval_config`] was called since this was
    /// last called, clearing the signal.
    pub fn take_interval_reconfigured(&mut self) -> bool {
        std::mem::take(&mut self.interval_reconfigured)
    }

    /// Returns the bound on the gas a transaction may spend on execution in a
    /// block with the given hardfork, if any.
    pub fn transaction_execution_gas_bound_at_hardfork<HardforkT: Into<EvmSpecId>>(
        &self,
        hardfork: HardforkT,
    ) -> Option<u64> {
        transaction_gas_bounds_for_hardfork(&self.transaction_gas_cap, hardfork).execution_gas
    }

    /// Returns the bound on the gas a transaction may spend on execution for
    /// the local hardfork, if any.
    pub fn transaction_execution_gas_bound(&self) -> Option<u64> {
        self.transaction_execution_gas_bound_at_hardfork(self.blockchain.hardfork())
    }

    fn add_state_to_cache(&mut self, state: Box<dyn DynState>, block_number: u64) -> StateId {
        let state_id = self.current_state_id.increment();
        self.block_state_cache.push(state_id, Arc::new(state));
        self.block_number_to_state_id
            .insert_mut(block_number, state_id);
        state_id
    }

    fn next_filter_id(&mut self) -> U256 {
        self.last_filter_id = self
            .last_filter_id
            .checked_add(U256::from(1))
            .expect("filter id starts at zero, so it'll never overflow for U256");
        self.last_filter_id
    }

    /// Notifies subscribers to `FilterData::NewPendingTransactions` about the
    /// pending transaction with the provided hash.
    fn notify_subscribers_about_pending_transaction(&mut self, transaction_hash: &B256) {
        for (filter_id, filter) in self.filters.iter_mut() {
            if let FilterData::NewPendingTransactions(events) = &mut filter.data {
                if filter.is_subscription {
                    (self.subscriber_callback)(SubscriptionEvent {
                        filter_id: *filter_id,
                        result: SubscriptionEventData::NewPendingTransactions(*transaction_hash),
                    });
                } else {
                    events.push(*transaction_hash);
                }
            }
        }
    }

    /// Notifies subscribers to `FilterData::Logs` and `FilterData::NewHeads`
    /// about the mined block.
    fn notify_subscribers_about_mined_block(
        &mut self,
        block_and_total_difficulty: &BlockAndTotalDifficulty<
            Arc<ChainSpecT::Block>,
            ChainSpecT::SignedTransaction,
        >,
    ) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
        let block = &block_and_total_difficulty.block;
        for (filter_id, filter) in self.filters.iter_mut() {
            match &mut filter.data {
                FilterData::Logs { criteria, logs } => {
                    let bloom = &block.block_header().logs_bloom;
                    if bloom_contains_log_filter(bloom, criteria) {
                        let receipts = block
                            .fetch_transaction_receipts()
                            .map_err(ProviderError::FetchReceipt)?;
                        let new_logs = receipts.iter().flat_map(ExecutionReceipt::transaction_logs);

                        let mut filtered_logs = filter_logs(new_logs, criteria);
                        if filter.is_subscription {
                            (self.subscriber_callback)(SubscriptionEvent {
                                filter_id: *filter_id,
                                result: SubscriptionEventData::Logs(filtered_logs.clone()),
                            });
                        } else {
                            logs.append(&mut filtered_logs);
                        }
                    }
                }
                FilterData::NewHeads(block_hashes) => {
                    if filter.is_subscription {
                        (self.subscriber_callback)(SubscriptionEvent {
                            filter_id: *filter_id,
                            result: SubscriptionEventData::NewHeads(
                                block_and_total_difficulty.clone(),
                            ),
                        });
                    } else {
                        block_hashes.push(*block.block_hash());
                    }
                }
                FilterData::NewPendingTransactions(_) => (),
            }
        }

        // Remove outdated filters
        self.filters.retain(|_, filter| !filter.has_expired());

        Ok(())
    }

    fn remove_filter_impl<const IS_SUBSCRIPTION: bool>(&mut self, filter_id: &U256) -> bool {
        if let Some(filter) = self.filters.get(filter_id) {
            filter.is_subscription == IS_SUBSCRIPTION && self.filters.remove(filter_id).is_some()
        } else {
            false
        }
    }

    fn header_overrides_with_timestamp(
        &self,
        timestamp: u64,
    ) -> HeaderOverrides<ChainSpecT::ProtocolHardfork> {
        HeaderOverrides {
            timestamp: Some(timestamp),
            base_fee_params: self.base_fee_params.clone(),
            ..HeaderOverrides::default()
        }
    }

    fn header_overrides(&self) -> HeaderOverrides<ChainSpecT::ProtocolHardfork> {
        HeaderOverrides {
            base_fee_params: self.base_fee_params.clone(),
            ..HeaderOverrides::default()
        }
    }
}

impl<ChainSpecT, TimerT> ProviderData<ChainSpecT, TimerT>
where
    ChainSpecT: ProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch,
{
    pub fn get_filter_logs(
        &mut self,
        filter_id: &U256,
    ) -> Result<Option<Vec<LogOutput>>, ProviderErrorForChainSpec<ChainSpecT>> {
        self.filters
            .get_mut(filter_id)
            .map(|filter| {
                if let Some(events) = filter.take_log_events() {
                    Ok(events)
                } else {
                    Err(ProviderError::InvalidFilterSubscriptionType {
                        filter_id: *filter_id,
                        expected: SubscriptionType::Logs,
                        actual: filter.data.subscription_type(),
                    })
                }
            })
            .transpose()
    }

    pub fn revert_to_snapshot(&mut self, snapshot_id: u64) -> bool {
        // Ensure that, if the snapshot exists, we also remove all subsequent snapshots,
        // as they can only be used once in Ganache.
        let mut removed_snapshots = self.snapshots.split_off(&snapshot_id);

        if let Some(snapshot) = removed_snapshots.remove(&snapshot_id) {
            let Snapshot {
                block_number,
                block_number_to_state_id,
                block_time_offset_seconds,
                coinbase,
                irregular_state,
                mem_pool,
                next_block_base_fee_per_gas,
                next_block_timestamp,
                parent_beacon_block_root_generator,
                prev_randao_generator,
                time,
            } = snapshot;

            self.block_number_to_state_id = block_number_to_state_id;

            // We compute a new offset such that:
            // now + new_offset == snapshot_date + old_offset
            let duration_since_snapshot = Instant::now().duration_since(time);
            self.block_time_offset_seconds = block_time_offset_seconds
                + i64::try_from(duration_since_snapshot.as_secs()).expect("duration too large");

            self.beneficiary = coinbase;
            self.blockchain
                .revert_to_block(block_number)
                .expect("Snapshotted block should exist");

            self.irregular_state = irregular_state;
            self.mem_pool = mem_pool;
            self.next_block_base_fee_per_gas = next_block_base_fee_per_gas;
            self.next_block_timestamp = next_block_timestamp;
            self.parent_beacon_block_root_generator = parent_beacon_block_root_generator;
            self.prev_randao_generator = prev_randao_generator;

            true
        } else {
            false
        }
    }

    fn scheduled_blob_params(&self) -> Option<&ScheduledBlobParams> {
        self.block_config.scheduled_blob_params.as_ref()
    }
    pub fn sign(
        &self,
        address: &Address,
        message: Bytes,
    ) -> Result<SignatureWithRecoveryId, ProviderErrorForChainSpec<ChainSpecT>> {
        match self.local_accounts.get(address) {
            Some(secret_key) => Ok(SignatureWithRecoveryId::new(&message[..], secret_key)?),
            None => Err(ProviderError::UnknownAddress { address: *address }),
        }
    }

    pub fn sign_typed_data_v4(
        &self,
        address: &Address,
        message: &TypedData,
    ) -> Result<SignatureWithRecoveryId, ProviderErrorForChainSpec<ChainSpecT>> {
        match self.local_accounts.get(address) {
            Some(secret_key) => {
                let hash = message.eip712_signing_hash()?;
                Ok(SignatureWithRecoveryId::new(
                    RecoveryMessage::Hash(hash),
                    secret_key,
                )?)
            }
            None => Err(ProviderError::UnknownAddress { address: *address }),
        }
    }
}

impl<ChainSpecT, TimerT> ProviderData<ChainSpecT, TimerT>
where
    ChainSpecT: SyncProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch,
{
    pub fn new(
        runtime_handle: runtime::Handle,
        logger: Box<dyn SyncLogger<ChainSpecT, TimerT>>,
        subscriber_callback: Box<
            dyn SyncSubscriberCallback<ChainSpecT::Block, ChainSpecT::SignedTransaction>,
        >,
        config: ProviderConfig<ChainSpecT::ProtocolHardfork>,
        contract_decoder: Arc<RwLock<ContractDecoder>>,
        timer: TimerT,
    ) -> Result<Self, CreationErrorForChainSpec<ChainSpecT>> {
        let transaction_gas_bounds = transaction_gas_bounds_for_hardfork(
            &config.transaction_gas_cap,
            config.hardfork.clone(),
        );
        if let Some(default_transaction_gas_limit) = config.default_transaction_gas_limit
            && let Some(bound) = transaction_gas_bounds.total_transaction_gas
            && default_transaction_gas_limit.get() > bound
        {
            return Err(CreationError::DefaultTransactionGasLimitExceedsBound {
                default_transaction_gas_limit: default_transaction_gas_limit.get(),
                bound,
                hardfork: config.hardfork,
                transaction_gas_cap: config.transaction_gas_cap,
            });
        }

        let BlockchainAndState {
            blockchain,
            block_config,
            fork_metadata,
            rpc_client,
            state,
            irregular_state,
            prev_randao_generator,
            block_time_offset_seconds,
            next_block_base_fee_per_gas,
        } = create_blockchain_and_state(runtime_handle.clone(), &config, &timer)?;

        let max_cached_states = get_max_cached_states_from_env::<ChainSpecT, TimerT>()?;
        let mut block_state_cache = LruCache::new(max_cached_states);
        let mut block_number_to_state_id = HashTrieMapSync::default();

        let current_state_id = StateId::default();
        block_state_cache.push(current_state_id, Arc::new(state));
        block_number_to_state_id.insert_mut(blockchain.last_block_number(), current_state_id);

        let ProviderConfig {
            allow_blocks_with_same_timestamp,
            allow_unlimited_contract_size,
            bail_on_call_failure,
            bail_on_transaction_failure,
            base_fee_params,
            // Used by `create_blockchain_and_state`
            chain_id: _chain_id,
            coinbase: beneficiary,
            default_transaction_gas_limit,
            gas_estimation_mode,
            // Used by `create_blockchain_and_state`
            genesis_state: _genesis_state,
            // Used by `create_blockchain_and_state`
            hardfork: _hardfork,
            // Used by `create_blockchain_and_state`
            initial_base_fee_per_gas: _initial_base_fee_per_gas,
            initial_parent_beacon_block_root,
            mining:
                MiningConfig {
                    auto_mine: is_auto_mining,
                    block_gas_limit,
                    interval: interval_config,
                    mem_pool:
                        MemPoolConfig {
                            order: mining_order,
                        },
                },
            min_gas_price,
            network: _network,
            network_id,
            observability,
            owned_accounts,
            precompile_overrides,
            transaction_gas_cap,
        } = config;

        let local_accounts = owned_accounts
            .iter()
            .map(|secret_key| {
                let address = public_key_to_address(secret_key.public_key());

                (address, secret_key.clone())
            })
            .collect();

        let skip_unsupported_transaction_types = get_skip_unsupported_transaction_types_from_env();

        let parent_beacon_block_root_generator =
            if let Some(initial_parent_beacon_block_root) = initial_parent_beacon_block_root {
                RandomHashGenerator::with_value(initial_parent_beacon_block_root)
            } else {
                RandomHashGenerator::with_seed("randomParentBeaconBlockRootSeed")
            };

        let mem_pool = MemPool::new(
            block_gas_limit,
            transaction_gas_bounds.total_transaction_gas,
        );

        Ok(Self {
            runtime_handle,
            bail_on_call_failure,
            bail_on_transaction_failure,
            base_fee_params,
            beneficiary,
            transaction_gas_cap,
            blockchain,
            block_config,
            default_transaction_gas_limit,
            gas_estimation_mode,
            is_auto_mining,
            interval_config,
            interval_reconfigured: false,
            irregular_state,
            mem_pool,
            mining_order,
            network_id,
            observability,
            precompile_overrides,
            min_gas_price,
            parent_beacon_block_root_generator,
            prev_randao_generator,
            block_time_offset_seconds,
            fork_metadata,
            rpc_client,
            instance_id: B256::random(),
            next_block_base_fee_per_gas,
            next_block_timestamp: None,
            // Start with 1 to mimic Ganache
            next_snapshot_id: 1,
            snapshots: BTreeMap::new(),
            allow_blocks_with_same_timestamp,
            allow_unlimited_contract_size,
            skip_unsupported_transaction_types,
            local_accounts,
            filters: HashMap::default(),
            last_filter_id: U256::ZERO,
            logger,
            impersonated_accounts: HashSet::default(),
            subscriber_callback,
            timer,
            block_state_cache,
            current_state_id,
            block_number_to_state_id,
            contract_decoder,
        })
    }

    /// Retrieves the last pending nonce of the account corresponding to the
    /// provided address, if it exists.
    pub fn account_next_nonce(
        &mut self,
        address: &Address,
    ) -> Result<u64, ProviderErrorForChainSpec<ChainSpecT>> {
        let state = self.current_state()?;
        account_next_nonce(&self.mem_pool, &*state, address).map_err(Into::into)
    }

    /// Adds a filter for new blocks to the provider.
    pub fn add_block_filter<const IS_SUBSCRIPTION: bool>(
        &mut self,
    ) -> Result<U256, ProviderErrorForChainSpec<ChainSpecT>> {
        let block_hash = *self.last_block()?.block_hash();

        let filter_id = self.next_filter_id();
        self.filters.insert(
            filter_id,
            Filter::new_block_filter(block_hash, IS_SUBSCRIPTION),
        );

        Ok(filter_id)
    }

    /// Adds a filter for new logs to the provider.
    pub fn add_log_filter<const IS_SUBSCRIPTION: bool>(
        &mut self,
        criteria: LogFilter,
    ) -> Result<U256, ProviderErrorForChainSpec<ChainSpecT>> {
        let logs = self
            .blockchain
            .logs(
                criteria.from_block,
                criteria
                    .to_block
                    .unwrap_or(self.blockchain.last_block_number()),
                &criteria.addresses,
                &criteria.normalized_topics,
            )?
            .iter()
            .map(LogOutput::from)
            .collect();

        let filter_id = self.next_filter_id();
        self.filters.insert(
            filter_id,
            Filter::new_log_filter(criteria, logs, IS_SUBSCRIPTION),
        );
        Ok(filter_id)
    }

    /// Returns the gas limit of a request without a `gas` value, executing in
    /// the block at `block_spec`.
    pub fn default_transaction_gas_limit(
        &self,
        block_spec: &BlockSpec,
    ) -> Result<u64, ProviderErrorForChainSpec<ChainSpecT>> {
        if let Some(default_transaction_gas_limit) = self.default_transaction_gas_limit {
            return Ok(default_transaction_gas_limit.get());
        }

        let (block_gas_limit, hardfork) =
            if let Some(block) = self.block_by_block_spec(block_spec)? {
                let header = block.block_header();
                (
                    header.gas_limit,
                    self.blockchain.spec_at_block_number(header.number)?,
                )
            } else {
                (self.next_block_gas_limit()?, self.blockchain.hardfork())
            };

        Ok(transaction_gas_limit_within_bound(
            block_gas_limit,
            &self.transaction_gas_cap,
            hardfork,
        ))
    }

    /// Fetch a block by block spec.
    /// Returns `None` if the block spec is `pending`.
    /// Returns `ProviderError::InvalidBlockSpec` error if the block spec is a
    /// number or a hash and the block isn't found.
    /// Returns `ProviderError::InvalidBlockTag` error if the block tag is safe
    /// or finalized and block spec is pre-merge.
    // `SyncBlock` cannot be simplified further
    #[allow(clippy::type_complexity)]
    pub fn block_by_block_spec(
        &self,
        block_spec: &BlockSpec,
    ) -> Result<Option<Arc<ChainSpecT::Block>>, ProviderErrorForChainSpec<ChainSpecT>> {
        let result = match block_spec {
            BlockSpec::Number(block_number) => Some(
                self.blockchain
                    .block_by_number(*block_number)?
                    .ok_or_else(|| ProviderError::InvalidBlockNumberOrHash {
                        block_spec: block_spec.clone(),
                        latest_block_number: self.blockchain.last_block_number(),
                    })?,
            ),
            BlockSpec::Tag(BlockTag::Earliest) => Some(
                self.blockchain
                    .block_by_number(0)?
                    .expect("genesis block should always exist"),
            ),
            // Matching Hardhat behaviour by returning the last block for finalized and safe.
            // https://github.com/NomicFoundation/hardhat/blob/b84baf2d9f5d3ea897c06e0ecd5e7084780d8b6c/packages/hardhat-core/src/internal/hardhat-network/provider/modules/eth.ts#L1395
            BlockSpec::Tag(tag @ (BlockTag::Finalized | BlockTag::Safe)) => {
                if self.evm_spec_id() >= EvmSpecId::MERGE {
                    Some(self.blockchain.last_block()?)
                } else {
                    return Err(ProviderError::InvalidBlockTag {
                        block_tag: *tag,
                        hardfork: self.hardfork(),
                    });
                }
            }
            BlockSpec::Tag(BlockTag::Latest) => Some(self.blockchain.last_block()?),
            BlockSpec::Tag(BlockTag::Pending) => None,
            BlockSpec::Eip1898(Eip1898BlockSpec::Hash {
                block_hash,
                require_canonical: _,
            }) => Some(self.blockchain.block_by_hash(block_hash)?.ok_or_else(|| {
                ProviderError::InvalidBlockNumberOrHash {
                    block_spec: block_spec.clone(),
                    latest_block_number: self.blockchain.last_block_number(),
                }
            })?),
            BlockSpec::Eip1898(Eip1898BlockSpec::Number { block_number }) => Some(
                self.blockchain
                    .block_by_number(*block_number)?
                    .ok_or_else(|| ProviderError::InvalidBlockNumberOrHash {
                        block_spec: block_spec.clone(),
                        latest_block_number: self.blockchain.last_block_number(),
                    })?,
            ),
        };

        Ok(result)
    }

    /// Retrieves the block that contains a transaction with the provided hash,
    /// if it exists.
    pub fn block_by_transaction_hash(
        &self,
        transaction_hash: &B256,
    ) -> Result<Option<Arc<ChainSpecT::Block>>, ProviderErrorForChainSpec<ChainSpecT>> {
        self.blockchain
            .block_by_transaction_hash(transaction_hash)
            .map_err(ProviderError::Blockchain)
    }

    // `SyncBlock` cannot be simplified further
    #[allow(clippy::type_complexity)]
    pub fn block_by_hash(
        &self,
        block_hash: &B256,
    ) -> Result<Option<Arc<ChainSpecT::Block>>, ProviderErrorForChainSpec<ChainSpecT>> {
        self.blockchain
            .block_by_hash(block_hash)
            .map_err(ProviderError::Blockchain)
    }

    pub fn gas_price(&self) -> Result<u128, ProviderErrorForChainSpec<ChainSpecT>> {
        const PRE_EIP_1559_GAS_PRICE: u128 = 8_000_000_000;
        const SUGGESTED_PRIORITY_FEE_PER_GAS: u128 = 1_000_000_000;

        if let Some(next_block_gas_fee_per_gas) = self.next_block_base_fee_per_gas()? {
            Ok(next_block_gas_fee_per_gas + SUGGESTED_PRIORITY_FEE_PER_GAS)
        } else {
            // We return a hardcoded value for networks without EIP-1559
            Ok(PRE_EIP_1559_GAS_PRICE)
        }
    }

    pub fn logs(
        &self,
        filter: LogFilter,
    ) -> Result<Vec<FilterLog>, ProviderErrorForChainSpec<ChainSpecT>> {
        self.blockchain
            .logs(
                filter.from_block,
                filter
                    .to_block
                    .unwrap_or(self.blockchain.last_block_number()),
                &filter.addresses,
                &filter.normalized_topics,
            )
            .map_err(ProviderError::Blockchain)
    }

    pub fn set_account_storage_slot(
        &mut self,
        address: Address,
        index: U256,
        value: U256,
    ) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
        // We clone to automatically revert in case of subsequent errors.
        let mut modified_state = (*self.current_state()?).clone();
        let old_value = modified_state.set_account_storage_slot(address, index, value)?;

        let slot = EvmStorageSlot::new_changed(old_value, value, TransactionId::ZERO);
        let account_info = modified_state.basic(address).and_then(|mut account_info| {
            // Retrieve the code if it's not empty. This is needed for the irregular state.
            if let Some(account_info) = &mut account_info
                && account_info.code_hash != KECCAK_EMPTY
            {
                account_info.code = Some(modified_state.code_by_hash(account_info.code_hash)?);
            }

            Ok(account_info)
        })?;

        let state_root = modified_state.state_root()?;

        let block_number = self.blockchain.last_block_number();
        self.irregular_state
            .state_override_at_block_number(block_number)
            .or_insert_with(|| StateOverride::with_state_root(state_root))
            .diff
            .apply_storage_change(address, index, slot, account_info);

        self.add_state_to_cache(modified_state, block_number);

        Ok(())
    }

    pub fn set_balance(
        &mut self,
        address: Address,
        balance: U256,
    ) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
        let mut modified_state = (*self.current_state()?).clone();
        let account_info = modified_state.modify_account(
            address,
            AccountModifierFn::new(Box::new(move |account_balance, _, _| {
                *account_balance = balance;
            })),
        )?;

        let state_root = modified_state.state_root()?;

        self.mem_pool.update(&modified_state)?;

        let block_number = self.blockchain.last_block_number();
        self.irregular_state
            .state_override_at_block_number(block_number)
            .or_insert_with(|| StateOverride::with_state_root(state_root))
            .diff
            .apply_account_change(address, account_info.clone());

        self.add_state_to_cache(modified_state, block_number);

        Ok(())
    }

    /// Sets the gas limit used for mining new blocks.
    pub fn set_block_gas_limit(
        &mut self,
        gas_limit: NonZeroU64,
    ) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
        let state = self.current_state()?;
        self.mem_pool
            .set_block_gas_limit(&*state, Some(gas_limit))
            .map_err(ProviderError::State)
    }

    pub fn set_code(
        &mut self,
        address: Address,
        code: Bytes,
    ) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
        let code = Bytecode::new_raw(code.clone());
        let irregular_code = code.clone();

        // We clone to automatically revert in case of subsequent errors.
        let mut modified_state = (*self.current_state()?).clone();
        let mut account_info = modified_state.modify_account(
            address,
            AccountModifierFn::new(Box::new(move |_, _, account_code| {
                *account_code = Some(code.clone());
            })),
        )?;

        // The code was stripped from the account, so we need to re-add it for the
        // irregular state.
        account_info.code = Some(irregular_code.clone());

        let state_root = modified_state.state_root()?;

        let block_number = self.blockchain.last_block_number();
        self.irregular_state
            .state_override_at_block_number(block_number)
            .or_insert_with(|| StateOverride::with_state_root(state_root))
            .diff
            .apply_account_change(address, account_info.clone());

        self.add_state_to_cache(modified_state, block_number);

        Ok(())
    }

    pub fn set_min_gas_price(
        &mut self,
        min_gas_price: u128,
    ) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
        if self.evm_spec_id() >= EvmSpecId::LONDON {
            return Err(ProviderError::SetMinGasPriceUnsupported);
        }

        self.min_gas_price = min_gas_price;

        Ok(())
    }

    /// Sets the next block's base fee per gas.
    pub fn set_next_block_base_fee_per_gas(
        &mut self,
        base_fee_per_gas: u128,
    ) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
        let hardfork = self.hardfork();
        let evm_spec_id: EvmSpecId = hardfork.clone().into();
        if evm_spec_id < EvmSpecId::LONDON {
            return Err(ProviderError::SetNextBlockBaseFeePerGasUnsupported { hardfork });
        }

        self.next_block_base_fee_per_gas = Some(base_fee_per_gas);

        Ok(())
    }

    /// Set the next block timestamp.
    pub fn set_next_block_timestamp(
        &mut self,
        timestamp: u64,
    ) -> Result<u64, ProviderErrorForChainSpec<ChainSpecT>> {
        let latest_block = self.blockchain.last_block()?;
        let latest_block_header = latest_block.block_header();

        match timestamp.cmp(&latest_block_header.timestamp) {
            Ordering::Less => Err(ProviderError::TimestampLowerThanPrevious {
                proposed: timestamp,
                previous: latest_block_header.timestamp,
            }),
            Ordering::Equal if !self.allow_blocks_with_same_timestamp => {
                Err(ProviderError::TimestampEqualsPrevious {
                    proposed: timestamp,
                })
            }
            Ordering::Equal | Ordering::Greater => {
                self.next_block_timestamp = Some(timestamp);
                Ok(timestamp)
            }
        }
    }

    /// Sets the next block's prevrandao.
    pub fn set_next_prev_randao(
        &mut self,
        prev_randao: B256,
    ) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
        let hardfork = self.hardfork();
        let evm_spec_id: EvmSpecId = hardfork.clone().into();
        if evm_spec_id < EvmSpecId::MERGE {
            return Err(ProviderError::SetNextPrevRandaoUnsupported { hardfork });
        }

        self.prev_randao_generator.set_next(prev_randao);

        Ok(())
    }

    pub fn set_nonce(
        &mut self,
        address: Address,
        nonce: u64,
    ) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
        if edr_mem_pool::has_transactions(&self.mem_pool) {
            return Err(ProviderError::SetAccountNonceWithPendingTransactions);
        }

        let previous_nonce = self
            .current_state()?
            .basic(address)?
            .map_or(0, |account| account.nonce);

        if nonce < previous_nonce {
            return Err(ProviderError::SetAccountNonceLowerThanCurrent {
                previous: previous_nonce,
                proposed: nonce,
            });
        }

        // We clone to automatically revert in case of subsequent errors.
        let mut modified_state = (*self.current_state()?).clone();
        let account_info = modified_state.modify_account(
            address,
            AccountModifierFn::new(Box::new(move |_, account_nonce, _| *account_nonce = nonce)),
        )?;

        let state_root = modified_state.state_root()?;

        self.mem_pool.update(&modified_state)?;

        let block_number = self.last_block_number();
        self.irregular_state
            .state_override_at_block_number(block_number)
            .or_insert_with(|| StateOverride::with_state_root(state_root))
            .diff
            .apply_account_change(address, account_info.clone());

        self.add_state_to_cache(modified_state, block_number);

        Ok(())
    }

    pub fn sign_transaction_request(
        &self,
        transaction_request: TransactionRequestAndSender<ChainSpecT::TransactionRequest>,
    ) -> Result<ChainSpecT::SignedTransaction, ProviderErrorForChainSpec<ChainSpecT>> {
        let TransactionRequestAndSender { request, sender } = transaction_request;

        if self.impersonated_accounts.contains(&sender) {
            let signed_transaction = request.fake_sign(sender);
            validate_transaction(
                signed_transaction,
                self.evm_spec_id(),
                self.transaction_execution_gas_bound(),
            )
            .map_err(ProviderError::TransactionCreationError)
        } else {
            let secret_key = self
                .local_accounts
                .get(&sender)
                .ok_or(ProviderError::UnknownAddress { address: sender })?;

            // SAFETY: We know the secret key belongs to the sender, as we retrieved it from
            // `local_accounts`.
            let signed_transaction =
                unsafe { request.sign_for_sender_unchecked(secret_key, sender) }?;

            validate_transaction(
                signed_transaction,
                self.evm_spec_id(),
                self.transaction_execution_gas_bound(),
            )
            .map_err(ProviderError::TransactionCreationError)
        }
    }

    pub fn total_difficulty_by_hash(
        &self,
        hash: &B256,
    ) -> Result<Option<U256>, ProviderErrorForChainSpec<ChainSpecT>> {
        self.blockchain
            .total_difficulty_by_hash(hash)
            .map_err(ProviderError::Blockchain)
    }

    /// Get a transaction by hash from the blockchain or from the mempool if
    /// it's not mined yet.
    pub fn transaction_by_hash(
        &self,
        hash: &B256,
    ) -> Result<
        Option<TransactionAndBlockForChainSpec<ChainSpecT>>,
        ProviderErrorForChainSpec<ChainSpecT>,
    > {
        let transaction = if let Some(tx) = self.mem_pool.transaction_by_hash(hash) {
            Some(TransactionAndBlock {
                transaction: tx.pending().clone(),
                block_data: None,
                is_pending: true,
            })
        } else if let Some(block) = self.blockchain.block_by_transaction_hash(hash)? {
            let tx_index_u64 = self
                .blockchain
                .receipt_by_transaction_hash(hash)?
                .expect("If the transaction was inserted in a block, it must have a receipt")
                .transaction_index();
            let tx_index =
                usize::try_from(tx_index_u64).expect("Indices cannot be larger than usize::MAX");

            let transaction = block
                .transactions()
                .get(tx_index)
                .expect("Transaction index must be valid, since it's from the receipt.")
                .clone();

            Some(TransactionAndBlock {
                transaction,
                block_data: Some(BlockDataForTransaction {
                    block,
                    transaction_index: tx_index_u64,
                }),
                is_pending: false,
            })
        } else {
            None
        };

        Ok(transaction)
    }

    pub fn transaction_receipt(
        &self,
        transaction_hash: &B256,
    ) -> Result<Option<Arc<ChainSpecT::Receipt>>, ProviderErrorForChainSpec<ChainSpecT>> {
        self.blockchain
            .receipt_by_transaction_hash(transaction_hash)
            .map_err(ProviderError::Blockchain)
    }

    /// Tries to add a transaction to the mempool and notifies subscribers about
    /// it.
    fn add_pending_transaction(
        &mut self,
        transaction: ChainSpecT::SignedTransaction,
    ) -> Result<B256, ProviderErrorForChainSpec<ChainSpecT>> {
        let transaction_hash = *transaction.transaction_hash();

        let state = self.current_state()?;
        // Handles validation
        self.mem_pool.add_transaction(&*state, transaction)?;

        self.notify_subscribers_about_pending_transaction(&transaction_hash);

        Ok(transaction_hash)
    }

    /// Retrieves the block number for the provided block spec, if it exists.
    fn block_number_by_block_spec(
        &self,
        block_spec: &BlockSpec,
    ) -> Result<Option<u64>, ProviderErrorForChainSpec<ChainSpecT>> {
        let block_number = match block_spec {
            BlockSpec::Number(number) => Some(*number),
            BlockSpec::Tag(BlockTag::Earliest) => Some(0),
            BlockSpec::Tag(tag @ (BlockTag::Finalized | BlockTag::Safe)) => {
                if self.evm_spec_id() >= EvmSpecId::MERGE {
                    Some(self.blockchain.last_block_number())
                } else {
                    return Err(ProviderError::InvalidBlockTag {
                        block_tag: *tag,
                        hardfork: self.hardfork(),
                    });
                }
            }
            BlockSpec::Tag(BlockTag::Latest) => Some(self.blockchain.last_block_number()),
            BlockSpec::Tag(BlockTag::Pending) => None,
            BlockSpec::Eip1898(Eip1898BlockSpec::Hash { block_hash, .. }) => {
                self.blockchain.block_by_hash(block_hash)?.map_or_else(
                    || {
                        Err(ProviderError::InvalidBlockNumberOrHash {
                            block_spec: block_spec.clone(),
                            latest_block_number: self.blockchain.last_block_number(),
                        })
                    },
                    |block| Ok(Some(block.block_header().number)),
                )?
            }
            BlockSpec::Eip1898(Eip1898BlockSpec::Number { block_number }) => Some(*block_number),
        };

        Ok(block_number)
    }

    /// Creates an [`EvmConfig`] with the provided chain id and transaction
    /// execution gas bound. `None` disables the bound.
    fn create_evm_config(
        &self,
        chain_id: u64,
        transaction_execution_gas_bound: Option<u64>,
    ) -> EvmConfig {
        EvmConfig {
            chain_id,
            disable_balance_check: false,
            disable_block_gas_limit: self.mem_pool.block_gas_limit().is_none(),
            disable_eip3607: true,
            disable_nonce_check: false,
            limit_contract_code_size: if self.allow_unlimited_contract_size {
                Some(usize::MAX)
            } else {
                None
            },
            // revm falls back to the spec's cap when `None`; `u64::MAX` disables it.
            transaction_execution_gas_bound: Some(
                transaction_execution_gas_bound.unwrap_or(u64::MAX),
            ),
        }
    }

    /// Creates a configuration, taking into account the hardfork at the
    /// provided `BlockSpec`.
    pub fn create_evm_config_at_block_spec(
        &self,
        block_spec: &BlockSpec,
    ) -> Result<CfgEnv<ChainSpecT::ProtocolHardfork>, ProviderErrorForChainSpec<ChainSpecT>> {
        let (evm_config, hardfork) = self.evm_config_and_hardfork_at_block_spec(block_spec)?;

        Ok(evm_config.to_cfg_env(hardfork))
    }

    /// Creates a configuration at the provided `BlockSpec` with the balance,
    /// nonce and block gas limit checks disabled, as used by `eth_call`,
    /// `eth_estimateGas` and `debug_traceCall`.
    fn create_evm_config_with_disabled_checks_at_block_spec(
        &self,
        block_spec: &BlockSpec,
    ) -> Result<CfgEnv<ChainSpecT::ProtocolHardfork>, ProviderErrorForChainSpec<ChainSpecT>> {
        let (evm_config, hardfork) = self.evm_config_and_hardfork_at_block_spec(block_spec)?;
        let evm_config = EvmConfig {
            disable_balance_check: true,
            disable_block_gas_limit: true,
            disable_nonce_check: true,
            ..evm_config
        };

        Ok(evm_config.to_cfg_env(hardfork))
    }

    fn evm_config_and_hardfork_at_block_spec(
        &self,
        block_spec: &BlockSpec,
    ) -> Result<(EvmConfig, ChainSpecT::ProtocolHardfork), ProviderErrorForChainSpec<ChainSpecT>>
    {
        let block_number = self.block_number_by_block_spec(block_spec)?;

        if let Some(block_number) = block_number {
            // Return a meaningful error if the block number is out of range.
            if block_number > self.blockchain.last_block_number() {
                return Err(ProviderError::InvalidBlockNumberOrHash {
                    block_spec: block_spec.clone(),
                    latest_block_number: self.blockchain.last_block_number(),
                });
            }
        }

        let hardfork = if let Some(block_number) = block_number {
            self.blockchain.spec_at_block_number(block_number)?
        } else {
            self.blockchain.hardfork()
        };

        let chain_id = if let Some(block_number) = block_number {
            self.blockchain.chain_id_at_block_number(block_number)?
        } else {
            self.blockchain.chain_id()
        };

        let transaction_execution_gas_bound =
            self.transaction_execution_gas_bound_at_hardfork(hardfork.clone());

        Ok((
            self.create_evm_config(chain_id, transaction_execution_gas_bound),
            hardfork,
        ))
    }

    /// Retrieves the hardfork at the provided block spec, if it exists.
    pub fn hardfork_at_block_spec(
        &self,
        block_spec: &BlockSpec,
    ) -> Result<ChainSpecT::ProtocolHardfork, ProviderErrorForChainSpec<ChainSpecT>> {
        let block_number = self.block_number_by_block_spec(block_spec)?;

        if let Some(block_number) = block_number {
            // Return a meaningful error if the block number is out of range.
            if block_number > self.blockchain.last_block_number() {
                return Err(ProviderError::InvalidBlockNumberOrHash {
                    block_spec: block_spec.clone(),
                    latest_block_number: self.blockchain.last_block_number(),
                });
            }

            self.blockchain
                .spec_at_block_number(block_number)
                .map_err(ProviderError::Blockchain)
        } else {
            Ok(self.blockchain.hardfork())
        }
    }

    fn current_state(
        &mut self,
    ) -> Result<Arc<Box<dyn DynState>>, ProviderErrorForChainSpec<ChainSpecT>> {
        self.get_or_compute_state(self.last_block_number())
    }

    fn get_or_compute_state(
        &mut self,
        block_number: u64,
    ) -> Result<Arc<Box<dyn DynState>>, ProviderErrorForChainSpec<ChainSpecT>> {
        if let Some(state_id) = self.block_number_to_state_id.get(&block_number) {
            // We cannot use `LruCache::try_get_or_insert`, because it needs &mut self, but
            // we would need &self in the callback to reference the blockchain.
            if let Some(state) = self.block_state_cache.get(state_id) {
                return Ok(state.clone());
            }
        };

        let state = self
            .blockchain
            .state_at_block_number(block_number, self.irregular_state.state_overrides())?;
        let state_id = self.add_state_to_cache(state, block_number);
        Ok(self
            .block_state_cache
            .get(&state_id)
            // State must exist, since we just inserted it, and we have exclusive access to
            // the cache due to &mut self.
            .expect("State must exist")
            .clone())
    }

    fn mine_and_commit_block_impl(
        &mut self,
        mine_fn: impl FnOnce(
            &mut ProviderData<ChainSpecT, TimerT>,
            &EvmConfig,
            HeaderOverrides<ChainSpecT::ProtocolHardfork>,
            EvmObserverConfig,
        ) -> Result<
            MineBlockResultAndStateWithMetadata<
                <ChainSpecT as GenesisBlockFactory>::LocalBlock,
                ChainSpecT::HaltReason,
            >,
            ProviderErrorForChainSpec<ChainSpecT>,
        >,
        mut options: HeaderOverrides<ChainSpecT::ProtocolHardfork>,
    ) -> Result<
        MineBlockResultWithMetadataForChainSpec<ChainSpecT>,
        ProviderErrorForChainSpec<ChainSpecT>,
    > {
        let (block_timestamp, new_offset) = self.next_block_timestamp(options.timestamp)?;
        options.timestamp = Some(block_timestamp);

        let result = self.mine_block(mine_fn, options)?;

        let block_and_total_difficulty = self
            .blockchain
            .insert_block(
                result.block_and_state.block,
                result.block_and_state.state_diff,
            )
            .map_err(ProviderError::Blockchain)?;

        self.mem_pool
            .update(&result.block_and_state.state)
            .map_err(ProviderError::MemPoolUpdate)?;

        if let Some(new_offset) = new_offset {
            self.block_time_offset_seconds = new_offset;
        }

        // Reset the next block base fee per gas upon successful execution
        self.next_block_base_fee_per_gas.take();

        // Reset next block time stamp
        self.next_block_timestamp.take();

        self.parent_beacon_block_root_generator.generate_next();
        self.prev_randao_generator.generate_next();

        self.notify_subscribers_about_mined_block(&block_and_total_difficulty)?;

        self.add_state_to_cache(
            result.block_and_state.state,
            block_and_total_difficulty.block.block_header().number,
        );

        Ok(MineBlockResultWithMetadata::new(
            block_and_total_difficulty.block,
            result.precompile_addresses,
            result.observed_data,
            result.block_and_state.transaction_results,
        ))
    }

    /// Mines a block using the provided options. If an option has not been
    /// specified, it will be set using the provider's configuration values.
    fn mine_block(
        &mut self,
        mine_fn: impl FnOnce(
            &mut ProviderData<ChainSpecT, TimerT>,
            &EvmConfig,
            HeaderOverrides<ChainSpecT::ProtocolHardfork>,
            EvmObserverConfig,
        ) -> Result<
            MineBlockResultAndStateWithMetadata<
                <ChainSpecT as GenesisBlockFactory>::LocalBlock,
                ChainSpecT::HaltReason,
            >,
            ProviderErrorForChainSpec<ChainSpecT>,
        >,
        mut options: HeaderOverrides<ChainSpecT::ProtocolHardfork>,
    ) -> Result<
        MineBlockResultAndStateWithMetadata<
            <ChainSpecT as GenesisBlockFactory>::LocalBlock,
            ChainSpecT::HaltReason,
        >,
        ProviderErrorForChainSpec<ChainSpecT>,
    > {
        options.base_fee = options.base_fee.or(self.next_block_base_fee_per_gas);
        options.beneficiary = Some(options.beneficiary.unwrap_or(self.beneficiary));
        if options.gas_limit.is_none() {
            options.gas_limit = Some(self.next_block_gas_limit()?);
        }

        let evm_config = self.create_evm_config(
            self.blockchain.chain_id(),
            self.transaction_execution_gas_bound(),
        );

        let evm_spec_id: EvmSpecId = self.blockchain.hardfork().into();
        if options.mix_hash.is_none() && evm_spec_id >= EvmSpecId::MERGE {
            options.mix_hash = Some(self.prev_randao_generator.next_value());
        }

        if evm_spec_id >= EvmSpecId::CANCUN {
            options.parent_beacon_block_root = options
                .parent_beacon_block_root
                .or_else(|| Some(self.parent_beacon_block_root_generator.next_value()));
        }

        let observer_config =
            evm_observer_config(&self.observability, self.contract_decoder.clone());

        let result = mine_fn(self, &evm_config, options, observer_config)?;

        if let Some(callback) = self.observability.on_collected_gas_report_fn.as_ref() {
            let mut contract_decoder = self.contract_decoder.write();

            let mut report = GasReport::default();
            for (transaction, execution_result, observed_data) in izip!(
                result.block_and_state.block.transactions().iter(),
                result.block_and_state.transaction_results.iter(),
                result.observed_data.iter()
            ) {
                match report.add(
                    &mut contract_decoder,
                    execution_result,
                    transaction.kind(),
                    transaction.data().clone(),
                    observed_data.execution_trace.as_call_trace_arena(),
                    &observed_data.address_to_executed_code,
                ) {
                    Ok(()) => (),
                    Err(GasReportCreationError::MissingCode { address }) =>
                        unreachable!(
                        "The code for all executed addresses should be available, as we pass the executed code to the contract decoder. Missing code: {address}"
                    ),
                };
            }

            callback(report).map_err(ProviderError::OnCollectedGasReportCallback)?;
        }

        Ok(result)
    }

    /// Get the timestamp for the next block.
    /// Ported from <https://github.com/NomicFoundation/hardhat/blob/b84baf2d9f5d3ea897c06e0ecd5e7084780d8b6c/packages/hardhat-core/src/internal/hardhat-network/provider/node.ts#L1942>
    fn next_block_timestamp(
        &self,
        timestamp: Option<u64>,
    ) -> Result<(u64, Option<i64>), ProviderErrorForChainSpec<ChainSpecT>> {
        let latest_block = self.blockchain.last_block()?;
        let latest_block_header = latest_block.block_header();

        let current_timestamp =
            i64::try_from(self.timer.since_epoch()).expect("timestamp too large");

        let (mut block_timestamp, mut new_offset) = if let Some(timestamp) = timestamp {
            timestamp.checked_sub(latest_block_header.timestamp).ok_or(
                ProviderError::TimestampLowerThanPrevious {
                    proposed: timestamp,
                    previous: latest_block_header.timestamp,
                },
            )?;

            let offset = i64::try_from(timestamp).expect("timestamp too large") - current_timestamp;
            (timestamp, Some(offset))
        } else if let Some(next_block_timestamp) = self.next_block_timestamp {
            let offset = i64::try_from(next_block_timestamp).expect("timestamp too large")
                - current_timestamp;

            (next_block_timestamp, Some(offset))
        } else {
            let next_timestamp = u64::try_from(current_timestamp + self.block_time_offset_seconds)
                .expect("timestamp must be positive");

            (next_timestamp, None)
        };

        let timestamp_needs_increase = block_timestamp == latest_block_header.timestamp
            && !self.allow_blocks_with_same_timestamp;
        if timestamp_needs_increase {
            block_timestamp += 1;
            if new_offset.is_none() {
                new_offset = Some(self.block_time_offset_seconds + 1);
            }
        }

        Ok((block_timestamp, new_offset))
    }

    fn validate_auto_mine_transaction(
        &mut self,
        transaction: &ChainSpecT::SignedTransaction,
    ) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
        let next_nonce = { self.account_next_nonce(transaction.caller())? };

        match transaction.nonce().cmp(&next_nonce) {
            Ordering::Less => {
                return Err(ProviderError::AutoMineNonceTooLow {
                    expected: next_nonce,
                    actual: transaction.nonce(),
                });
            }
            Ordering::Equal => (),
            Ordering::Greater => {
                return Err(ProviderError::AutoMineNonceTooHigh {
                    expected: next_nonce,
                    actual: transaction.nonce(),
                });
            }
        }

        let max_priority_fee_per_gas = transaction
            .max_priority_fee_per_gas()
            .unwrap_or_else(|| transaction.gas_price());

        if *max_priority_fee_per_gas < self.min_gas_price {
            return Err(ProviderError::AutoMinePriorityFeeTooLow {
                expected: self.min_gas_price,
                actual: *max_priority_fee_per_gas,
            });
        }

        if let Some(next_block_base_fee) = self.next_block_base_fee_per_gas()? {
            if let Some(max_fee_per_gas) = transaction.max_fee_per_gas() {
                if *max_fee_per_gas < next_block_base_fee {
                    return Err(ProviderError::AutoMineMaxFeePerGasTooLow {
                        expected: next_block_base_fee,
                        actual: *max_fee_per_gas,
                    });
                }
            } else {
                let gas_price = transaction.gas_price();
                if *gas_price < next_block_base_fee {
                    return Err(ProviderError::AutoMineGasPriceTooLow {
                        expected: next_block_base_fee,
                        actual: *gas_price,
                    });
                }
            }
        }

        Ok(())
    }
}

impl<ChainSpecT, TimerT> ProviderData<ChainSpecT, TimerT>
where
    ChainSpecT: SyncProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch,
{
    /// Returns the chain ID.
    pub fn chain_id(&self) -> u64 {
        self.blockchain.chain_id()
    }

    pub fn chain_id_at_block_spec(
        &self,
        block_spec: &BlockSpec,
    ) -> Result<u64, ProviderErrorForChainSpec<ChainSpecT>> {
        let block_number = self.block_number_by_block_spec(block_spec)?;

        let chain_id = if let Some(block_number) = block_number {
            // Return a meaningful error if the block number is out of range.
            if block_number > self.blockchain.last_block_number() {
                return Err(ProviderError::InvalidBlockNumberOrHash {
                    block_spec: block_spec.clone(),
                    latest_block_number: self.blockchain.last_block_number(),
                });
            }

            self.blockchain.chain_id_at_block_number(block_number)?
        } else {
            self.blockchain.chain_id()
        };

        Ok(chain_id)
    }

    /// Returns the local EVM's [`EvmSpecId`].
    pub fn evm_spec_id(&self) -> EvmSpecId {
        self.hardfork().into()
    }

    /// Returns the local hardfork.
    pub fn hardfork(&self) -> ChainSpecT::ProtocolHardfork {
        self.blockchain.hardfork()
    }

    /// Returns the last block in the blockchain.
    pub fn last_block(&self) -> Result<Arc<ChainSpecT::Block>, DynBlockchainError> {
        self.blockchain.last_block()
    }

    /// Returns the number of the last block in the blockchain.
    pub fn last_block_number(&self) -> u64 {
        self.blockchain.last_block_number()
    }

    /// Makes a snapshot of the instance's state and returns the snapshot ID.
    pub fn make_snapshot(&mut self) -> u64 {
        let id = self.next_snapshot_id;
        self.next_snapshot_id += 1;

        let snapshot = Snapshot {
            block_number: self.blockchain.last_block_number(),
            block_number_to_state_id: self.block_number_to_state_id.clone(),
            block_time_offset_seconds: self.block_time_offset_seconds,
            coinbase: self.beneficiary,
            irregular_state: self.irregular_state.clone(),
            mem_pool: self.mem_pool.clone(),
            next_block_base_fee_per_gas: self.next_block_base_fee_per_gas,
            next_block_timestamp: self.next_block_timestamp,
            parent_beacon_block_root_generator: self.parent_beacon_block_root_generator.clone(),
            prev_randao_generator: self.prev_randao_generator.clone(),
            time: Instant::now(),
        };
        self.snapshots.insert(id, snapshot);

        id
    }

    /// Calculates the next block's base fee per gas.
    pub fn next_block_base_fee_per_gas(&self) -> Result<Option<u128>, DynBlockchainError> {
        if self.evm_spec_id() < EvmSpecId::LONDON {
            return Ok(None);
        }

        self.next_block_base_fee_per_gas
            .map_or_else(
                || {
                    let last_block = self.last_block()?;
                    Ok(self.calculate_next_block_base_fee(last_block.block_header()))
                },
                Ok,
            )
            .map(Some)
    }

    /// Returns the gas limit of the next block to be mined: the block gas
    /// limit, or the parent's gas limit when the block gas limit is disabled.
    fn next_block_gas_limit(&self) -> Result<u64, DynBlockchainError> {
        match self.mem_pool.block_gas_limit() {
            Some(block_gas_limit) => Ok(block_gas_limit.get()),
            None => Ok(self.last_block()?.block_header().gas_limit),
        }
    }

    /// Calculates the next block's base fee per blob gas.
    pub fn next_block_base_fee_per_blob_gas(&self) -> Result<Option<u128>, DynBlockchainError> {
        if self.evm_spec_id() < EvmSpecId::CANCUN {
            return Ok(None);
        }

        let last_block = self.last_block()?;
        let base_fee = calculate_next_base_fee_per_blob_gas(
            last_block.block_header(),
            self.hardfork(),
            self.scheduled_blob_params(),
        );

        Ok(Some(base_fee))
    }

    /// Calculates the gas price for the next block.
    pub fn next_gas_price(&self) -> Result<u128, DynBlockchainError> {
        if let Some(next_block_base_fee_per_gas) = self.next_block_base_fee_per_gas()? {
            let suggested_priority_fee_per_gas = 1_000_000_000u128;
            Ok(next_block_base_fee_per_gas + suggested_priority_fee_per_gas)
        } else {
            // We return a hardcoded value for networks without EIP-1559
            Ok(8_000_000_000)
        }
    }

    fn calculate_next_block_base_fee(&self, header: &BlockHeader) -> u128 {
        ChainSpecT::next_base_fee_per_gas(
            header,
            self.hardfork(),
            &self.block_config.base_fee_params,
        )
    }
}

impl<ChainSpecT, TimerT> ProviderData<ChainSpecT, TimerT>
where
    ChainSpecT: SyncProviderSpec<
        TimerT,
        SignedTransaction: Default + TransactionValidation<ValidationError: PartialEq>,
    >,
    TimerT: Clone + TimeSinceEpoch,
{
    /// Returns the balance of the account corresponding to the provided address
    /// at the optionally specified [`BlockSpec`]. Otherwise uses the last
    /// block.
    pub fn balance(
        &mut self,
        address: Address,
        block_spec: Option<&BlockSpec>,
    ) -> Result<U256, ProviderErrorForChainSpec<ChainSpecT>> {
        self.execute_in_block_context::<Result<U256, ProviderErrorForChainSpec<ChainSpecT>>>(
            block_spec,
            move |_blockchain, _block, state| {
                Ok(state
                    .basic(address)?
                    .map_or(U256::ZERO, |account| account.balance))
            },
        )?
    }

    pub fn debug_trace_call(
        &mut self,
        transaction: ChainSpecT::SignedTransaction,
        block_spec: &BlockSpec,
        tracing_options: GethDebugTracingOptions,
    ) -> Result<DebugTraceResultWithCallTraces, ProviderErrorForChainSpec<ChainSpecT>> {
        let cfg_env = self.create_evm_config_with_disabled_checks_at_block_spec(block_spec)?;

        // Disable call overrides for `debug_traceCall`
        let observer_config = EvmObserverConfig {
            call_override: None,
            ..evm_observer_config(&self.observability, self.contract_decoder.clone())
        };
        let include_call_traces = observer_config.include_call_traces;

        let custom_precompiles = self.precompile_overrides.clone();

        let scheduled_blob_params = self.scheduled_blob_params().cloned();
        self.execute_in_block_context(Some(block_spec), move |blockchain, block, state| {
            let block_env = BlockEnvWithZeroBaseFee::new(ChainSpecT::BlockEnv::new_block_env(
                block.block_header(),
                cfg_env.spec.clone(),
                scheduled_blob_params.as_ref(),
            ));

            let DebugTracedExecution {
                observed_execution:
                    ObservedExecution {
                        execution,
                        observed,
                    },
                geth_trace,
            } = ChainSpecT::dry_run_debug_traced(
                blockchain,
                state.as_ref(),
                cfg_env,
                transaction,
                &block_env,
                &custom_precompiles,
                observer_config,
                DebugTraceRequest {
                    options: tracing_options,
                    context: None,
                },
            )
            .map_err(|error| match error {
                DebugTracedExecutionError::Transaction(error) => {
                    ProviderError::RunTransaction(error)
                }
                DebugTracedExecutionError::ObservedDataCollection(error) => {
                    ProviderError::from(error)
                }
                error => ProviderError::DebugTrace(
                    DebugTraceError::from_debug_traced_execution_error(error),
                ),
            })?;

            let execution_trace =
                observed.into_call_traces(include_call_traces, execution.result.is_success());

            Ok(DebugTraceResultWithCallTraces {
                result: geth_trace,
                execution_traces: execution_trace.into_iter().collect(),
            })
        })?
    }

    // Matches Hardhat implementation
    pub fn fee_history(
        &mut self,
        block_count: u64,
        newest_block_spec: &BlockSpec,
        percentiles: Vec<RewardPercentile>,
    ) -> Result<FeeHistoryResult, ProviderErrorForChainSpec<ChainSpecT>> {
        if self.evm_spec_id() < EvmSpecId::LONDON {
            return Err(ProviderError::UnmetHardfork {
                actual: self.evm_spec_id(),
                minimum: EvmSpecId::LONDON,
            });
        }

        let latest_block_number = self.last_block_number();
        let pending_block_number = latest_block_number + 1;
        let newest_block_number = self
            .block_by_block_spec(newest_block_spec)?
            // None if pending block
            .map_or(pending_block_number, |block| block.block_header().number);
        let oldest_block_number = if newest_block_number < block_count {
            0
        } else {
            newest_block_number - block_count + 1
        };
        let last_block_number = newest_block_number + 1;

        let pending_block = if last_block_number >= pending_block_number {
            let MineBlockResultAndStateWithMetadata {
                block_and_state: BuiltBlockAndState { block, .. },
                ..
            } = self.mine_pending_block()?;
            Some(block)
        } else {
            None
        };

        let mut result = FeeHistoryResult::new(oldest_block_number);

        let mut opt_reward = if percentiles.is_empty() {
            None
        } else {
            Some(Vec::default())
        };

        let range_includes_remote_blocks = self
            .fork_metadata
            .as_ref()
            .is_some_and(|metadata| oldest_block_number <= metadata.fork_block_number);

        if range_includes_remote_blocks {
            let last_remote_block = cmp::min(
                self.fork_metadata
                    .as_ref()
                    .expect("we checked that there is a fork")
                    .fork_block_number,
                last_block_number,
            );
            let remote_block_count = last_remote_block - oldest_block_number + 1;

            let rpc_client = self
                .rpc_client
                .as_ref()
                .expect("we checked that there is a fork");
            let FeeHistoryResult {
                oldest_block: _,
                base_fee_per_gas,
                gas_used_ratio,
                reward: remote_reward,
            } = tokio::task::block_in_place(|| {
                self.runtime_handle.block_on(rpc_client.fee_history(
                    remote_block_count,
                    newest_block_spec.clone(),
                    percentiles.clone(),
                ))
            })?;

            result.base_fee_per_gas = base_fee_per_gas;
            result.gas_used_ratio = gas_used_ratio;
            if let Some(reward) = opt_reward.as_mut()
                && let Some(remote_reward) = remote_reward
            {
                *reward = remote_reward;
            }
        }

        let first_local_block = if range_includes_remote_blocks {
            cmp::min(
                self.fork_metadata
                    .as_ref()
                    .expect("we checked that there is a fork")
                    .fork_block_number,
                last_block_number,
            ) + 1
        } else {
            oldest_block_number
        };

        for block_number in first_local_block..=last_block_number {
            if block_number < pending_block_number {
                let block = self
                    .blockchain
                    .block_by_number(block_number)?
                    .expect("Block must exist as i is at most the last block number");

                let header = block.block_header();
                result
                    .base_fee_per_gas
                    .push(header.base_fee_per_gas.unwrap_or(0));

                if block_number < last_block_number {
                    result
                        .gas_used_ratio
                        .push(gas_used_ratio(header.gas_used, header.gas_limit));

                    if let Some(reward) = opt_reward.as_mut() {
                        reward.push(compute_rewards::<ChainSpecT>(block.as_ref(), &percentiles)?);
                    }
                }
            } else if block_number == pending_block_number {
                let next_block_base_fee_per_gas = self
                    .next_block_base_fee_per_gas()?
                    .expect("We checked that EIP-1559 is active");
                result.base_fee_per_gas.push(next_block_base_fee_per_gas);

                if block_number < last_block_number {
                    let block = pending_block.as_ref().expect("We mined the pending block");
                    let header = block.block_header();
                    result
                        .gas_used_ratio
                        .push(gas_used_ratio(header.gas_used, header.gas_limit));

                    if let Some(reward) = opt_reward.as_mut() {
                        // We don't compute this for the pending block, as there's no
                        // effective miner fee yet.
                        reward.push(percentiles.iter().map(|_| U256::ZERO).collect());
                    }
                }
            } else if block_number == pending_block_number + 1 {
                let block = pending_block.as_ref().expect("We mined the pending block");
                result
                    .base_fee_per_gas
                    .push(self.calculate_next_block_base_fee(block.block_header()));
            }
        }

        if let Some(reward) = opt_reward {
            result.reward = Some(reward);
        }

        Ok(result)
    }

    pub fn get_code(
        &mut self,
        address: Address,
        block_spec: Option<&BlockSpec>,
    ) -> Result<Bytes, ProviderErrorForChainSpec<ChainSpecT>> {
        self.execute_in_block_context(block_spec, move |_blockchain, _block, state| {
            let code = state
                .basic(address)?
                .map_or(Ok(Bytes::new()), |account_info| {
                    state.code_by_hash(account_info.code_hash).map(|bytecode| {
                        // The `Bytecode` REVM struct pad the bytecode with 33 bytes of 0s for the
                        // `Checked` and `Analysed` variants. `Bytecode::original_bytes` returns
                        // unpadded version.
                        bytecode.original_bytes()
                    })
                })?;

            Ok(code)
        })?
    }

    pub fn get_proof(
        &mut self,
        address: Address,
        storage_keys: Vec<StorageKey>,
        block_spec: &BlockSpec,
    ) -> Result<EIP1186AccountProofResponse, ProviderErrorForChainSpec<ChainSpecT>> {
        self.execute_in_block_context::<Result<EIP1186AccountProofResponse, ProviderErrorForChainSpec<ChainSpecT>>>(
            Some(block_spec),
            move |_blockchain, _block, state| Ok(state.proof(address, storage_keys)?), )?
    }

    pub fn get_storage_at(
        &mut self,
        address: Address,
        index: U256,
        block_spec: Option<&BlockSpec>,
    ) -> Result<U256, ProviderErrorForChainSpec<ChainSpecT>> {
        self.execute_in_block_context::<Result<U256, ProviderErrorForChainSpec<ChainSpecT>>>(
            block_spec,
            move |_blockchain, _block, state| Ok(state.storage(address, index)?),
        )?
    }

    pub fn get_transaction_count(
        &mut self,
        address: Address,
        block_spec: Option<&BlockSpec>,
    ) -> Result<u64, ProviderErrorForChainSpec<ChainSpecT>> {
        self.execute_in_block_context::<Result<u64, ProviderErrorForChainSpec<ChainSpecT>>>(
            block_spec,
            move |_blockchain, _block, state| {
                let nonce = state
                    .basic(address)?
                    .map_or(0, |account_info| account_info.nonce);

                Ok(nonce)
            },
        )?
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    pub fn interval_mine(&mut self) -> Result<bool, ProviderErrorForChainSpec<ChainSpecT>> {
        let result = self.mine_and_commit_block(self.header_overrides())?;

        self.logger
            .log_interval_mined(&result)
            .map_err(ProviderError::Logger)?;

        Ok(true)
    }

    /// Mines a block with the provided options, using transactions in the
    /// mempool, and commits it to the blockchain.
    pub fn mine_and_commit_block(
        &mut self,
        options: HeaderOverrides<ChainSpecT::ProtocolHardfork>,
    ) -> Result<
        MineBlockResultWithMetadataForChainSpec<ChainSpecT>,
        ProviderErrorForChainSpec<ChainSpecT>,
    > {
        self.mine_and_commit_block_impl(Self::mine_block_with_mem_pool, options)
    }

    /// Mines `number_of_blocks` blocks with the provided `interval` between
    /// them.
    pub fn mine_and_commit_blocks(
        &mut self,
        number_of_blocks: u64,
        interval: u64,
    ) -> Result<
        Vec<MineBlockResultWithMetadataForChainSpec<ChainSpecT>>,
        ProviderErrorForChainSpec<ChainSpecT>,
    > {
        // There should be at least 2 blocks left for the reservation to work,
        // because we always mine a block after it. But here we use a bigger
        // number to err on the side of safety.
        const MINIMUM_RESERVABLE_BLOCKS: u64 = 6;

        if number_of_blocks == 0 {
            return Ok(Vec::new());
        }

        let mine_block_with_interval =
            |data: &mut ProviderData<ChainSpecT, TimerT>,
             mined_blocks: &mut Vec<MineBlockResultWithMetadataForChainSpec<ChainSpecT>>|
             -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
                let previous_timestamp = mined_blocks
                    .last()
                    .expect("at least one block was mined")
                    .block
                    .block_header()
                    .timestamp;

                let options = data.header_overrides_with_timestamp(previous_timestamp + interval);

                let mined_block = data.mine_and_commit_block(options)?;
                mined_blocks.push(mined_block);

                Ok(())
            };

        // Limit the pre-allocated capacity based on the minimum reservable number of
        // blocks to avoid too large allocations.
        let mut mined_blocks = Vec::with_capacity(
            usize::try_from(number_of_blocks.min(2 * MINIMUM_RESERVABLE_BLOCKS))
                .expect("number of blocks exceeds {u64::MAX}"),
        );

        // we always mine the first block, and we don't apply the interval for it
        mined_blocks.push(self.mine_and_commit_block(self.header_overrides())?);

        while u64::try_from(mined_blocks.len()).expect("usize cannot be larger than u128")
            < number_of_blocks
            && self.mem_pool.has_pending_transactions()
        {
            mine_block_with_interval(self, &mut mined_blocks)?;
        }

        // If there is at least one remaining block, we mine one. This way, we
        // guarantee that there's an empty block immediately before and after the
        // reservation. This makes the logging easier to get right.
        if u64::try_from(mined_blocks.len()).expect("usize cannot be larger than u128")
            < number_of_blocks
        {
            mine_block_with_interval(self, &mut mined_blocks)?;
        }

        let remaining_blocks = number_of_blocks
            - u64::try_from(mined_blocks.len()).expect("usize cannot be larger than u128");

        if remaining_blocks < MINIMUM_RESERVABLE_BLOCKS {
            for _ in 0..remaining_blocks {
                mine_block_with_interval(self, &mut mined_blocks)?;
            }
        } else {
            let current_state = (*self.current_state()?).clone();

            self.blockchain
                .reserve_blocks(&self.block_config, remaining_blocks - 1, interval)?;

            // Ensure there is a cache entry for the last reserved block, to avoid
            // recomputation
            self.add_state_to_cache(current_state, self.last_block_number());

            let previous_timestamp = self.blockchain.last_block()?.block_header().timestamp;
            let options = self.header_overrides_with_timestamp(previous_timestamp + interval);

            let mined_block = self.mine_and_commit_block(options)?;
            mined_blocks.push(mined_block);
        }

        mined_blocks.shrink_to_fit();

        Ok(mined_blocks)
    }

    /// Mines a pending block, without modifying any values.
    pub fn mine_pending_block(
        &mut self,
    ) -> Result<
        MineBlockResultAndStateWithMetadata<
            <ChainSpecT as GenesisBlockFactory>::LocalBlock,
            ChainSpecT::HaltReason,
        >,
        ProviderErrorForChainSpec<ChainSpecT>,
    > {
        let (block_timestamp, _new_offset) = self.next_block_timestamp(None)?;

        // Mining a pending block shouldn't affect the mix hash.
        self.mine_block(
            Self::mine_block_with_mem_pool,
            self.header_overrides_with_timestamp(block_timestamp),
        )
    }

    pub fn nonce(
        &mut self,
        address: &Address,
        block_spec: Option<&BlockSpec>,
        state_overrides: &StateOverrides,
    ) -> Result<u64, ProviderErrorForChainSpec<ChainSpecT>> {
        state_overrides
            .account_override(address)
            .and_then(|account_override| account_override.nonce)
            .map_or_else(
                || {
                    if matches!(block_spec, Some(BlockSpec::Tag(BlockTag::Pending))) {
                        self.account_next_nonce(address)
                    } else {
                        self.execute_in_block_context(
                            block_spec,
                            move |_blockchain, _block, state| {
                                let nonce =
                                    state.basic(*address)?.map_or(0, |account| account.nonce);

                                Ok(nonce)
                            },
                        )?
                    }
                },
                Ok,
            )
    }

    pub fn run_call(
        &mut self,
        transaction: ChainSpecT::SignedTransaction,
        block_spec: &BlockSpec,
        state_overrides: &StateOverrides,
    ) -> Result<CallResult<ChainSpecT::HaltReason>, ProviderErrorForChainSpec<ChainSpecT>> {
        let call_result = self.run_call_impl(transaction.clone(), block_spec, state_overrides)?;

        self.logger
            .log_call(&transaction, &call_result)
            .map_err(ProviderError::Logger)?;

        if self.bail_on_call_failure
            && let Some(failure) = TransactionFailure::from_execution_result::<ChainSpecT, TimerT>(
                &call_result.execution_result,
                None,
                &call_result.address_to_executed_code,
                &call_result.execution_trace,
                self.contract_decoder.as_ref(),
            )
        {
            return Err(ProviderError::TransactionFailed(Box::new(
                TransactionFailureWithCallTraces {
                    failure,
                    execution_traces: call_result
                        .into_call_traces(self.observability.include_call_traces)
                        .into_iter()
                        .collect(),
                },
            )));
        }

        Ok(call_result.into_call_result(self.observability.include_call_traces))
    }

    fn run_call_impl(
        &mut self,
        transaction: ChainSpecT::SignedTransaction,
        block_spec: &BlockSpec,
        state_overrides: &StateOverrides,
    ) -> Result<CallResultWithMetadata<ChainSpecT::HaltReason>, ProviderErrorForChainSpec<ChainSpecT>>
    {
        struct GasReportArgs {
            callback: Box<dyn SyncOnCollectedGasReportCallback>,
            kind: TxKind,
            input: Bytes,
        }

        let cfg_env = self.create_evm_config_with_disabled_checks_at_block_spec(block_spec)?;

        let custom_precompiles = self.precompile_overrides.clone();
        let observer_config =
            evm_observer_config(&self.observability, self.contract_decoder.clone());

        let gas_report_args =
            self.observability
                .on_collected_gas_report_fn
                .as_ref()
                .map(|callback| GasReportArgs {
                    callback: callback.clone(),
                    kind: transaction.kind(),
                    input: transaction.data().clone(),
                });

        let contract_decoder = Arc::clone(&self.contract_decoder);
        let scheduled_blob_params = self.scheduled_blob_params().cloned();

        self.execute_in_block_context(Some(block_spec), |blockchain, block, state| {
            let state_overrider = StateRefOverrider::new(state_overrides, state.as_ref());

            let block_env = ChainSpecT::BlockEnv::new_block_env(
                block.block_header(),
                cfg_env.spec.clone(),
                scheduled_blob_params.as_ref(),
            );
            let observed_execution = call::run_call::<ChainSpecT, _, _>(
                blockchain,
                block_env,
                state_overrider,
                cfg_env,
                transaction.clone(),
                &custom_precompiles,
                observer_config,
            )?;

            if let Some(GasReportArgs {
                callback,
                kind,
                input,
            }) = gas_report_args
            {
                let mut contract_decoder = contract_decoder.write();
                let gas_report = match GasReport::new(
                    &mut contract_decoder,
                    observed_execution.result(),
                    kind,
                    input.clone(),
                    observed_execution
                        .observed
                        .execution_trace
                        .as_call_trace_arena(),
                    &observed_execution.observed.address_to_executed_code,
                ) {
                    Ok(report) => report,
                    Err(GasReportCreationError::MissingCode { address }) => unreachable!(
                        "The code for all executed addresses should be available, as we pass the executed code to the contract decoder. Missing code: {address}"
                    ),
                };

                callback(gas_report).map_err(ProviderError::OnCollectedGasReportCallback)?;
            }

            Ok(observed_execution.into())
        })?
    }

    fn execute_in_block_context<T>(
        &mut self,
        block_spec: Option<&BlockSpec>,
        function: impl FnOnce(
            &dyn BlockHashByNumber<Error = DynBlockchainError>,
            &Arc<ChainSpecT::Block>,
            &Box<dyn DynState>,
        ) -> T,
    ) -> Result<T, ProviderErrorForChainSpec<ChainSpecT>> {
        let block = if let Some(block_spec) = block_spec {
            self.block_by_block_spec(block_spec)?
        } else {
            Some(self.blockchain.last_block()?)
        };

        if let Some(block) = block {
            let block_header = block.block_header();
            let block_number = block_header.number;

            let contextual_state = self.get_or_compute_state(block_number)?;

            Ok(function(&*self.blockchain, &block, &contextual_state))
        } else {
            // Block spec is pending
            let result = self.mine_pending_block()?;

            let blockchain =
                BlockchainWithPending::new(&*self.blockchain, result.block_and_state.block);

            let block: Arc<ChainSpecT::Block> = blockchain.last_block().clone().cast_arc_into();

            Ok(function(&blockchain, &block, &result.block_and_state.state))
        }
    }

    fn mine_block_with_mem_pool(
        &mut self,
        evm_config: &EvmConfig,
        options: HeaderOverrides<ChainSpecT::ProtocolHardfork>,
        observer_config: EvmObserverConfig,
    ) -> Result<
        MineBlockResultAndStateWithMetadata<
            <ChainSpecT as GenesisBlockFactory>::LocalBlock,
            ChainSpecT::HaltReason,
        >,
        ProviderErrorForChainSpec<ChainSpecT>,
    > {
        let state_to_be_modified = (*self.current_state()?).clone();

        let result = mine_block::<ChainSpecT, _>(
            self.blockchain.as_ref(),
            &self.block_config,
            state_to_be_modified,
            &self.mem_pool,
            evm_config,
            options,
            self.min_gas_price,
            self.mining_order,
            observer_config,
            &self.precompile_overrides,
        )?;

        Ok(result)
    }

    /// Mines a block with the provided transaction.
    fn mine_block_with_single_transaction(
        &mut self,
        evm_config: &EvmConfig,
        options: HeaderOverrides<ChainSpecT::ProtocolHardfork>,
        transaction: ChainSpecT::SignedTransaction,
        observer_config: EvmObserverConfig,
    ) -> Result<
        MineBlockResultAndStateWithMetadata<
            <ChainSpecT as GenesisBlockFactory>::LocalBlock,
            ChainSpecT::HaltReason,
        >,
        ProviderErrorForChainSpec<ChainSpecT>,
    > {
        let state_to_be_modified = (*self.current_state()?).clone();

        let result = mine_block_with_single_transaction::<ChainSpecT, _>(
            self.blockchain.as_ref(),
            &self.block_config,
            state_to_be_modified,
            transaction,
            evm_config,
            options,
            self.min_gas_price,
            observer_config,
            &self.precompile_overrides,
        )
        .map_err(|error| match error {
            MineTransactionError::BlockTransaction(
                BlockTransactionError::ObservedDataCollection(error),
            ) => ProviderError::from(error),
            error => error.into(),
        })?;

        Ok(result)
    }
}

impl<ChainSpecT, TimerT> ProviderData<ChainSpecT, TimerT>
where
    ChainSpecT: SyncProviderSpec<
        TimerT,
        SignedTransaction: Default
                               + TransactionType<Type: IsEip4844>
                               + TransactionValidation<ValidationError: PartialEq>,
    >,
    TimerT: Clone + TimeSinceEpoch,
{
    pub fn send_transaction(
        &mut self,
        transaction: ChainSpecT::SignedTransaction,
    ) -> Result<SendTransactionResultForChainSpec<ChainSpecT>, ProviderErrorForChainSpec<ChainSpecT>>
    {
        if transaction.transaction_type().is_eip4844() {
            if !self.is_auto_mining() || edr_mem_pool::has_transactions(&self.mem_pool) {
                return Err(ProviderError::BlobMemPoolUnsupported);
            }

            let transaction_hash = *transaction.transaction_hash();

            // Despite not adding the transaction to the mempool, we still notify
            // subscribers
            self.notify_subscribers_about_pending_transaction(&transaction_hash);

            let result = self.mine_and_commit_block_impl(
                move |provider, config, options, observer_config| {
                    provider.mine_block_with_single_transaction(
                        config,
                        options,
                        transaction,
                        observer_config,
                    )
                },
                self.header_overrides(),
            )?;

            return Ok(SendTransactionResult {
                transaction_hash,
                mining_results: vec![result],
            });
        }

        let snapshot_id = if self.is_auto_mining() {
            // This check guarantees that the sent transaction is a pending transaction,
            // meaning it can either be mined immediately or as part of a sequence of
            // transactions.
            self.validate_auto_mine_transaction(&transaction)?;

            Some(self.make_snapshot())
        } else {
            None
        };

        let transaction_hash = self
            .add_pending_transaction(transaction)
            .inspect_err(|_error| {
                if let Some(snapshot_id) = snapshot_id {
                    self.revert_to_snapshot(snapshot_id);
                }
            })?;

        // The mempool has a concept of pending and future transactions. Pending
        // transactions can be mined immediately while future transactions can
        // be mined once the account's next (pending) nonce becomes high enough.
        //
        // If automining, we mine all pending transactions, including the sent
        // transaction. We need to mine other transactions because it's possible that:
        //
        // 1. The user enabled automining after transactions were added to the mempool.
        // 2. Adding the sent transaction converted future transactions to pending
        //    transactions.
        let mut mining_results = Vec::new();
        snapshot_id
            .map(
                |snapshot_id| -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
                    // Mine blocks until the sent transaction is mined. We might need to mine
                    // multiple block due to the gas limit.
                    loop {
                        let result = self
                            .mine_and_commit_block(self.header_overrides())
                            .inspect_err(|_error| {
                                self.revert_to_snapshot(snapshot_id);
                            })?;

                        let mined_transaction = result.has_transaction(&transaction_hash);

                        mining_results.push(result);

                        if mined_transaction {
                            break;
                        }
                    }

                    // Mine all remaining pending transactions, if any. E.g. this can happen if:
                    // - the account corresponding to the sent transaction had future transactions
                    //   that became pending
                    // - the mine ordering is "priority" and the sent transaction has a higher
                    //   miner's tip than other pending transactions.
                    while self.mem_pool.has_pending_transactions() {
                        let result = self
                            .mine_and_commit_block(self.header_overrides())
                            .inspect_err(|_error| {
                                self.revert_to_snapshot(snapshot_id);
                            })?;

                        mining_results.push(result);
                    }

                    self.snapshots.remove(&snapshot_id);

                    Ok(())
                },
            )
            .transpose()?;

        Ok(SendTransactionResult {
            transaction_hash,
            mining_results,
        })
    }
}

impl<ChainSpecT, TimerT> ProviderData<ChainSpecT, TimerT>
where
    ChainSpecT: SyncProviderSpec<
        TimerT,
        SignedTransaction: Default + TransactionValidation<ValidationError: PartialEq>,
    >,
    TimerT: Clone + TimeSinceEpoch,
{
    #[cfg_attr(feature = "tracing", tracing::instrument(level = "trace", skip(self)))]
    pub fn debug_trace_transaction(
        &mut self,
        transaction_hash: &B256,
        tracing_options: GethDebugTracingOptions,
    ) -> Result<DebugTraceResultWithCallTraces, ProviderErrorForChainSpec<ChainSpecT>> {
        let block = self
            .blockchain
            .block_by_transaction_hash(transaction_hash)?
            .ok_or_else(|| ProviderError::InvalidTransactionHash(*transaction_hash))?;

        let header = block.block_header();

        let cfg_env = self.create_evm_config_at_block_spec(&BlockSpec::Number(header.number))?;

        let transactions =
            self.filter_unsupported_transaction_types(block.transactions(), transaction_hash)?;

        let prev_block_number = block.block_header().number - 1;
        let prev_block_spec = Some(BlockSpec::Number(prev_block_number));
        let observer_config = EvmObserverConfig {
            call_override: None,
            ..evm_observer_config(&self.observability, self.contract_decoder.clone())
        };

        let scheduled_blob_params = self.scheduled_blob_params().cloned();
        self.execute_in_block_context(
            prev_block_spec.as_ref(),
            |blockchain, _prev_block, state| {
                let block_env = ChainSpecT::BlockEnv::new_block_env(
                    header,
                    cfg_env.spec.clone(),
                    scheduled_blob_params.as_ref(),
                );

                debug_trace_transaction::<ChainSpecT>(
                    blockchain,
                    state.clone(),
                    cfg_env,
                    tracing_options,
                    block_env,
                    transactions,
                    transaction_hash,
                    observer_config,
                )
                .map_err(ProviderError::DebugTrace)
            },
        )?
    }

    /// Filters out transactions with unsupported types and returns the
    /// remaining transactions, if skipping is allowed. Otherwise returns
    /// an error.
    fn filter_unsupported_transaction_types(
        &self,
        transactions: &[ChainSpecT::SignedTransaction],
        transaction_hash: &B256,
    ) -> Result<Vec<ChainSpecT::SignedTransaction>, ProviderErrorForChainSpec<ChainSpecT>> {
        transactions
            .iter()
            .filter_map(|transaction| {
                if transaction.is_supported_transaction() {
                    Some(Ok(transaction.clone()))
                } else if *transaction.transaction_hash() == *transaction_hash {
                    Some(Err(
                        ProviderError::UnsupportedTransactionTypeForDebugTrace {
                            transaction_hash: *transaction_hash,
                            unsupported_transaction_type: transaction.transaction_type().into(),
                        },
                    ))
                } else if self.skip_unsupported_transaction_types {
                    None
                } else {
                    Some(Err(ProviderError::UnsupportedTransactionTypeInDebugTrace {
                        requested_transaction_hash: *transaction_hash,
                        unsupported_transaction_hash: *transaction.transaction_hash(),
                        unsupported_transaction_type: transaction.transaction_type().into(),
                    }))
                }
            })
            .collect::<Result<Vec<_>, _>>()
    }
}

impl<ChainSpecT, TimerT> ProviderData<ChainSpecT, TimerT>
where
    ChainSpecT: SyncProviderSpec<
        TimerT,
        SignedTransaction: Default
                               + TransactionMut
                               + TransactionValidation<ValidationError: PartialEq>,
    >,
    TimerT: Clone + TimeSinceEpoch,
{
    /// Estimate the gas cost of a transaction. Matches Hardhat behavior.
    pub fn estimate_gas(
        &mut self,
        transaction: ChainSpecT::SignedTransaction,
        block_spec: &BlockSpec,
    ) -> Result<EstimateGasResult, ProviderErrorForChainSpec<ChainSpecT>> {
        let cfg_env = self.create_evm_config_with_disabled_checks_at_block_spec(block_spec)?;
        // Minimum gas cost that is required for transaction to be included in
        // the target block, under that block's hardfork
        let spec_id: EvmSpecId = cfg_env.spec.clone().into();
        let minimum_cost = transaction::intrinsic_gas(&transaction, spec_id);

        let custom_precompiles = self.precompile_overrides.clone();
        let observer_config =
            evm_observer_config(&self.observability, self.contract_decoder.clone());

        let contract_decoder = Arc::clone(&self.contract_decoder);
        let scheduled_blob_params = self.scheduled_blob_params().cloned();
        let estimation_mode = self.gas_estimation_mode;

        self.execute_in_block_context(Some(block_spec), |blockchain, block, state| {
            let context = gas::GasCallContext {
                blockchain,
                cfg_env,
                custom_precompiles: &custom_precompiles,
                header: block.block_header(),
                scheduled_blob_params: scheduled_blob_params.as_ref(),
                state,
                transaction,
            };
            gas::estimate_gas::<TimerT, ChainSpecT>(
                &context,
                contract_decoder,
                minimum_cost,
                &observer_config,
                estimation_mode,
            )
        })?
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[repr(transparent)]
pub(crate) struct StateId(u64);

impl StateId {
    /// Increment the current state id and return the incremented id.
    fn increment(&mut self) -> Self {
        self.0 += 1;
        *self
    }
}

struct BlockchainAndState<ChainSpecT: BlockChainSpec> {
    blockchain: Box<dyn SyncBlockchainForChainSpec<ChainSpecT>>,
    block_config: BlockConfig<ChainSpecT::ProtocolHardfork>,
    fork_metadata: Option<ForkMetadata>,
    rpc_client: Option<Arc<EthRpcClientForChainSpec<ChainSpecT>>>,
    state: Box<dyn DynState>,
    irregular_state: IrregularState,
    prev_randao_generator: RandomHashGenerator,
    block_time_offset_seconds: i64,
    next_block_base_fee_per_gas: Option<u128>,
}

/// Returns the chain spec's configs with `chain_overrides` applied.
fn chain_configs_with_overrides<ChainSpecT: ProviderChainSpec>(
    config: &ProviderConfig<ChainSpecT::ProtocolHardfork>,
    chain_overrides: &HashMap<ChainId, ChainOverride<ChainSpecT::ProtocolHardfork>>,
) -> HashMap<ChainId, ChainConfig<ChainSpecT::ProtocolHardfork>> {
    let mut chain_configs = ChainSpecT::chain_configs().clone();
    for (chain_id, chain_override) in chain_overrides {
        chain_configs
            .entry(*chain_id)
            .and_modify(|chain_config| chain_config.apply_override(chain_override))
            .or_insert_with(|| ChainConfig {
                name: chain_override.name.clone(),
                hardfork_activations: chain_override
                    .hardfork_activation_overrides
                    .clone()
                    .unwrap_or_default(),
                base_fee_params: config
                    .base_fee_params
                    .clone()
                    .unwrap_or_else(|| ChainSpecT::default_base_fee_params().clone()),
                bpo_hardfork_schedule: None,
            });
    }
    chain_configs
}

fn create_forked_blockchain_and_state<
    ChainSpecT: SyncProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch,
>(
    runtime: runtime::Handle,
    config: &ProviderConfig<ChainSpecT::ProtocolHardfork>,
    timer: &TimerT,
    fork_config: &ForkConfig<ChainSpecT::ProtocolHardfork>,
) -> Result<BlockchainAndState<ChainSpecT>, CreationErrorForChainSpec<ChainSpecT>> {
    let prev_randao_generator = RandomHashGenerator::with_seed(edr_defaults::MIX_HASH_SEED);

    let state_root_generator = Arc::new(parking_lot::Mutex::new(RandomHashGenerator::with_seed(
        edr_defaults::STATE_ROOT_HASH_SEED,
    )));

    let http_headers = fork_config
        .http_headers
        .as_ref()
        .map(|headers| HeaderMap::try_from(headers).map_err(CreationError::InvalidHttpHeaders))
        .transpose()?;

    let rpc_client = Arc::new(EthRpcClient::<
        ChainSpecT,
        ChainSpecT::RpcReceipt,
        ChainSpecT::RpcTransaction,
    >::new(
        &fork_config.url,
        fork_config.cache_dir.clone(),
        http_headers.clone(),
    )?);

    let chain_configs =
        chain_configs_with_overrides::<ChainSpecT>(config, &fork_config.chain_overrides);

    let (blockchain, mut irregular_state) = tokio::task::block_in_place(
        || -> Result<_, ForkedCreationError<ChainSpecT::ProtocolHardfork>> {
            let mut irregular_state = IrregularState::default();
            let blockchain = runtime.block_on(ForkedBlockchainForChainSpec::<ChainSpecT>::new(
                config.hardfork.clone(),
                runtime.clone(),
                rpc_client.clone(),
                &mut irregular_state,
                state_root_generator.clone(),
                &chain_configs,
                fork_config.block_number,
                Some(config.chain_id),
            ))?;

            Ok((blockchain, irregular_state))
        },
    )?;

    let block_config = block_config::<ChainSpecT>(config, blockchain.remote_chain_config());

    let fork_block_number = blockchain.last_block_number();

    if !config.genesis_state.is_empty() {
        let genesis_addresses = config.genesis_state.keys().cloned().collect::<Vec<_>>();
        let genesis_account_infos = tokio::task::block_in_place(|| {
            runtime.block_on(rpc_client.get_account_infos(
                &genesis_addresses,
                Some(BlockSpec::Number(fork_block_number)),
            ))
        })?;

        let genesis_state: EvmState = config
            .genesis_state
            .iter()
            .zip(genesis_account_infos)
            .map(|((address, account_override), remote_account)| {
                let (code, code_hash) = account_override.code.as_ref().map_or(
                    (remote_account.code, remote_account.code_hash),
                    |code| {
                        let code_hash = code.hash_slow();
                        (Some(code.clone()), code_hash)
                    },
                );

                let info = AccountInfo {
                    balance: account_override.balance.unwrap_or(remote_account.balance),
                    nonce: account_override.nonce.unwrap_or(remote_account.nonce),
                    code_hash,
                    code,
                    account_id: None,
                };

                // TODO: Add support for overriding the storage
                // TODO: https://github.com/NomicFoundation/edr/issues/911
                if account_override.storage.is_some() {
                    return Err(ForkedCreationError::StorageOverridesUnsupported);
                }

                let mut account = Account::from(info);
                // TODO: Add support for overriding the storage
                // TODO: https://github.com/NomicFoundation/edr/issues/911
                account.status = AccountStatus::Created | AccountStatus::Touched;

                Ok((*address, account))
            })
            .collect::<Result<_, _>>()?;

        irregular_state
            .state_override_at_block_number(fork_block_number)
            .and_modify(|state_override| {
                // No need to update the state_root, as it could only have been created by the
                // `ForkedBlockchain` constructor.
                state_override.diff.apply_diff(genesis_state.clone());
            })
            .or_insert_with(|| {
                let state_root = state_root_generator.lock().next_value();

                StateOverride {
                    diff: StateDiff::from(genesis_state),
                    state_root,
                }
            });
    }

    let state = blockchain
        .state_at_block_number(fork_block_number, irregular_state.state_overrides())
        .expect("Fork state must exist");

    let block_time_offset_seconds = {
        let fork_block_timestamp = UNIX_EPOCH
            + Duration::from_secs(
                blockchain
                    .last_block()
                    .map_err(DynBlockchainError::new)?
                    .block_header()
                    .timestamp,
            );

        let elapsed = match timer.since(fork_block_timestamp) {
            Ok(elapsed) => -i128::from(elapsed),
            Err(forward_drift) => i128::from(forward_drift.duration().as_secs()),
        };

        elapsed
            .try_into()
            .expect("Elapsed time since fork block must be representable as i64")
    };

    let evm_spec_id: EvmSpecId = config.hardfork.clone().into();
    let next_block_base_fee_per_gas = if evm_spec_id >= EvmSpecId::LONDON {
        if let Some(base_fee) = config.initial_base_fee_per_gas {
            Some(base_fee)
        } else {
            let previous_base_fee = blockchain
                .last_block()
                .map_err(DynBlockchainError::new)?
                .block_header()
                .base_fee_per_gas;

            if previous_base_fee.is_none() {
                Some(DEFAULT_INITIAL_BASE_FEE_PER_GAS)
            } else {
                None
            }
        }
    } else {
        None
    };

    Ok(BlockchainAndState {
        fork_metadata: Some(ForkMetadata {
            chain_id: blockchain.remote_chain_id(),
            fork_block_number,
            fork_block_hash: *blockchain
                .block_by_number(fork_block_number)
                .map_err(DynBlockchainError::new)?
                .expect("Fork block must exist")
                .block_hash(),
        }),
        rpc_client: Some(rpc_client),
        blockchain: Box::new(DynBlockchain::new(blockchain)),
        block_config,
        state: Box::new(state),
        irregular_state,
        prev_randao_generator,
        block_time_offset_seconds,
        next_block_base_fee_per_gas,
    })
}

/// Builds the config for new blocks, following the protocol parameters of
/// `chain_config`, if any.
fn block_config<ChainSpecT: ProviderChainSpec>(
    config: &ProviderConfig<ChainSpecT::ProtocolHardfork>,
    chain_config: Option<&ChainConfig<ChainSpecT::ProtocolHardfork>>,
) -> BlockConfig<ChainSpecT::ProtocolHardfork> {
    let base_fee_params = config.base_fee_params.clone().unwrap_or_else(|| {
        chain_config.map_or_else(
            || ChainSpecT::default_base_fee_params().clone(),
            |chain_config| chain_config.base_fee_params.clone(),
        )
    });

    let scheduled_blob_params =
        chain_config.and_then(|chain_config| chain_config.bpo_hardfork_schedule.clone());

    BlockConfig {
        base_fee_params,
        default_difficulty_fn: ChainSpecT::default_block_difficulty,
        hardfork: config.hardfork.clone(),
        scheduled_blob_params,
    }
}

fn create_local_blockchain_and_state<
    ChainSpecT: SyncProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch,
>(
    config: &ProviderConfig<ChainSpecT::ProtocolHardfork>,
    timer: &TimerT,
    local_config: &LocalConfig,
) -> Result<BlockchainAndState<ChainSpecT>, CreationErrorForChainSpec<ChainSpecT>> {
    let mut prev_randao_generator = RandomHashGenerator::with_seed(edr_defaults::MIX_HASH_SEED);
    let evm_spec_id: EvmSpecId = config.hardfork.clone().into();
    let mix_hash = if evm_spec_id >= EvmSpecId::MERGE {
        Some(prev_randao_generator.generate_next())
    } else {
        None
    };

    let genesis_state: EvmState = config
        .genesis_state
        .iter()
        .map(|(address, account_override)| {
            let code_hash = account_override
                .code
                .as_ref()
                .map_or(KECCAK_EMPTY, Bytecode::hash_slow);

            let info = AccountInfo {
                balance: account_override.balance.unwrap_or(U256::ZERO),
                nonce: account_override.nonce.unwrap_or(0),
                code_hash,
                code: account_override.code.clone(),
                account_id: None,
            };

            let mut account = Account::from(info);
            account.storage = account_override
                .storage
                .clone()
                .unwrap_or(HashMap::default());
            account.status = AccountStatus::Created | AccountStatus::Touched;

            (*address, account)
        })
        .collect();

    let block_config =
        block_config::<ChainSpecT>(config, ChainSpecT::chain_configs().get(&config.chain_id));

    let genesis_diff = StateDiff::from(genesis_state);
    let genesis_timestamp = if let Some(initial_time) = local_config.genesis_block_time {
        Some(
            initial_time
                .duration_since(UNIX_EPOCH)
                .map_err(|_error| CreationError::InvalidInitialDate(initial_time))?
                .as_secs(),
        )
    } else {
        None
    };

    let genesis_block = ChainSpecT::genesis_block(
        genesis_diff.clone(),
        &block_config,
        GenesisBlockOptions {
            extra_data: None,
            withdrawals_root: None,
            gas_limit: Some(local_config.genesis_block_gas_limit.get()),
            timestamp: genesis_timestamp,
            mix_hash,
            base_fee: config.initial_base_fee_per_gas,
            base_fee_params: config.base_fee_params.clone(),
            blob_gas: local_config.genesis_blob_gas.clone(),
        },
    )
    .map_err(CreationError::LocalBlockchainCreation)?;

    let blockchain = LocalBlockchainForChainSpec::<ChainSpecT>::new(
        genesis_block,
        genesis_diff,
        config.chain_id,
        block_config.hardfork.clone(),
    )
    .map_err(CreationError::InvalidGenesisBlock)?;

    let irregular_state = IrregularState::default();
    let state = blockchain
        .state_at_block_number(0, irregular_state.state_overrides())
        .expect("Genesis state must exist");

    let block_time_offset_seconds = genesis_timestamp.map_or(0i64, |genesis_timestamp| {
        let genesis_timestamp = i64::try_from(genesis_timestamp)
            .expect("genesis timestamp must be representable as i64");

        let current_timestamp = i64::try_from(timer.since_epoch())
            .expect("Current timestamp must be representable as i64");

        genesis_timestamp - current_timestamp
    });

    Ok(BlockchainAndState {
        fork_metadata: None,
        rpc_client: None,
        blockchain: Box::new(DynBlockchain::new(blockchain)),
        block_config,
        state,
        irregular_state,
        block_time_offset_seconds,
        prev_randao_generator,
        // For local blockchain the initial base fee per gas config option is incorporated as
        // part of the genesis block.
        next_block_base_fee_per_gas: None,
    })
}

fn create_blockchain_and_state<
    ChainSpecT: SyncProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch,
>(
    runtime: runtime::Handle,
    config: &ProviderConfig<ChainSpecT::ProtocolHardfork>,
    timer: &TimerT,
) -> Result<BlockchainAndState<ChainSpecT>, CreationErrorForChainSpec<ChainSpecT>> {
    match &config.network {
        NetworkConfig::Fork(fork_config) => {
            create_forked_blockchain_and_state(runtime, config, timer, fork_config)
        }
        NetworkConfig::Local(local_config) => {
            create_local_blockchain_and_state(config, timer, local_config)
        }
    }
}

fn get_skip_unsupported_transaction_types_from_env() -> bool {
    std::env::var(EDR_UNSAFE_SKIP_UNSUPPORTED_TRANSACTION_TYPES)
        .map_or(DEFAULT_SKIP_UNSUPPORTED_TRANSACTION_TYPES, |s| s == "true")
}

fn get_max_cached_states_from_env<
    ChainSpecT: ProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch,
>() -> Result<NonZeroUsize, CreationErrorForChainSpec<ChainSpecT>> {
    std::env::var(EDR_MAX_CACHED_STATES_ENV_VAR).map_or_else(
        |err| match err {
            std::env::VarError::NotPresent => {
                Ok(NonZeroUsize::new(DEFAULT_MAX_CACHED_STATES).expect("constant is non-zero"))
            }
            std::env::VarError::NotUnicode(s) => Err(CreationError::InvalidMaxCachedStates(s)),
        },
        |s| {
            s.parse()
                .map_err(|_err| CreationError::InvalidMaxCachedStates(s.into()))
        },
    )
}

#[cfg(test)]
mod tests {
    use anyhow::Context;
    use edr_block_miner::MineOrdering;
    use edr_chain_l1::L1ChainSpec;
    use edr_primitives::hex;
    use serde_json::json;

    use super::*;
    use crate::test_utils::{create_test_config, one_ether, ProviderTestFixture};

    /// A call to a deployed contract whose `f()` does `console.log("hello")`.
    struct ConsoleLogTransaction {
        transaction: TransactionRequestAndSender<edr_chain_l1::L1TransactionRequest>,
        expected_call_data: Bytes,
    }

    /// Deploys a contract whose `f()` logs `"hello"` and returns an unsent call
    /// to it.
    fn deploy_console_log_contract<TimerT: Clone + TimeSinceEpoch>(
        provider_data: &mut ProviderData<L1ChainSpec, TimerT>,
    ) -> anyhow::Result<ConsoleLogTransaction> {
        // Compiled with solc 0.8.17, without optimizations
        /*
        // SPDX-License-Identifier: MIT
        pragma solidity ^0.8.0;

        import "hardhat/console.sol";

        contract Foo {
          function f() public pure {
            console.log("hello");
          }
        }
        */
        let byte_code = hex::decode(
            "608060405234801561001057600080fd5b5061027a806100206000396000f3fe608060405234801561001057600080fd5b506004361061002b5760003560e01c806326121ff014610030575b600080fd5b61003861003a565b005b6100786040518060400160405280600581526020017f68656c6c6f00000000000000000000000000000000000000000000000000000081525061007a565b565b6101108160405160240161008e91906101f3565b6040516020818303038152906040527f41304fac000000000000000000000000000000000000000000000000000000007bffffffffffffffffffffffffffffffffffffffffffffffffffffffff19166020820180517bffffffffffffffffffffffffffffffffffffffffffffffffffffffff8381831617835250505050610113565b50565b61012a8161012261012d61014e565b63ffffffff16565b50565b60006a636f6e736f6c652e6c6f679050600080835160208501845afa505050565b610159819050919050565b610161610215565b565b600081519050919050565b600082825260208201905092915050565b60005b8381101561019d578082015181840152602081019050610182565b60008484015250505050565b6000601f19601f8301169050919050565b60006101c582610163565b6101cf818561016e565b93506101df81856020860161017f565b6101e8816101a9565b840191505092915050565b6000602082019050818103600083015261020d81846101ba565b905092915050565b7f4e487b7100000000000000000000000000000000000000000000000000000000600052605160045260246000fdfea26469706673582212201e965281cb15cf946ada70867e2acb07debad82404e574500944a7b3e0b799ac64736f6c63430008110033",
        )?;

        let deploy_tx =
            edr_chain_l1::L1TransactionRequest::Eip1559(edr_chain_l1::request::Eip1559 {
                kind: TxKind::Create,
                gas_limit: 10_000_000,
                value: U256::ZERO,
                input: byte_code.into(),
                nonce: 0,
                max_priority_fee_per_gas: 42_000_000_000_u128,
                chain_id: provider_data.chain_id(),
                max_fee_per_gas: 42_000_000_000_u128,
                access_list: vec![],
            });

        let sender = *provider_data
            .accounts()
            .next()
            .context("should have accounts")?;

        let signed_transaction =
            provider_data.sign_transaction_request(TransactionRequestAndSender {
                request: deploy_tx,
                sender,
            })?;

        let deploy_tx_hash = provider_data
            .send_transaction(signed_transaction)?
            .transaction_hash;

        let deploy_receipt = provider_data
            .transaction_receipt(&deploy_tx_hash)?
            .context("deploy receipt should exist")?;
        let contract_address = deploy_receipt
            .contract_address
            .context("contract address should exist")?;

        // Call f()
        let call_data = hex::decode("26121ff0")?;

        // Expected call data for `console.log("hello")`
        let expected_call_data = hex::decode("41304fac0000000000000000000000000000000000000000000000000000000000000020000000000000000000000000000000000000000000000000000000000000000568656c6c6f000000000000000000000000000000000000000000000000000000")?.into();

        let transaction_request =
            edr_chain_l1::L1TransactionRequest::Eip1559(edr_chain_l1::request::Eip1559 {
                kind: TxKind::Call(contract_address),
                gas_limit: 10_000_000,
                value: U256::ZERO,
                input: call_data.into(),
                nonce: 1,
                max_priority_fee_per_gas: 42_000_000_000_u128,
                chain_id: provider_data.chain_id(),
                max_fee_per_gas: 42_000_000_000_u128,
                access_list: vec![],
            });

        Ok(ConsoleLogTransaction {
            transaction: TransactionRequestAndSender {
                request: transaction_request,
                sender,
            },
            expected_call_data,
        })
    }

    /// Every call signals a restart, including one that sets the configuration
    /// that is already in place.
    #[test]
    fn set_interval_config_always_signals_a_restart() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;
        let data = &mut fixture.provider_data;

        assert!(!data.take_interval_reconfigured());

        let interval = IntervalConfig::Fixed(NonZeroU64::new(100).expect("non-zero"));

        data.set_interval_config(Some(interval.clone()));
        assert!(data.take_interval_reconfigured());
        assert!(
            !data.take_interval_reconfigured(),
            "the signal is taken once"
        );

        data.set_interval_config(Some(interval));
        assert!(data.take_interval_reconfigured());

        data.set_interval_config(None);
        assert!(data.take_interval_reconfigured());

        Ok(())
    }

    #[test]
    fn test_local_account_balance() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let account = *fixture
            .provider_data
            .local_accounts
            .keys()
            .next()
            .expect("there are local accounts");

        let last_block_number = fixture.provider_data.last_block_number();
        let block_spec = BlockSpec::Number(last_block_number);

        let balance = fixture.provider_data.balance(account, Some(&block_spec))?;

        assert_eq!(balance, one_ether());

        Ok(())
    }

    #[cfg(feature = "test-remote")]
    #[test]
    fn test_local_account_balance_forked() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_forked(None)?;

        let account = *fixture
            .provider_data
            .local_accounts
            .keys()
            .next()
            .expect("there are local accounts");

        let last_block_number = fixture.provider_data.last_block_number();
        let block_spec = BlockSpec::Number(last_block_number);

        let balance = fixture.provider_data.balance(account, Some(&block_spec))?;

        assert_eq!(balance, one_ether());

        Ok(())
    }

    #[test]
    fn test_sign_transaction_request() -> anyhow::Result<()> {
        let fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let transaction = fixture.signed_dummy_transaction(0, None)?;
        let recovered_address = transaction.caller();

        assert!(fixture
            .provider_data
            .local_accounts
            .contains_key(recovered_address));

        Ok(())
    }

    #[test]
    fn test_sign_transaction_request_impersonated_account() -> anyhow::Result<()> {
        let fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let transaction = fixture.impersonated_dummy_transaction()?;

        assert_eq!(transaction.caller(), &fixture.impersonated_account);

        Ok(())
    }

    fn test_add_pending_transaction(
        fixture: &mut ProviderTestFixture<L1ChainSpec>,
        transaction: edr_chain_l1::L1SignedTransaction,
    ) -> anyhow::Result<()> {
        let filter_id = fixture
            .provider_data
            .add_pending_transaction_filter::<false>();

        let transaction_hash = fixture.provider_data.add_pending_transaction(transaction)?;

        assert!(fixture
            .provider_data
            .mem_pool
            .transaction_by_hash(&transaction_hash)
            .is_some());

        match fixture
            .provider_data
            .get_filter_changes(&filter_id)
            .unwrap()
        {
            FilteredEvents::NewPendingTransactions(hashes) => {
                assert!(hashes.contains(&transaction_hash));
            }
            _ => panic!("expected pending transaction"),
        };

        assert!(fixture.provider_data.mem_pool.has_pending_transactions());

        Ok(())
    }

    #[test]
    fn add_pending_transaction() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;
        let transaction = fixture.signed_dummy_transaction(0, None)?;

        test_add_pending_transaction(&mut fixture, transaction)
    }

    #[test]
    fn add_pending_transaction_from_impersonated_account() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;
        let transaction = fixture.impersonated_dummy_transaction()?;

        test_add_pending_transaction(&mut fixture, transaction)
    }

    #[test]
    fn block_by_block_spec_earliest() -> anyhow::Result<()> {
        let fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let block_spec = BlockSpec::Tag(BlockTag::Earliest);

        let block = fixture
            .provider_data
            .block_by_block_spec(&block_spec)?
            .context("block should exist")?;

        assert_eq!(block.block_header().number, 0);

        Ok(())
    }

    #[test]
    fn block_by_block_spec_finalized_safe_latest() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        // Mine a block to make sure we're not getting the genesis block
        fixture
            .provider_data
            .mine_and_commit_block(HeaderOverrides::default())?;
        let last_block_number = fixture.provider_data.last_block_number();
        // Sanity check
        assert!(last_block_number > 0);

        let block_tags = vec![BlockTag::Finalized, BlockTag::Safe, BlockTag::Latest];
        for tag in block_tags {
            let block_spec = BlockSpec::Tag(tag);

            let block = fixture
                .provider_data
                .block_by_block_spec(&block_spec)?
                .context("block should exist")?;

            assert_eq!(block.block_header().number, last_block_number);
        }

        Ok(())
    }

    #[test]
    fn block_by_block_spec_pending() -> anyhow::Result<()> {
        let fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let block_spec = BlockSpec::Tag(BlockTag::Pending);

        let block = fixture.provider_data.block_by_block_spec(&block_spec)?;

        assert!(block.is_none());

        Ok(())
    }

    // Make sure executing a transaction in a pending block context doesn't panic.
    #[test]
    fn execute_in_block_context_pending() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let block_spec = Some(BlockSpec::Tag(BlockTag::Pending));

        let mut value = 0;
        let _ =
            fixture
                .provider_data
                .execute_in_block_context(block_spec.as_ref(), |_, _, _| {
                    value += 1;
                    Ok::<(), ProviderErrorForChainSpec<L1ChainSpec>>(())
                })?;

        assert_eq!(value, 1);

        Ok(())
    }

    #[test]
    fn chain_id() -> anyhow::Result<()> {
        let fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let chain_id = fixture.provider_data.chain_id();
        assert_eq!(chain_id, fixture.config.chain_id);

        Ok(())
    }

    #[cfg(feature = "test-remote")]
    #[test]
    fn chain_id_fork_mode() -> anyhow::Result<()> {
        let fixture = ProviderTestFixture::<L1ChainSpec>::new_forked(None)?;

        let chain_id = fixture.provider_data.chain_id();
        assert_eq!(chain_id, fixture.config.chain_id);

        let chain_id_at_block = fixture
            .provider_data
            .chain_id_at_block_spec(&BlockSpec::Number(1))?;
        assert_eq!(chain_id_at_block, 1);

        Ok(())
    }

    #[cfg(feature = "test-remote")]
    #[test]
    fn fork_metadata_fork_mode() -> anyhow::Result<()> {
        let fixture = ProviderTestFixture::<L1ChainSpec>::new_forked(None)?;

        let fork_metadata = fixture
            .provider_data
            .fork_metadata()
            .expect("fork metadata should exist");
        assert_eq!(fork_metadata.chain_id, 1);

        Ok(())
    }

    #[test]
    fn console_log_mine_block() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;
        let ConsoleLogTransaction {
            transaction,
            expected_call_data,
        } = deploy_console_log_contract(&mut fixture.provider_data)?;

        let signed_transaction = fixture
            .provider_data
            .sign_transaction_request(transaction)?;

        fixture.provider_data.set_auto_mining(false);
        fixture.provider_data.send_transaction(signed_transaction)?;
        let (block_timestamp, _) = fixture.provider_data.next_block_timestamp(None)?;
        let prevrandao = fixture.provider_data.prev_randao_generator.next_value();
        let result = fixture.provider_data.mine_block(
            ProviderData::mine_block_with_mem_pool,
            HeaderOverrides {
                mix_hash: Some(prevrandao),
                ..fixture
                    .provider_data
                    .header_overrides_with_timestamp(block_timestamp)
            },
        )?;

        assert_eq!(result.observed_data.len(), 1);
        let console_log_inputs = result
            .observed_data
            .into_iter()
            .next()
            .expect("There should be a transaction")
            .encoded_console_logs;

        assert_eq!(console_log_inputs.len(), 1);
        assert_eq!(console_log_inputs[0], expected_call_data);

        Ok(())
    }

    mod nested_storage_read {
        use edr_chain_l1::rpc::call::L1CallRequest;
        use edr_chain_spec_evm::TransactionError;
        use edr_database_components::DatabaseComponentError;
        use edr_primitives::{address, bytecode::opcode};
        use edr_runtime::overrides::AccountOverride;
        use edr_state_api::{account::AccountInfo, State, StateError};

        use super::*;
        use crate::requests::eth::resolve_call_request;

        /// The action named by the injected storage error.
        const FAILING_READ_ACTION: &str = "read the failing storage slot";
        const INNER_CONTRACT: Address = address!("0x1111111111111111111111111111111111111111");
        const OUTER_CONTRACT: Address = address!("0x2222222222222222222222222222222222222222");
        const FAILING_SLOT_INDEX: u8 = 0;
        /// Reads the failing slot.
        const INNER_CODE: [u8; 4] = [
            opcode::PUSH1,
            FAILING_SLOT_INDEX,
            opcode::SLOAD,
            opcode::STOP,
        ];
        /// The return range, argument range and value of the nested call.
        const ZERO_CALL_ARGUMENT_COUNT: usize = 5;
        /// The depth of the frame that the outer contract's call enters.
        const NESTED_CALL_DEPTH: usize = 1;

        /// Calls `INNER_CONTRACT` with all remaining gas, no value and empty
        /// ranges.
        fn outer_code() -> Vec<u8> {
            let mut code = [opcode::PUSH1, 0].repeat(ZERO_CALL_ARGUMENT_COUNT);
            code.push(opcode::PUSH20);
            code.extend_from_slice(INNER_CONTRACT.as_slice());
            code.extend_from_slice(&[opcode::GAS, opcode::CALL, opcode::STOP]);
            code
        }

        /// A state whose read of the failing slot at `INNER_CONTRACT` fails
        /// while `fail_read` is set.
        struct FailingStorageState<StateT> {
            inner: StateT,
            fail_read: bool,
        }

        impl<StateT: State<Error = StateError>> State for FailingStorageState<StateT> {
            type Error = StateError;

            fn basic(&self, address: Address) -> Result<Option<AccountInfo>, StateError> {
                self.inner.basic(address)
            }

            fn code_by_hash(&self, code_hash: B256) -> Result<Bytecode, StateError> {
                self.inner.code_by_hash(code_hash)
            }

            fn storage(&self, address: Address, index: U256) -> Result<U256, StateError> {
                if self.fail_read
                    && address == INNER_CONTRACT
                    && index == U256::from(FAILING_SLOT_INDEX)
                {
                    Err(StateError::Unsupported {
                        action: FAILING_READ_ACTION.to_owned(),
                        details: None,
                    })
                } else {
                    self.inner.storage(address, index)
                }
            }
        }

        type ObservedCall = ObservedExecution<edr_chain_l1::HaltReason>;

        /// Returns the observed `eth_call` of `OUTER_CONTRACT`, or the error
        /// that failed it. Replays the path of `run_call_impl` with a state
        /// whose read of the failing slot fails if `fail_read` is set.
        fn call_outer_contract(
            fail_read: bool,
        ) -> anyhow::Result<Result<ObservedCall, ProviderErrorForChainSpec<L1ChainSpec>>> {
            let code_override = |code: Vec<u8>| AccountOverride {
                balance: None,
                nonce: None,
                code: Some(Bytecode::new_raw(code.into())),
                storage: None,
            };
            let state_overrides = StateOverrides::new(HashMap::from_iter([
                (INNER_CONTRACT, code_override(INNER_CODE.to_vec())),
                (OUTER_CONTRACT, code_override(outer_code())),
            ]));

            let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;
            let data = &mut fixture.provider_data;
            let block_spec = BlockSpec::latest();
            let request = L1CallRequest {
                to: Some(OUTER_CONTRACT),
                ..L1CallRequest::default()
            };
            let transaction = resolve_call_request(data, request, &block_spec, &state_overrides)?;
            let cfg_env = data.create_evm_config_with_disabled_checks_at_block_spec(&block_spec)?;
            let observer_config =
                evm_observer_config(&data.observability, data.contract_decoder.clone());
            let custom_precompiles = data.precompile_overrides.clone();
            let scheduled_blob_params = data.scheduled_blob_params().cloned();

            let result =
                data.execute_in_block_context(Some(&block_spec), |blockchain, block, state| {
                    let state = FailingStorageState {
                        inner: StateRefOverrider::new(&state_overrides, state.as_ref()),
                        fail_read,
                    };
                    let block_env =
                        <L1ChainSpec as edr_chain_spec::BlockEnvChainSpec>::BlockEnv::new_block_env(
                            block.block_header(),
                            cfg_env.spec,
                            scheduled_blob_params.as_ref(),
                        );
                    call::run_call::<L1ChainSpec, _, _>(
                        blockchain,
                        block_env,
                        state,
                        cfg_env,
                        transaction,
                        &custom_precompiles,
                        observer_config,
                    )
                })?;

            Ok(result)
        }

        /// A failed storage read in a nested call makes revm return an error,
        /// so `eth_call` fails before a call trace is collected.
        #[test]
        fn failed_storage_read_in_nested_call_fails_without_call_traces() -> anyhow::Result<()> {
            let error = match call_outer_contract(true)? {
                Ok(observed) => panic!(
                    "the failed storage read should fail the request, got: {:?}",
                    observed.result()
                ),
                Err(error) => error,
            };

            assert!(
                matches!(
                    &error,
                    ProviderError::RunTransaction(TransactionError::Database(
                        DatabaseComponentError::State(StateError::Unsupported { action, .. })
                    )) if action == FAILING_READ_ACTION
                ),
                "expected the injected storage error without call traces, got: {error:?}"
            );

            Ok(())
        }

        /// Without the failure, the same call succeeds and traces the storage
        /// read in a nested frame.
        #[test]
        fn storage_read_in_nested_call_is_traced_at_depth_one() -> anyhow::Result<()> {
            let observed = call_outer_contract(false)??;
            assert!(
                observed.result().is_success(),
                "the call should succeed, got: {:?}",
                observed.result()
            );

            let has_nested_inner_frame = observed
                .observed
                .execution_trace
                .as_call_trace_arena()
                .nodes()
                .iter()
                .any(|node| {
                    node.trace.address == INNER_CONTRACT && node.trace.depth == NESTED_CALL_DEPTH
                });
            assert!(has_nested_inner_frame);

            Ok(())
        }
    }

    #[test]
    fn console_log_run_call() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;
        let ConsoleLogTransaction {
            transaction,
            expected_call_data,
        } = deploy_console_log_contract(&mut fixture.provider_data)?;

        let pending_transaction = fixture
            .provider_data
            .sign_transaction_request(transaction)?;

        let result = fixture.provider_data.run_call_impl(
            pending_transaction,
            &BlockSpec::latest(),
            &StateOverrides::default(),
        )?;

        let console_log_inputs = result.console_log_inputs;
        assert_eq!(console_log_inputs.len(), 1);
        assert_eq!(console_log_inputs[0], expected_call_data);

        Ok(())
    }

    #[test]
    fn mine_and_commit_block_empty() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let previous_block_number = fixture.provider_data.last_block_number();

        let result = fixture
            .provider_data
            .mine_and_commit_block(HeaderOverrides::default())?;
        assert!(result.block.transactions().is_empty());

        let current_block_number = fixture.provider_data.last_block_number();
        assert_eq!(current_block_number, previous_block_number + 1);

        let cached_state = fixture
            .provider_data
            .get_or_compute_state(result.block.block_header().number)?;

        let calculated_state = fixture.provider_data.blockchain.state_at_block_number(
            fixture.provider_data.last_block_number(),
            fixture.provider_data.irregular_state.state_overrides(),
        )?;

        assert_eq!(cached_state.state_root()?, calculated_state.state_root()?);

        Ok(())
    }

    #[test]
    fn mine_and_commit_blocks_empty() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        fixture
            .provider_data
            .mine_and_commit_blocks(1_000_000_000, 1)?;

        let cached_state = fixture
            .provider_data
            .get_or_compute_state(fixture.provider_data.last_block_number())?;

        let calculated_state = fixture.provider_data.blockchain.state_at_block_number(
            fixture.provider_data.last_block_number(),
            fixture.provider_data.irregular_state.state_overrides(),
        )?;

        assert_eq!(cached_state.state_root()?, calculated_state.state_root()?);

        Ok(())
    }

    #[test]
    fn mine_and_commit_block_single_transaction() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let transaction = fixture.signed_dummy_transaction(0, None)?;
        let expected = *transaction.value();
        let receiver = transaction
            .kind()
            .to()
            .copied()
            .expect("Dummy transaction should have a receiver");

        fixture.provider_data.add_pending_transaction(transaction)?;

        let result = fixture
            .provider_data
            .mine_and_commit_block(HeaderOverrides::default())?;

        assert_eq!(result.block.transactions().len(), 1);

        let balance = fixture
            .provider_data
            .balance(receiver, Some(&BlockSpec::latest()))?;

        assert_eq!(balance, expected);

        Ok(())
    }

    #[test]
    fn mine_and_commit_block_two_transactions_different_senders() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let transaction1 = fixture.signed_dummy_transaction(0, None)?;
        let transaction2 = fixture.signed_dummy_transaction(1, None)?;

        let receiver = transaction1
            .kind()
            .to()
            .copied()
            .expect("Dummy transaction should have a receiver");

        let expected = transaction1.value() + transaction2.value();

        fixture
            .provider_data
            .add_pending_transaction(transaction1)?;
        fixture
            .provider_data
            .add_pending_transaction(transaction2)?;

        let result = fixture
            .provider_data
            .mine_and_commit_block(HeaderOverrides::default())?;

        assert_eq!(result.block.transactions().len(), 2);

        let balance = fixture
            .provider_data
            .balance(receiver, Some(&BlockSpec::latest()))?;

        assert_eq!(balance, expected);

        Ok(())
    }

    #[test]
    fn mine_and_commit_block_two_transactions_same_sender() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let transaction1 = fixture.signed_dummy_transaction(0, Some(0))?;
        let transaction2 = fixture.signed_dummy_transaction(0, Some(1))?;

        let receiver = transaction1
            .kind()
            .to()
            .copied()
            .expect("Dummy transaction should have a receiver");

        let expected = transaction1.value() + transaction2.value();

        fixture
            .provider_data
            .add_pending_transaction(transaction1)?;
        fixture
            .provider_data
            .add_pending_transaction(transaction2)?;

        let result = fixture
            .provider_data
            .mine_and_commit_block(HeaderOverrides::default())?;

        assert_eq!(result.block.transactions().len(), 2);

        let balance = fixture
            .provider_data
            .balance(receiver, Some(&BlockSpec::latest()))?;

        assert_eq!(balance, expected);

        Ok(())
    }

    #[test]
    fn mine_and_commit_block_removes_mined_transactions() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let transaction = fixture.signed_dummy_transaction(0, None)?;

        fixture
            .provider_data
            .add_pending_transaction(transaction.clone())?;

        let num_pending_transactions = fixture.provider_data.pending_transactions().count();
        assert_eq!(num_pending_transactions, 1);

        let result = fixture
            .provider_data
            .mine_and_commit_block(HeaderOverrides::default())?;

        assert_eq!(result.block.transactions().len(), 1);

        let num_pending_transactions = fixture.provider_data.pending_transactions().count();
        assert_eq!(num_pending_transactions, 0);

        Ok(())
    }

    #[test]
    fn mine_and_commit_block_leaves_unmined_transactions() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        // SAFETY: literal is non-zero
        fixture
            .provider_data
            .set_block_gas_limit(unsafe { NonZeroU64::new_unchecked(55_000) })?;

        // Actual gas usage is 21_000
        let transaction1 = fixture.signed_dummy_transaction(0, Some(0))?;
        let transaction3 = fixture.signed_dummy_transaction(0, Some(1))?;

        // Too expensive to mine
        let transaction2 = {
            let request = fixture.dummy_transaction_request(1, 40_000, None)?;
            fixture.provider_data.sign_transaction_request(request)?
        };

        fixture
            .provider_data
            .add_pending_transaction(transaction1.clone())?;
        fixture
            .provider_data
            .add_pending_transaction(transaction2.clone())?;
        fixture
            .provider_data
            .add_pending_transaction(transaction3.clone())?;

        let pending_transactions = fixture
            .provider_data
            .pending_transactions()
            .cloned()
            .collect::<Vec<_>>();

        assert!(pending_transactions.contains(&transaction1));
        assert!(pending_transactions.contains(&transaction2));
        assert!(pending_transactions.contains(&transaction3));

        let result = fixture
            .provider_data
            .mine_and_commit_block(HeaderOverrides::default())?;

        // Check that only the first and third transactions were mined
        assert_eq!(result.block.transactions().len(), 2);
        assert!(fixture
            .provider_data
            .transaction_receipt(transaction1.transaction_hash())?
            .is_some());
        assert!(fixture
            .provider_data
            .transaction_receipt(transaction3.transaction_hash())?
            .is_some());

        // Check that the second transaction is still pending
        let pending_transactions = fixture
            .provider_data
            .pending_transactions()
            .cloned()
            .collect::<Vec<_>>();

        assert_eq!(pending_transactions, vec![transaction2]);

        Ok(())
    }

    #[test]
    fn mine_and_commit_block_fifo_ordering() -> anyhow::Result<()> {
        let default_config = create_test_config();
        let config = ProviderConfig {
            mining: MiningConfig {
                mem_pool: MemPoolConfig {
                    order: MineOrdering::Fifo,
                },
                ..default_config.mining
            },
            ..default_config
        };

        let runtime = runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .thread_name("provider-data-test")
            .build()?;

        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new(runtime, config)?;

        let transaction1 = fixture.signed_dummy_transaction(0, None)?;
        let transaction2 = fixture.signed_dummy_transaction(1, None)?;

        fixture
            .provider_data
            .add_pending_transaction(transaction1.clone())?;
        fixture
            .provider_data
            .add_pending_transaction(transaction2.clone())?;

        let result = fixture
            .provider_data
            .mine_and_commit_block(HeaderOverrides::default())?;

        assert_eq!(result.block.transactions().len(), 2);

        let receipt1 = fixture
            .provider_data
            .transaction_receipt(transaction1.transaction_hash())?
            .expect("receipt should exist");

        assert_eq!(receipt1.transaction_index, 0);

        let receipt2 = fixture
            .provider_data
            .transaction_receipt(transaction2.transaction_hash())?
            .expect("receipt should exist");

        assert_eq!(receipt2.transaction_index, 1);

        Ok(())
    }

    #[test]
    fn mine_and_commit_block_correct_gas_used() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let transaction1 = fixture.signed_dummy_transaction(0, None)?;
        let transaction2 = fixture.signed_dummy_transaction(1, None)?;

        fixture
            .provider_data
            .add_pending_transaction(transaction1.clone())?;
        fixture
            .provider_data
            .add_pending_transaction(transaction2.clone())?;

        let result = fixture
            .provider_data
            .mine_and_commit_block(HeaderOverrides::default())?;

        let receipt1 = fixture
            .provider_data
            .transaction_receipt(transaction1.transaction_hash())?
            .expect("receipt should exist");
        let receipt2 = fixture
            .provider_data
            .transaction_receipt(transaction2.transaction_hash())?
            .expect("receipt should exist");

        assert_eq!(receipt1.gas_used, 21_000);
        assert_eq!(receipt2.gas_used, 21_000);
        assert_eq!(
            result.block.block_header().gas_used,
            receipt1.gas_used + receipt2.gas_used
        );

        Ok(())
    }

    #[test]
    fn mine_and_commit_block_rewards_miner() -> anyhow::Result<()> {
        let default_config = create_test_config();
        let config = ProviderConfig {
            hardfork: edr_chain_l1::Hardfork::Berlin,
            ..default_config
        };

        let runtime = runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .thread_name("provider-data-test")
            .build()?;

        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new(runtime, config)?;

        let miner = fixture.provider_data.beneficiary;
        let previous_miner_balance = fixture
            .provider_data
            .balance(miner, Some(&BlockSpec::latest()))?;

        let transaction = fixture.signed_dummy_transaction(0, None)?;
        fixture
            .provider_data
            .add_pending_transaction(transaction.clone())?;

        fixture
            .provider_data
            .mine_and_commit_block(HeaderOverrides::default())?;

        let miner_balance = fixture
            .provider_data
            .balance(miner, Some(&BlockSpec::latest()))?;

        assert!(miner_balance > previous_miner_balance);

        Ok(())
    }

    #[test]
    fn mine_and_commit_blocks_increases_block_number() -> anyhow::Result<()> {
        const NUM_MINED_BLOCKS: u64 = 10;

        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let previous_block_number = fixture.provider_data.last_block_number();

        fixture
            .provider_data
            .mine_and_commit_blocks(NUM_MINED_BLOCKS, 1)?;

        assert_eq!(
            fixture.provider_data.last_block_number(),
            previous_block_number + NUM_MINED_BLOCKS
        );
        assert_eq!(
            fixture.provider_data.last_block()?.block_header().number,
            previous_block_number + NUM_MINED_BLOCKS
        );

        Ok(())
    }

    #[test]
    fn mine_and_commit_blocks_works_with_snapshots() -> anyhow::Result<()> {
        const NUM_MINED_BLOCKS: u64 = 10;

        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let transaction1 = fixture.signed_dummy_transaction(0, None)?;
        let transaction2 = fixture.signed_dummy_transaction(1, None)?;

        let original_block_number = fixture.provider_data.last_block_number();

        fixture
            .provider_data
            .add_pending_transaction(transaction1.clone())?;

        let snapshot_id = fixture.provider_data.make_snapshot();
        assert_eq!(
            fixture.provider_data.last_block_number(),
            original_block_number
        );

        // Mine block after snapshot
        fixture
            .provider_data
            .mine_and_commit_blocks(NUM_MINED_BLOCKS, 1)?;

        assert_eq!(
            fixture.provider_data.last_block_number(),
            original_block_number + NUM_MINED_BLOCKS
        );

        let reverted = fixture.provider_data.revert_to_snapshot(snapshot_id);
        assert!(reverted);

        assert_eq!(
            fixture.provider_data.last_block_number(),
            original_block_number
        );

        fixture
            .provider_data
            .mine_and_commit_blocks(NUM_MINED_BLOCKS, 1)?;

        let block_number_before_snapshot = fixture.provider_data.last_block_number();

        // Mine block before snapshot
        let snapshot_id = fixture.provider_data.make_snapshot();

        fixture
            .provider_data
            .add_pending_transaction(transaction2.clone())?;

        fixture.provider_data.mine_and_commit_blocks(1, 1)?;

        let reverted = fixture.provider_data.revert_to_snapshot(snapshot_id);
        assert!(reverted);

        assert_eq!(
            fixture.provider_data.last_block_number(),
            block_number_before_snapshot
        );

        Ok(())
    }

    #[test]
    fn next_filter_id() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let mut prev_filter_id = fixture.provider_data.last_filter_id;
        for _ in 0..10 {
            let filter_id = fixture.provider_data.next_filter_id();
            assert!(prev_filter_id < filter_id);
            prev_filter_id = filter_id;
        }

        Ok(())
    }

    #[test]
    fn pending_transactions_returns_pending_and_queued() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local().unwrap();

        let transaction1 = fixture.signed_dummy_transaction(0, Some(0))?;
        fixture
            .provider_data
            .add_pending_transaction(transaction1.clone())?;

        let transaction2 = fixture.signed_dummy_transaction(0, Some(2))?;
        fixture
            .provider_data
            .add_pending_transaction(transaction2.clone())?;

        let transaction3 = fixture.signed_dummy_transaction(0, Some(3))?;
        fixture
            .provider_data
            .add_pending_transaction(transaction3.clone())?;

        let pending_transactions = fixture
            .provider_data
            .pending_transactions()
            .cloned()
            .collect::<Vec<_>>();

        assert_eq!(
            pending_transactions,
            vec![transaction1, transaction2, transaction3]
        );

        Ok(())
    }

    #[test]
    fn set_balance_updates_mem_pool() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let transaction = fixture.impersonated_dummy_transaction()?;
        let transaction_hash = fixture.provider_data.add_pending_transaction(transaction)?;

        assert!(fixture
            .provider_data
            .mem_pool
            .transaction_by_hash(&transaction_hash)
            .is_some());

        fixture
            .provider_data
            .set_balance(fixture.impersonated_account, U256::from(100))?;

        assert!(fixture
            .provider_data
            .mem_pool
            .transaction_by_hash(&transaction_hash)
            .is_none());

        Ok(())
    }

    #[test]
    fn transaction_by_invalid_hash() -> anyhow::Result<()> {
        let fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let non_existing_tx = fixture.provider_data.transaction_by_hash(&B256::ZERO)?;

        assert!(non_existing_tx.is_none());

        Ok(())
    }

    #[test]
    fn pending_transaction_by_hash() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let transaction_request = fixture.signed_dummy_transaction(0, None)?;
        let transaction_hash = fixture
            .provider_data
            .add_pending_transaction(transaction_request)?;

        let transaction_result = fixture
            .provider_data
            .transaction_by_hash(&transaction_hash)?
            .context("transaction not found")?;

        assert_eq!(
            transaction_result.transaction.transaction_hash(),
            &transaction_hash
        );

        Ok(())
    }

    #[test]
    fn transaction_by_hash() -> anyhow::Result<()> {
        let mut fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        let transaction_request = fixture.signed_dummy_transaction(0, None)?;
        let transaction_hash = fixture
            .provider_data
            .add_pending_transaction(transaction_request)?;

        let results = fixture
            .provider_data
            .mine_and_commit_block(HeaderOverrides::default())?;

        // Make sure transaction was mined successfully.
        assert!(results
            .transaction_results
            .first()
            .context("failed to mine transaction")?
            .is_success());
        // Sanity check that the mempool is empty.
        assert_eq!(fixture.provider_data.mem_pool.transactions().count(), 0);

        let transaction_result = fixture
            .provider_data
            .transaction_by_hash(&transaction_hash)?
            .context("transaction not found")?;

        assert_eq!(
            transaction_result.transaction.transaction_hash(),
            &transaction_hash
        );

        Ok(())
    }

    #[test]
    fn sign_typed_data_v4() -> anyhow::Result<()> {
        let fixture = ProviderTestFixture::<L1ChainSpec>::new_local()?;

        // This test was taken from the `eth_signTypedData` example from the
        // EIP-712 specification via Hardhat.
        // <https://eips.ethereum.org/EIPS/eip-712#eth_signtypeddata>

        let address: Address = "0xCD2a3d9F938E13CD947Ec05AbC7FE734Df8DD826".parse()?;
        let message = json!({
          "types": {
            "EIP712Domain": [
              { "name": "name", "type": "string" },
              { "name": "version", "type": "string" },
              { "name": "chainId", "type": "uint256" },
              { "name": "verifyingContract", "type": "address" },
            ],
            "Person": [
              { "name": "name", "type": "string" },
              { "name": "wallet", "type": "address" },
            ],
            "Mail": [
              { "name": "from", "type": "Person" },
              { "name": "to", "type": "Person" },
              { "name": "contents", "type": "string" },
            ],
          },
          "primaryType": "Mail",
          "domain": {
            "name": "Ether Mail",
            "version": "1",
            "chainId": 1,
            "verifyingContract": "0xCcCCccccCCCCcCCCCCCcCcCccCcCCCcCcccccccC",
          },
          "message": {
            "from": {
              "name": "Cow",
              "wallet": "0xCD2a3d9F938E13CD947Ec05AbC7FE734Df8DD826",
            },
            "to": {
              "name": "Bob",
              "wallet": "0xbBbBBBBbbBBBbbbBbbBbbbbBBbBbbbbBbBbbBBbB",
            },
            "contents": "Hello, Bob!",
          },
        });
        let message: TypedData = serde_json::from_value(message)?;

        let signature = fixture
            .provider_data
            .sign_typed_data_v4(&address, &message)?;

        let expected_signature = "0x4355c47d63924e8a72e509b65029052eb6c299d53a04e167c5775fd466751c9d07299936d304c153f6443dfa05f40ff007d72911b6f72307f996231605b915621c";

        assert_eq!(hex::decode(expected_signature)?, signature.to_vec(),);

        Ok(())
    }

    #[test]
    fn transaction_gas_bound_caps_gas_limit() {
        /// Above every hardfork's transaction gas bound.
        const LARGE_GAS_LIMIT: u64 = 1 << 40;
        /// Below every hardfork's transaction gas bound.
        const SMALL_GAS_LIMIT: u64 = 1_000_000;
        /// Below the Osaka cap and above `SMALL_GAS_LIMIT`.
        const CUSTOM_CAP: u64 = 5_000_000;

        let osaka_cap = edr_eip7825::OSAKA_TRANSACTION_GAS_CAP;
        let amsterdam_cap = edr_eip8037::TX_MAX_TOTAL_GAS_LIMIT;

        for (hardfork, transaction_gas_cap, block_gas_limit, expected, reason) in [
            (
                EvmSpecId::PRAGUE,
                ConfigOption::Default,
                LARGE_GAS_LIMIT,
                LARGE_GAS_LIMIT,
                "Prague has no transaction gas bound",
            ),
            (
                EvmSpecId::PRAGUE,
                ConfigOption::Custom(CUSTOM_CAP),
                LARGE_GAS_LIMIT,
                CUSTOM_CAP,
                "before Amsterdam a custom cap is the transaction gas bound",
            ),
            (
                EvmSpecId::OSAKA,
                ConfigOption::Default,
                LARGE_GAS_LIMIT,
                osaka_cap,
                "the EIP-7825 cap is the bound from Osaka",
            ),
            (
                EvmSpecId::OSAKA,
                ConfigOption::Default,
                SMALL_GAS_LIMIT,
                SMALL_GAS_LIMIT,
                "a gas limit below the bound is kept",
            ),
            (
                EvmSpecId::OSAKA,
                ConfigOption::Custom(CUSTOM_CAP),
                LARGE_GAS_LIMIT,
                CUSTOM_CAP,
                "before Amsterdam a custom cap replaces the EIP-7825 cap",
            ),
            (
                EvmSpecId::OSAKA,
                ConfigOption::Disable,
                LARGE_GAS_LIMIT,
                LARGE_GAS_LIMIT,
                "disabling the cap removes the bound before Amsterdam",
            ),
            (
                EvmSpecId::AMSTERDAM,
                ConfigOption::Default,
                LARGE_GAS_LIMIT,
                amsterdam_cap,
                "the EIP-8037 total gas limit is the bound from Amsterdam",
            ),
            (
                EvmSpecId::AMSTERDAM,
                ConfigOption::Default,
                SMALL_GAS_LIMIT,
                SMALL_GAS_LIMIT,
                "a gas limit below the bound is kept",
            ),
            (
                EvmSpecId::AMSTERDAM,
                ConfigOption::Custom(CUSTOM_CAP),
                LARGE_GAS_LIMIT,
                amsterdam_cap,
                "from Amsterdam a custom cap bounds execution gas only, not the total",
            ),
            (
                EvmSpecId::AMSTERDAM,
                ConfigOption::Disable,
                LARGE_GAS_LIMIT,
                amsterdam_cap,
                "from Amsterdam disabling the cap lifts the execution bound only, not the total",
            ),
        ] {
            assert_eq!(
                transaction_gas_limit_within_bound(block_gas_limit, &transaction_gas_cap, hardfork),
                expected,
                "hardfork {hardfork:?}, cap {transaction_gas_cap:?}, block gas limit {block_gas_limit}: {reason}"
            );
        }
    }

    #[cfg(feature = "test-remote")]
    mod alchemy {
        use edr_chain_l1::L1ChainSpec;
        use edr_chain_spec::EvmTransactionValidationError;
        use edr_chain_spec_evm::TransactionError;
        use edr_test_block_replay::impl_full_block_tests;
        use edr_test_utils::env::json_rpc_url_provider;

        use super::*;
        use crate::test_utils::{
            l1_base_header_overrides, l1_header_overrides_before_merge, prague_header_overrides,
        };

        #[test]
        fn run_call_in_hardfork_context() -> anyhow::Result<()> {
            use alloy_sol_types::{sol, SolCall};
            use edr_chain_l1::rpc::call::L1CallRequest;

            use crate::{
                requests::eth::resolve_call_request,
                test_utils::{create_test_config_with, MinimalProviderConfig},
            };

            sol! { function Hello() public pure returns (string); }

            fn assert_decoded_output(
                result: ExecutionResult<edr_chain_l1::HaltReason>,
            ) -> anyhow::Result<()> {
                let output = result.into_output().expect("Call must have output");
                let decoded = HelloCall::abi_decode_returns(output.as_ref())?;

                assert_eq!(decoded, "Hello World");
                Ok(())
            }

            /// Executes a call to method `Hello` on contract `HelloWorld`,
            /// deployed to mainnet.
            ///
            /// Should return a string `"Hello World"`.
            fn call_hello_world_contract(
                data: &mut ProviderData<L1ChainSpec>,
                block_spec: BlockSpec,
                request: L1CallRequest,
            ) -> Result<CallResult<edr_chain_l1::HaltReason>, ProviderErrorForChainSpec<L1ChainSpec>>
            {
                let state_overrides = StateOverrides::default();

                let transaction =
                    resolve_call_request(data, request, &block_spec, &state_overrides)?;

                data.run_call(transaction, &block_spec, &state_overrides)
            }

            const EIP_1559_ACTIVATION_BLOCK: u64 = 12_965_000;
            const HELLO_WORLD_CONTRACT_ADDRESS: &str = "0xe36613A299bA695aBA8D0c0011FCe95e681f6dD3";

            let hello_world_contract_address: Address = HELLO_WORLD_CONTRACT_ADDRESS.parse()?;
            let hello_world_contract_call = HelloCall::new(());

            let runtime = runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .thread_name("provider-data-test")
                .build()?;

            let default_config =
                create_test_config_with(MinimalProviderConfig::fork_with_accounts(ForkConfig {
                    block_number: Some(EIP_1559_ACTIVATION_BLOCK),
                    cache_dir: edr_defaults::CACHE_DIR.into(),
                    chain_overrides: HashMap::default(),
                    http_headers: None,
                    url: json_rpc_url_provider::ethereum_mainnet(),
                }));

            let config = ProviderConfig {
                // SAFETY: literal is non-zero
                default_transaction_gas_limit: Some(unsafe {
                    NonZeroU64::new_unchecked(1_000_000)
                }),
                chain_id: 1,
                coinbase: Address::ZERO,
                hardfork: edr_chain_l1::Hardfork::London,
                network_id: 1,
                ..default_config
            };

            let mut fixture = ProviderTestFixture::<L1ChainSpec>::new(runtime, config)?;

            let default_call = L1CallRequest {
                from: Some(fixture.nth_local_account(0)?),
                to: Some(hello_world_contract_address),
                gas: Some(1_000_000),
                value: Some(U256::ZERO),
                data: Some(hello_world_contract_call.abi_encode().into()),
                ..L1CallRequest::default()
            };

            // Should accept post-EIP-1559 gas semantics when running in the context of a
            // post-EIP-1559 block
            let result = call_hello_world_contract(
                &mut fixture.provider_data,
                BlockSpec::Number(EIP_1559_ACTIVATION_BLOCK),
                L1CallRequest {
                    max_fee_per_gas: Some(0),
                    ..default_call.clone()
                },
            )?;

            assert_decoded_output(result.execution_result)?;

            // Should accept pre-EIP-1559 gas semantics when running in the context of a
            // pre-EIP-1559 block
            let result = call_hello_world_contract(
                &mut fixture.provider_data,
                BlockSpec::Number(EIP_1559_ACTIVATION_BLOCK - 1),
                L1CallRequest {
                    gas_price: Some(0),
                    ..default_call.clone()
                },
            )?;

            assert_decoded_output(result.execution_result)?;

            // Should throw when given post-EIP-1559 gas semantics and when running in the
            // context of a pre-EIP-1559 block
            let result = call_hello_world_contract(
                &mut fixture.provider_data,
                BlockSpec::Number(EIP_1559_ACTIVATION_BLOCK - 1),
                L1CallRequest {
                    max_fee_per_gas: Some(0),
                    ..default_call.clone()
                },
            );

            assert!(matches!(
                result,
                Err(ProviderError::RunTransaction(
                    TransactionError::InvalidTransaction(
                        EvmTransactionValidationError::Eip1559NotSupported
                    )
                ))
            ));

            // Should accept pre-EIP-1559 gas semantics when running in the context of a
            // post-EIP-1559 block
            let result = call_hello_world_contract(
                &mut fixture.provider_data,
                BlockSpec::Number(EIP_1559_ACTIVATION_BLOCK),
                L1CallRequest {
                    gas_price: Some(0),
                    ..default_call.clone()
                },
            )?;

            assert_decoded_output(result.execution_result)?;

            // Should support a historical call in the context of a block added via
            // `mine_and_commit_blocks`
            let previous_block_number = fixture.provider_data.last_block_number();

            fixture.provider_data.mine_and_commit_blocks(100, 1)?;

            let result = call_hello_world_contract(
                &mut fixture.provider_data,
                BlockSpec::Number(previous_block_number + 50),
                L1CallRequest {
                    max_fee_per_gas: Some(0),
                    ..default_call
                },
            )?;

            assert_decoded_output(result.execution_result)?;

            Ok(())
        }

        impl_full_block_tests! {
            mainnet_byzantium => L1ChainSpec {
                block_number: 4_370_001,
                url: json_rpc_url_provider::ethereum_mainnet(),
                header_overrides_constructor: l1_header_overrides_before_merge,
            },
            mainnet_constantinople => L1ChainSpec {
                block_number: 7_280_001,
                url: json_rpc_url_provider::ethereum_mainnet(),
                header_overrides_constructor: l1_header_overrides_before_merge,
            },
            mainnet_istanbul => L1ChainSpec {
                block_number: 9_069_001,
                url: json_rpc_url_provider::ethereum_mainnet(),
                header_overrides_constructor: l1_header_overrides_before_merge,
            },
            mainnet_muir_glacier => L1ChainSpec {
                block_number: 9_300_077,
                url: json_rpc_url_provider::ethereum_mainnet(),
                header_overrides_constructor: l1_header_overrides_before_merge,
            },
            mainnet_shanghai => L1ChainSpec {
                block_number: 17_050_001,
                url: json_rpc_url_provider::ethereum_mainnet(),
                header_overrides_constructor: l1_base_header_overrides,
            },
            // This block contains a sequence of transaction that first raise
            // an empty account's balance and then decrease it
            mainnet_19318016 => L1ChainSpec {
                block_number: 19_318_016,
                url: json_rpc_url_provider::ethereum_mainnet(),
                header_overrides_constructor: l1_base_header_overrides,
            },
            // This block has both EIP-2930 and EIP-1559 transactions
            sepolia_eip_1559_2930 => L1ChainSpec {
                block_number: 5_632_795,
                url: json_rpc_url_provider::ethereum_mainnet().replace("mainnet", "sepolia"),
                header_overrides_constructor: l1_base_header_overrides,
            },
            sepolia_shanghai => L1ChainSpec {
                block_number: 3_095_000,
                url: json_rpc_url_provider::ethereum_mainnet().replace("mainnet", "sepolia"),
                header_overrides_constructor: l1_base_header_overrides,
            },
            // This block has an EIP-4844 transaction
            mainnet_cancun => L1ChainSpec {
                block_number: 19_529_021,
                url: json_rpc_url_provider::ethereum_mainnet(),
                header_overrides_constructor: l1_base_header_overrides,
            },
            // This block contains a transaction that uses the KZG point evaluation
            // precompile, introduced in Cancun
            mainnet_cancun2 => L1ChainSpec {
                block_number: 19_562_047,
                url: json_rpc_url_provider::ethereum_mainnet(),
                header_overrides_constructor: l1_base_header_overrides,
            },
            // Issue [#722](https://github.com/NomicFoundation/edr/issues/722)
            mainnet_issue_722 => L1ChainSpec {
                block_number: 21_041_283,
                url: json_rpc_url_provider::ethereum_mainnet(),
                header_overrides_constructor: l1_base_header_overrides,
            },
            // This block contains both valid and invalid EIP-7702 transactions, introduced in Prague
            mainnet_prague => L1ChainSpec {
                block_number: 23_376_625,
                url: json_rpc_url_provider::ethereum_mainnet(),
                header_overrides_constructor: prague_header_overrides,
            },
            mainnet_osaka => L1ChainSpec {
                block_number: 23_957_251,
                url: json_rpc_url_provider::ethereum_mainnet(),
                header_overrides_constructor: prague_header_overrides,
            },
            mainnet_osaka_bpo1 => L1ChainSpec {
                block_number: 23_990_516,
                url: json_rpc_url_provider::ethereum_mainnet(),
                header_overrides_constructor: prague_header_overrides,
            },
            mainnet_blob_excess_gas_calculation_issue => L1ChainSpec {
                block_number: 24_035_797,
                url: json_rpc_url_provider::ethereum_mainnet(),
                header_overrides_constructor: prague_header_overrides,
            },
            mainnet_requests_hash_not_empty => L1ChainSpec {
                block_number: 24_105_015,
                url: json_rpc_url_provider::ethereum_mainnet(),
                header_overrides_constructor: prague_header_overrides,
            },
            mainnet_beacon_root_oracle_dependent => L1ChainSpec {
                block_number: 24_735_736,
                url: json_rpc_url_provider::ethereum_mainnet(),
                header_overrides_constructor: prague_header_overrides,
            },

        }
    }
}
