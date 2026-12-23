//! Test utilities for replaying blocks from remote Ethereum-compatible
//! nodes and comparing the results with locally mined blocks.
#![warn(missing_docs)]

use core::fmt::Debug;
use std::sync::Arc;

use anyhow::anyhow;
use edr_block_api::{
    Block, EthBlockData, FetchBlockReceipts, GenesisBlockFactory, LocalBlock as _,
};
use edr_block_builder_api::{BlockBuilder as _, BlockInputs};
use edr_block_header::{BlockConfig, BlockHeader, HeaderOverrides, PartialHeader, Withdrawal};
use edr_block_remote::RemoteBlock;
use edr_blockchain_api::{BlockchainMetadata as _, StateAtBlock as _};
use edr_blockchain_fork::ForkedBlockchain;
use edr_chain_spec::{ChainSpec, EvmSpecId, ExecutableTransaction, ProtocolHardforkChainSpec};
use edr_chain_spec_block::BlockChainSpec;
use edr_chain_spec_evm::config::EvmConfig;
use edr_chain_spec_provider::SyncProviderChainSpec;
use edr_chain_spec_receipt::ReceiptChainSpec;
use edr_chain_spec_rpc::{RpcBlockChainSpec, RpcChainSpec, RpcEthBlock};
use edr_eip4788::{beacon_root_storage_slots, BeaconRootStorageSlots, BEACON_ROOTS_ADDRESS};
use edr_eth::{BlockSpec, PreEip1898BlockSpec};
use edr_primitives::{HashMap, B256};
use edr_receipt::{
    log::FilterLog, AsExecutionReceipt, ExecutionReceipt as _, ExecutionReceiptChainSpec,
    MapReceiptLogs, ReceiptTrait,
};
use edr_rpc_eth::client::{EthRpcClient, EthRpcClientForChainSpec};
use edr_state_api::{irregular::IrregularState, DynState};
use edr_utils::random::RandomHashGenerator;
use futures::try_join;
// Re-export types that are used by the macros.
pub use pastey;

type ForkedStateAndBlockchainForChainSpec<ChainSpecT> = ForkedStateAndBlockchain<
    <ChainSpecT as ReceiptChainSpec>::Receipt,
    <ChainSpecT as BlockChainSpec>::Block,
    <ChainSpecT as BlockChainSpec>::FetchReceiptError,
    <ChainSpecT as ProtocolHardforkChainSpec>::ProtocolHardfork,
    <ChainSpecT as GenesisBlockFactory>::LocalBlock,
    ChainSpecT,
    <ChainSpecT as RpcChainSpec>::RpcReceipt,
    <ChainSpecT as RpcChainSpec>::RpcTransaction,
    <ChainSpecT as ChainSpec>::SignedTransaction,
>;

struct ForkedStateAndBlockchain<
    BlockReceiptT: Debug + ReceiptTrait,
    BlockT: ?Sized + Block<SignedTransactionT>,
    FetchReceiptErrorT,
    HardforkT: Clone + Into<EvmSpecId>,
    LocalBlockT,
    RpcBlockChainSpecT: RpcBlockChainSpec<RpcBlock<B256>: RpcEthBlock>,
    RpcReceiptT: serde::de::DeserializeOwned + serde::Serialize,
    RpcTransactionT: serde::de::DeserializeOwned + serde::Serialize,
    SignedTransactionT: Debug + ExecutableTransaction,
> {
    pub block_config: BlockConfig<HardforkT>,
    pub expected_block: RemoteBlock<
        BlockReceiptT,
        FetchReceiptErrorT,
        RpcBlockChainSpecT,
        RpcReceiptT,
        RpcTransactionT,
        SignedTransactionT,
    >,
    pub prior_blockchain: ForkedBlockchain<
        BlockReceiptT,
        BlockT,
        FetchReceiptErrorT,
        HardforkT,
        LocalBlockT,
        RpcBlockChainSpecT,
        RpcReceiptT,
        RpcTransactionT,
        SignedTransactionT,
    >,
    pub prior_irregular_state: IrregularState,
}

/// Creates forked state at the previous block and returns the corresponding
/// `ForkedStateAndBlockchain`
async fn get_fork_state<
    ChainSpecT: SyncProviderChainSpec<
        RpcBlock<<ChainSpecT as RpcChainSpec>::RpcTransaction>: TryInto<
            EthBlockData<ChainSpecT::SignedTransaction>,
            Error: 'static,
        >,
    >,
