use core::fmt::Debug;
use std::sync::Arc;

use edr_block_api::{EthBlockData, FetchBlockReceipts};
use edr_block_header::BlockHeader;
use edr_chain_config::ChainConfig;
use edr_chain_spec::{EvmTransactionValidationError, TransactionValidation};
use edr_chain_spec_block::{BlockChainSpec, SyncBlockChainSpec};
use edr_chain_spec_execution::ExecutionChainSpec;
use edr_chain_spec_receipt::ReceiptChainSpec;
use edr_chain_spec_rpc::{RpcChainSpec, RpcEthBlock, RpcTransaction, RpcTypeFrom};
use edr_eip1559::BaseFeeParams;
use edr_eip7892::ScheduledBlobParams;
use edr_primitives::{HashMap, B256, U256};
use edr_transaction::{Transaction, TransactionAndBlock, TransactionType};

/// Trait for specifying the types needed to implement a chain-specific JSON-RPC
/// provider.
pub trait ProviderChainSpec: BlockChainSpec<
        Block: 'static,
        ProtocolHardfork: 'static + Debug,
        LocalBlock: 'static
                        + FetchBlockReceipts<Arc<<Self as ReceiptChainSpec>::Receipt>, Error: Debug>,
        Receipt: 'static + TryFrom<<Self as RpcChainSpec>::RpcReceipt, Error: Send + Sync>,
        RpcBlock<B256>: RpcEthBlock,
        RpcReceipt: RpcTypeFrom<Self::Receipt, Hardfork = Self::ProtocolHardfork>,
        RpcTransaction: RpcTransaction
                            + RpcTypeFrom<
            TransactionAndBlock<Arc<Self::Block>, Self::SignedTransaction>,
            Hardfork = Self::ProtocolHardfork,
        >,
        SignedTransaction: 'static
                               + Clone
                               + Debug
                               + Transaction
                               + TransactionType
                               + TransactionValidation<
            ValidationError: From<EvmTransactionValidationError> + PartialEq,
        >,
    > + BlockChainSpec<
        RpcBlock<<Self as RpcChainSpec>::RpcTransaction>: RpcEthBlock
                                                              + TryInto<
            EthBlockData<Self::SignedTransaction>,
            Error: Send + Sync + std::error::Error,
        >,
    > + ExecutionChainSpec
{
    /// Returns the chain configurations for this chain type.
    fn chain_configs() -> &'static HashMap<u64, ChainConfig<Self::ProtocolHardfork>>;

    /// Returns the default base fee params to fallback to for the given spec
    fn default_base_fee_params() -> &'static BaseFeeParams<Self::ProtocolHardfork>;

    /// Returns the difficulty of a block when it is not overridden.
    ///
    /// `parent` is absent for a genesis block.
    fn default_block_difficulty(
        hardfork: Self::ProtocolHardfork,
        parent: Option<&BlockHeader>,
        block_number: u64,
        block_timestamp: u64,
    ) -> U256;

    /// Returns the default scheduled blob params to fallback to for the given
    /// spec
    fn default_schedulded_blob_params() -> Option<ScheduledBlobParams>;

    /// Returns the `base_fee_per_gas` for the next block.
    fn next_base_fee_per_gas(
        header: &BlockHeader,
        hardfork: Self::ProtocolHardfork,
        default_base_fee_params: &BaseFeeParams<Self::ProtocolHardfork>,
    ) -> u128;
}

/// Trait for [`ProviderChainSpec`] that meets all requirements for synchronous
/// operations.
pub trait SyncProviderChainSpec: ProviderChainSpec + SyncBlockChainSpec {}

impl<ChainSpecT: ProviderChainSpec + SyncBlockChainSpec> SyncProviderChainSpec for ChainSpecT {}
