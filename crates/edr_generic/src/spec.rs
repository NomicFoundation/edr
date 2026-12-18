use std::sync::Arc;

use edr_block_api::{sync::SyncBlock, GenesisBlockFactory, GenesisBlockOptions};
use edr_block_header::{BlockConfig, BlockHeader};
use edr_block_local::EthLocalBlock;
use edr_block_remote::FetchRemoteReceiptError;
use edr_blockchain_api::BlockHashByNumber;
use edr_chain_config::ChainConfig;
use edr_chain_l1::{
    block::L1BlockBuilder,
    receipt::L1BlockReceipt,
    rpc::{call::L1CallRequest, transaction::L1RpcTransactionRequest},
    L1ChainSpec, L1_GENESIS_BLOCK_EXTRA_DATA,
};
use edr_chain_spec::{
    BlockContext, BlockEnvForHardfork, ChainSpec, ContextChainSpec, EvmHardforkChainSpec,
    EvmSpecId, ProtocolHardforkChainSpec, TransactionValidation,
};
use edr_chain_spec_block::BlockChainSpec;
use edr_chain_spec_evm::{
    BlockEnvChainSpec, BlockEnvConstructor, CfgEnv, DatabaseComponentError, TransactionError,
};
use edr_chain_spec_execution::ExecutionChainSpec;
use edr_chain_spec_provider::ProviderChainSpec;
use edr_chain_spec_receipt::ReceiptChainSpec;
use edr_chain_spec_rpc::{RpcBlockChainSpec, RpcChainSpec};
use edr_eip1559::BaseFeeParams;
use edr_eip7892::ScheduledBlobParams;
use edr_evm::ExecutionResultAndStateWithMetadata;
use edr_observability::{
    DebugTraceRequest, DebugTracedExecution, DebugTracedExecutionErrorForChainSpec,
    EvmObserverConfig, ObservedExecution, ObservedExecutionErrorForChainSpec,
};
use edr_precompile::PrecompileFn;
use edr_primitives::{Address, Bytes, HashMap, U256};
use edr_provider::{time::TimeSinceEpoch, ProviderSpec, TransactionFailureReason};
use edr_receipt::{log::FilterLog, ExecutionReceiptChainSpec};
use edr_state_api::{State, StateDiff};

use crate::{
    eip2718::TypedEnvelope,
    receipt::GenericExecutionReceiptBuilder,
    rpc::{
        block::GenericRpcBlock, receipt::GenericRpcTransactionReceipt,
        transaction::GenericRpcTransactionWithSignature,
    },
    GenericChainSpec,
};

impl BlockChainSpec for GenericChainSpec {
    type Block =
        dyn SyncBlock<Arc<Self::Receipt>, Self::SignedTransaction, Error = Self::FetchReceiptError>;

    type BlockBuilder<'builder, BlockchainErrorT: 'static + std::error::Error + Send + Sync> =
        L1BlockBuilder<
            'builder,
            Self::Receipt,
            Self::Block,
            BlockchainErrorT,
            Self,
            Self::ExecutionReceiptBuilder,
            Self,
            Self::LocalBlock,
        >;

    type FetchReceiptError =
        FetchRemoteReceiptError<<Self::Receipt as TryFrom<Self::RpcReceipt>>::Error>;
}

impl ChainSpec for GenericChainSpec {
    type HaltReason = edr_chain_l1::HaltReason;
    type SignedTransaction = crate::transaction::SignedTransactionWithFallbackToPostEip155;
}

impl ContextChainSpec for GenericChainSpec {
    type Context = ();
}

impl ExecutionChainSpec for GenericChainSpec {
    fn dry_run<
        BlockHeaderT: BlockEnvForHardfork<Self::ProtocolHardfork>,
        BlockchainT: BlockHashByNumber<Error: 'static + std::error::Error + Send + Sync>,
        StateT: State<Error: 'static + std::error::Error + Send + Sync>,
    >(
        blockchain: BlockchainT,
        state: StateT,
        cfg: CfgEnv<Self::ProtocolHardfork>,
        transaction: Self::SignedTransaction,
        block_context: &BlockContext<'_, BlockHeaderT>,
        custom_precompiles: &HashMap<Address, PrecompileFn>,
    ) -> Result<
        ExecutionResultAndStateWithMetadata<Self::HaltReason>,
        TransactionError<
            DatabaseComponentError<BlockchainT::Error, StateT::Error>,
            <Self::SignedTransaction as TransactionValidation>::ValidationError,
        >,
    > {
        let block_env = <Self as BlockEnvChainSpec>::BlockEnv::new_block_env(
            block_context.header,
            cfg.spec,
            block_context.scheduled_blob_params,
        );

        edr_evm::dry_run::<Self, _, _, _>(
            blockchain,
            state,
            cfg,
            transaction,
            block_env,
            custom_precompiles,
        )
    }

    fn dry_run_debug_traced<
        BlockHeaderT: BlockEnvForHardfork<Self::ProtocolHardfork>,
        BlockchainT: BlockHashByNumber<Error: 'static + std::error::Error + Send + Sync>,
        StateT: State<Error: 'static + std::error::Error + Send + Sync>,
    >(
        blockchain: BlockchainT,
        state: StateT,
        cfg: CfgEnv<Self::ProtocolHardfork>,
        transaction: Self::SignedTransaction,
        block_context: &BlockContext<'_, BlockHeaderT>,
        custom_precompiles: &HashMap<Address, PrecompileFn>,
        observer_config: EvmObserverConfig,
        debug_trace: DebugTraceRequest,
    ) -> Result<
        DebugTracedExecution<Self::HaltReason>,
        DebugTracedExecutionErrorForChainSpec<Self, BlockchainT::Error, StateT::Error>,
    > {
        let block_env = <Self as BlockEnvChainSpec>::BlockEnv::new_block_env(
            block_context.header,
            cfg.spec,
            block_context.scheduled_blob_params,
        );

        edr_observability::revm::dry_run_debug_traced::<Self, _, _, _>(
            blockchain,
            state,
            cfg,
            transaction,
            block_env,
            custom_precompiles,
            observer_config,
            debug_trace,
        )
    }