>(
    runtime: tokio::runtime::Handle,
    rpc_client: Arc<EthRpcClient<ChainSpecT, ChainSpecT::RpcReceipt, ChainSpecT::RpcTransaction>>,
    block_number: u64,
) -> anyhow::Result<ForkedStateAndBlockchainForChainSpec<ChainSpecT>> {
    let chain_id = rpc_client.chain_id().await?;

    let replay_block = {
        let block = rpc_client
            .get_block_by_number_with_transaction_data(PreEip1898BlockSpec::Number(block_number))
            .await?;

        RemoteBlock::new(block, rpc_client.clone(), runtime.clone())?
    };

    let mut irregular_state = IrregularState::default();
    let state_root_generator = Arc::new(parking_lot::Mutex::new(RandomHashGenerator::with_seed(
        edr_defaults::STATE_ROOT_HASH_SEED,
    )));

    let chain_configs = ChainSpecT::chain_configs();
    let chain_config = chain_configs.get(&chain_id);

    let hardfork_activations = chain_config
        .as_ref()
        .map(|config| config.hardfork_activations.clone())
        .ok_or(anyhow!("Unsupported chain id"))?;
    let scheduled_blob_params = chain_config
        .as_ref()
        .and_then(|config| config.bpo_hardfork_schedule.clone());

    let replay_header = replay_block.block_header();
    let hardfork = hardfork_activations
        .hardfork_at_block(block_number, replay_header.timestamp)
        .ok_or(anyhow!("Unsupported block number"))?;

    let base_fee_params = chain_config.as_ref().map_or_else(
        || ChainSpecT::default_base_fee_params(),
        |config| &config.base_fee_params,
    );

    let block_config = BlockConfig {
        base_fee_params: base_fee_params.clone(),
        default_difficulty_fn: ChainSpecT::default_block_difficulty,
        hardfork,
        scheduled_blob_params,
    };

    let blockchain = ForkedBlockchain::new(
        block_config.hardfork.clone(),
        runtime.clone(),
        rpc_client,
        &mut irregular_state,
        state_root_generator,
        chain_configs,
        Some(block_number - 1),
        Some(chain_id),
    )
    .await?;

    Ok(ForkedStateAndBlockchain {
        expected_block: replay_block,
        prior_blockchain: blockchain,
        block_config,
        prior_irregular_state: irregular_state,
    })
}

/// Clears `blockTimestamp` on every log of an execution receipt.
///
/// The field is optional in the `Log` schema (execution-apis#639), so a remote
/// node may omit it where a locally mined receipt always has it. Comparing the
/// two is only meaningful once both sides agree to leave it out.
fn without_log_block_timestamps<ChainSpecT>(
    receipt: ChainSpecT::ExecutionReceipt<FilterLog>,
) -> ChainSpecT::ExecutionReceipt<FilterLog>
where
    ChainSpecT: ExecutionReceiptChainSpec<
        ExecutionReceipt<FilterLog>: MapReceiptLogs<
            FilterLog,
            FilterLog,
            ChainSpecT::ExecutionReceipt<FilterLog>,
        >,
    >,
{
    receipt.map_logs(|mut log| {
        log.inner.block_timestamp = None;
        log
    })
}

/// Runs a full remote block, asserting that the mined block matches the remote
/// block.
pub async fn run_full_block<
    ChainSpecT: 'static
        + SyncProviderChainSpec<
            ExecutionReceipt<FilterLog>: Clone
                                             + Debug
                                             + PartialEq
                                             + MapReceiptLogs<
                FilterLog,
                FilterLog,
                ChainSpecT::ExecutionReceipt<FilterLog>,
            >,
            Receipt: AsExecutionReceipt<ExecutionReceipt = ChainSpecT::ExecutionReceipt<FilterLog>>,
            RpcBlock<<ChainSpecT as RpcChainSpec>::RpcTransaction>: TryInto<
                EthBlockData<ChainSpecT::SignedTransaction>,
                Error: 'static,
            >,
        >,