    fn dry_run_observed<
        BlockHeaderT: BlockEnvForHardfork<Self::ProtocolHardfork>,
        BlockchainT: BlockHashByNumber<Error: 'static + std::error::Error + Send + Sync>,
        StateT: State<Error: 'static + std::error::Error + Send + Sync>,
    >(
        blockchain: BlockchainT,
        state: StateT,
        cfg: CfgEnv<Self::ProtocolHardfork>,
        transaction: Self::SignedTransaction,
        block_context: &BlockContext<'_, BlockHeaderT>,
        custom_precompiles: &HashMap<Address, PrecompileFn>,
        observer_config: EvmObserverConfig,
    ) -> Result<
        ObservedExecution<Self::HaltReason>,
        ObservedExecutionErrorForChainSpec<Self, BlockchainT::Error, StateT::Error>,
    > {
        let block_env = <Self as BlockEnvChainSpec>::BlockEnv::new_block_env(
            block_context.header,
            cfg.spec,
            block_context.scheduled_blob_params,
        );

        edr_observability::revm::dry_run_observed::<Self, _, _, _>(
            blockchain,
            state,
            cfg,
            transaction,
            block_env,
            custom_precompiles,
            observer_config,
        )
    }
}

impl ExecutionReceiptChainSpec for GenericChainSpec {
    type ExecutionReceipt<LogT> = TypedEnvelope<edr_receipt::Execution<LogT>>;
}

impl GenesisBlockFactory for GenericChainSpec {
    type GenesisBlockCreationError =
        <L1ChainSpec as GenesisBlockFactory>::GenesisBlockCreationError;

    type LocalBlock = EthLocalBlock<
        <Self as ReceiptChainSpec>::Receipt,
        <Self as BlockChainSpec>::FetchReceiptError,
        Self::ProtocolHardfork,
        <Self as ChainSpec>::SignedTransaction,
    >;

    fn genesis_block(
        genesis_diff: StateDiff,
        block_config: &BlockConfig<Self::ProtocolHardfork>,
        mut options: GenesisBlockOptions<Self::ProtocolHardfork>,
    ) -> Result<Self::LocalBlock, Self::GenesisBlockCreationError> {
        // If no option is provided, use the default extra data for L1 Ethereum.
        options.extra_data = Some(
            options
                .extra_data
                .unwrap_or(Bytes::copy_from_slice(L1_GENESIS_BLOCK_EXTRA_DATA)),
        );

        EthLocalBlock::with_genesis_state(genesis_diff.into(), block_config, options)
    }
}

impl EvmHardforkChainSpec for GenericChainSpec {
    type EvmHardfork = EvmSpecId;
}

impl ProtocolHardforkChainSpec for GenericChainSpec {
    type ProtocolHardfork = edr_chain_l1::Hardfork;
}

impl ProviderChainSpec for GenericChainSpec {
    fn chain_configs() -> &'static HashMap<u64, ChainConfig<Self::ProtocolHardfork>> {
        L1ChainSpec::chain_configs()
    }

    fn default_base_fee_params() -> &'static BaseFeeParams<Self::ProtocolHardfork> {
        L1ChainSpec::default_base_fee_params()
    }

    fn default_block_difficulty(
        hardfork: Self::ProtocolHardfork,
        parent: Option<&BlockHeader>,
        block_number: u64,
        block_timestamp: u64,
    ) -> U256 {
        L1ChainSpec::default_block_difficulty(hardfork, parent, block_number, block_timestamp)
    }

    fn next_base_fee_per_gas(
        header: &BlockHeader,
        hardfork: Self::ProtocolHardfork,
        default_base_fee_params: &BaseFeeParams<Self::ProtocolHardfork>,
    ) -> u128 {
        L1ChainSpec::next_base_fee_per_gas(header, hardfork, default_base_fee_params)
    }

    fn default_schedulded_blob_params() -> Option<ScheduledBlobParams> {
        L1ChainSpec::default_schedulded_blob_params()
    }
}

impl ReceiptChainSpec for GenericChainSpec {
    type ExecutionReceiptBuilder = GenericExecutionReceiptBuilder;

    type Receipt = L1BlockReceipt<<Self as ExecutionReceiptChainSpec>::ExecutionReceipt<FilterLog>>;
}

impl RpcBlockChainSpec for GenericChainSpec {
    type RpcBlock<DataT>
        = GenericRpcBlock<DataT>
    where
        DataT: serde::de::DeserializeOwned + serde::Serialize;
}

impl RpcChainSpec for GenericChainSpec {
    type RpcCallRequest = L1CallRequest;
    type RpcReceipt = GenericRpcTransactionReceipt;
    type RpcTransaction = GenericRpcTransactionWithSignature;
    type RpcTransactionRequest = L1RpcTransactionRequest;
}

impl<TimerT: Clone + TimeSinceEpoch> ProviderSpec<TimerT> for GenericChainSpec {
    type PooledTransaction = edr_chain_l1::L1PooledTransaction;
    type TransactionRequest = crate::transaction::GenericTransactionRequest;

    fn cast_halt_reason(reason: Self::HaltReason) -> TransactionFailureReason<Self::HaltReason> {
        <L1ChainSpec as ProviderSpec<TimerT>>::cast_halt_reason(reason)
    }
}