>(
    runtime: tokio::runtime::Handle,
    rpc_client: EthRpcClientForChainSpec<ChainSpecT>,
    block_number: u64,
    header_overrides_constructor: impl FnOnce(
        &BlockHeader,
    ) -> HeaderOverrides<ChainSpecT::ProtocolHardfork>,
) -> anyhow::Result<()> {
    let rpc_client = Arc::new(rpc_client);
    let ForkedStateAndBlockchain {
        block_config,
        expected_block,
        prior_blockchain,
        prior_irregular_state,
    } = get_fork_state::<ChainSpecT>(runtime, rpc_client.clone(), block_number).await?;

    let replay_header = expected_block.block_header();
    let hardfork = prior_blockchain.hardfork();

    let evm_config = EvmConfig {
        chain_id: prior_blockchain.chain_id(),
        disable_balance_check: false,
        disable_block_gas_limit: false,
        disable_eip3607: true,
        disable_nonce_check: false,
        limit_contract_code_size: None,
        transaction_execution_gas_bound: None,
    };

    let state = {
        let mut state = prior_blockchain
            .state_at_block_number(block_number - 1, prior_irregular_state.state_overrides())?;

        let evm_spec_id: EvmSpecId = hardfork.into();

        if evm_spec_id >= EvmSpecId::CANCUN {
            replicate_beacon_block_root_oracle_state(
                block_number,
                rpc_client,
                replay_header,
                &mut state,
            )
            .await?;
        }
        state
    };
    let custom_precompiles = HashMap::default();

    let mut builder = ChainSpecT::BlockBuilder::new_block_builder(
        &prior_blockchain,
        &block_config,
        state,
        &evm_config,
        BlockInputs {
            ommers: Vec::new(),
            withdrawals: expected_block.withdrawals().map(<[Withdrawal]>::to_vec),
        },
        header_overrides_constructor(replay_header),
        &custom_precompiles,
        None,
    )?;
    assert_eq!(replay_header.base_fee_per_gas, builder.header().base_fee);

    for transaction in expected_block.transactions() {
        builder.add_transaction(transaction.clone())?;
    }

    let mined_block = builder.finalize_block()?;

    let mined_header = mined_block.block_and_state.block.block_header();

    debug_assert_eq!(
        expected_block.block_hash(),
        mined_block.block_and_state.block.block_hash(),
        "{:?}",
        "Block hashes differ"
    );
    for (expected, actual) in expected_block
        .fetch_transaction_receipts()?
        .into_iter()
        .zip(
            mined_block
                .block_and_state
                .block
                .transaction_receipts()
                .iter(),
        )
    {
        debug_assert_eq!(
            expected.block_number(),
            actual.block_number(),
            "{:?}",
            expected_block
                .transactions()
                .get(expected.transaction_index() as usize)
                .expect("transaction index is valid")
        );
        debug_assert_eq!(
            expected.transaction_hash(),
            actual.transaction_hash(),
            "{:?}",
            expected_block
                .transactions()
                .get(expected.transaction_index() as usize)
                .expect("transaction index is valid")
        );
        debug_assert_eq!(
            expected.transaction_index(),
            actual.transaction_index(),
            "{:?}",
            expected_block
                .transactions()
                .get(expected.transaction_index() as usize)
                .expect("transaction index is valid")
        );
        debug_assert_eq!(
            expected.from(),
            actual.from(),
            "{:?}",
            expected_block
                .transactions()
                .get(expected.transaction_index() as usize)
                .expect("transaction index is valid")
        );
        debug_assert_eq!(
            expected.to(),
            actual.to(),
            "{:?}",
            expected_block
                .transactions()
                .get(expected.transaction_index() as usize)
                .expect("transaction index is valid")
        );
        debug_assert_eq!(
            expected.contract_address(),
            actual.contract_address(),
            "{:?}",
            expected_block
                .transactions()
                .get(expected.transaction_index() as usize)
                .expect("transaction index is valid")
        );
        debug_assert_eq!(
            expected.gas_used(),
            actual.gas_used(),
            "{:?}",
            expected_block
                .transactions()
                .get(expected.transaction_index() as usize)
                .expect("transaction index is valid")
        );
        // Skip effective gas price check because Hardhat doesn't include it pre-London
        // debug_assert_eq!(
        //     expected.effective_gas_price,
        //     actual.effective_gas_price,
        //     "{:?}",
        //     replay_block.transactions()[expected.transaction_index as usize]
        // );
        debug_assert_eq!(
            expected.cumulative_gas_used(),
            actual.cumulative_gas_used(),
            "{:?}",
            expected_block
                .transactions()
                .get(expected.transaction_index() as usize)
                .expect("transaction index is valid")
        );
        if expected.logs_bloom() != actual.logs_bloom() {
            for (expected, actual) in expected
                .transaction_logs()
                .iter()
                .zip(actual.transaction_logs().iter())
            {
                debug_assert_eq!(
                    expected.inner.address,
                    actual.inner.address,
                    "{:?}",
                    expected_block
                        .transactions()
                        .get(expected.transaction_index as usize)
                        .expect("transaction index is valid")
                );
                debug_assert_eq!(
                    expected.inner.topics(),
                    actual.inner.topics(),
                    "{:?}",
                    expected_block
                        .transactions()
                        .get(expected.transaction_index as usize)
                        .expect("transaction index is valid")
                );
                debug_assert_eq!(
                    expected.inner.data.data,
                    actual.inner.data.data,
                    "{:?}",
                    expected_block
                        .transactions()
                        .get(expected.transaction_index as usize)
                        .expect("transaction index is valid")
                );
            }
        }
        debug_assert_eq!(
            expected.root_or_status(),
            actual.root_or_status(),
            "{:?}",
            expected_block
                .transactions()
                .get(expected.transaction_index() as usize)
                .expect("transaction index is valid")
        );
        // A locally mined log always carries the timestamp of the block it is
        // in, so check that against the header we replayed.
        for log in actual.transaction_logs() {
            debug_assert_eq!(log.block_timestamp, Some(replay_header.timestamp));
        }
        // The remote log only carries one if the node serves the field, which is
        // optional (execution-apis#639) and absent from responses cached before
        // it existed. Compare it when it is there, and drop it either way before
        // the whole-receipt comparison below, which would otherwise read a
        // remote omission as a mismatch.
        for log in expected.transaction_logs() {
            if let Some(block_timestamp) = log.block_timestamp {
                debug_assert_eq!(block_timestamp, replay_header.timestamp);
            }
        }

        debug_assert_eq!(
            without_log_block_timestamps::<ChainSpecT>(expected.as_execution_receipt().clone()),
            without_log_block_timestamps::<ChainSpecT>(actual.as_execution_receipt().clone()),
            "{:?}",
            expected_block
                .transactions()
                .get(expected.transaction_index() as usize)
                .expect("transaction index is valid")
        );
    }

    assert_eq!(replay_header, mined_header);

    Ok(())
}

async fn replicate_beacon_block_root_oracle_state<
    ChainSpecT: 'static
        + SyncProviderChainSpec<
            ExecutionReceipt<FilterLog>: Debug + PartialEq,
            Receipt: AsExecutionReceipt<ExecutionReceipt = ChainSpecT::ExecutionReceipt<FilterLog>>,
            RpcBlock<<ChainSpecT as RpcChainSpec>::RpcTransaction>: TryInto<
                EthBlockData<ChainSpecT::SignedTransaction>,
                Error: 'static,
            >,
        >,
>(
    block_number: u64,
    rpc_client: Arc<EthRpcClient<ChainSpecT, ChainSpecT::RpcReceipt, ChainSpecT::RpcTransaction>>,
    replay_header: &BlockHeader,
    state: &mut Box<dyn DynState>,
) -> Result<(), anyhow::Error> {
    let BeaconRootStorageSlots {
        timestamp_slot,
        beacon_root_slot,
    } = beacon_root_storage_slots(replay_header.timestamp);

    let timestamp_slot_fetch = rpc_client.get_storage_at(
        BEACON_ROOTS_ADDRESS,
        timestamp_slot,
        Some(BlockSpec::Number(block_number)),
    );
    let beacon_root_slot_fetch = rpc_client.get_storage_at(
        BEACON_ROOTS_ADDRESS,
        beacon_root_slot,
        Some(BlockSpec::Number(block_number)),
    );
    if let (Some(timestamp_value), Some(beacon_root_value)) =
        try_join!(timestamp_slot_fetch, beacon_root_slot_fetch)?
    {
        state.set_account_storage_slot(
            BEACON_ROOTS_ADDRESS,
            beacon_root_slot,
            beacon_root_value,
        )?;
        state.set_account_storage_slot(BEACON_ROOTS_ADDRESS, timestamp_slot, timestamp_value)?;
    }
    Ok(())
}

/// Forks the block at the provided block number and compares it with the
/// locally mined block header for that block without transactions.
///
/// It does not add the transactions of the block being replayed to keep it
/// lightweight. If you need to compare header values that change depending on
/// the transactions included in the block use `run_full_block` instead.
pub async fn assert_replay_header<
    ChainSpecT: 'static
        + SyncProviderChainSpec<
            ExecutionReceipt<FilterLog>: Debug + PartialEq,
            Receipt: AsExecutionReceipt<ExecutionReceipt = ChainSpecT::ExecutionReceipt<FilterLog>>,
            RpcBlock<<ChainSpecT as RpcChainSpec>::RpcTransaction>: TryInto<
                EthBlockData<ChainSpecT::SignedTransaction>,
                Error: 'static,
            >,
        >,
>(
    runtime: tokio::runtime::Handle,
    url: String,
    block_number: u64,
    header_overrides_constructor: impl FnOnce(
        &BlockHeader,
    ) -> HeaderOverrides<ChainSpecT::ProtocolHardfork>,
    header_validation: impl FnOnce(&BlockHeader, &PartialHeader) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let rpc_client = Arc::new(EthRpcClientForChainSpec::<ChainSpecT>::new(
        &url,
        edr_defaults::CACHE_DIR.into(),
        None,
    )?);
    let ForkedStateAndBlockchain {
        block_config,
        expected_block,
        prior_blockchain,
        prior_irregular_state,
    } = get_fork_state::<ChainSpecT>(runtime, rpc_client.clone(), block_number).await?;

    let replay_header = expected_block.block_header();

    let evm_config = EvmConfig {
        chain_id: prior_blockchain.chain_id(),
        disable_balance_check: false,
        disable_block_gas_limit: false,
        disable_eip3607: true,
        disable_nonce_check: false,
        limit_contract_code_size: None,
        transaction_execution_gas_bound: None,
    };

    let state = prior_blockchain
        .state_at_block_number(block_number - 1, prior_irregular_state.state_overrides())?;

    let custom_precompiles = HashMap::default();

    let builder = ChainSpecT::BlockBuilder::new_block_builder(
        &prior_blockchain,
        &block_config,
        state,
        &evm_config,
        BlockInputs {
            ommers: Vec::new(),
            withdrawals: expected_block.withdrawals().map(<[Withdrawal]>::to_vec),
        },
        header_overrides_constructor(replay_header),
        &custom_precompiles,
        None,
    )?;
    header_validation(replay_header, builder.header())
}

/// Implements full block tests for the provided chain specs.
/// ```ignore
/// use edr_block_header::{BlockHeader, HeaderOverrides};
/// use edr_chain_l1::L1ChainSpec;
/// use edr_test_block_replay::impl_full_block_tests;
/// use edr_test_utils::env::json_rpc_url_provider;
///
/// fn timestamp_overrides<HardforkT: Default>(replay_header: &BlockHeader) -> HeaderOverrides<HardforkT> {
///     HeaderOverrides {
///         timestamp: Some(replay_header.timestamp),
///         ..HeaderOverrides::default()
///     }
/// }
///
/// impl_full_block_tests! {
///     mainnet_byzantium => L1ChainSpec {
///         block_number: 4_370_001,
///         url: json_rpc_url_provider::ethereum_mainnet(),
///         header_overrides_constructor: timestamp_overrides,
///     },
/// }
/// ```
#[macro_export]
macro_rules! impl_full_block_tests {
    ($(
        $name:ident => $chain_spec:ident {
            block_number: $block_number:expr,
            url: $url:expr,
            header_overrides_constructor: $header_overrides_constructor:expr,
        },
    )+) => {
        $(
            $crate::pastey::item! {
                #[serial_test::serial]
                #[tokio::test(flavor = "multi_thread")]
                async fn [<full_block_ $name>]() -> anyhow::Result<()> {
                    let runtime = tokio::runtime::Handle::current();
                    let rpc_client = edr_rpc_eth::client::EthRpcClientForChainSpec::<$chain_spec>::new(&$url, edr_defaults::CACHE_DIR.into(), None)?;
                    $crate::run_full_block::<$chain_spec>(runtime, rpc_client, $block_number, $header_overrides_constructor).await
                }
            }
        )+
    }
}
