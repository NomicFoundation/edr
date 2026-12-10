use edr_chain_spec::{
    BlobExcessGasAndPrice, BlockEnvForHardfork, EvmSpecId, ProtocolHardforkChainSpec,
};
use edr_eip7892::ScheduledBlobParams;
use edr_primitives::{Address, B256, U256};

use crate::BlockEnvTrait;

/// Trait for specifying the types representing a chain's block environment.
pub trait BlockEnvChainSpec: ProtocolHardforkChainSpec {
    /// Type representing a block environment; i.e. the header of the block
    /// (being mined) and its hardfork.
    type BlockEnv<'env, BlockHeaderT>: BlockEnvConstructor<
        'env,
        Self::ProtocolHardfork,
        &'env BlockHeaderT,
    >
    where
        BlockHeaderT: 'env + BlockEnvForHardfork<Self::ProtocolHardfork>;
}

/// A trait for constructing a (partial) block header into an EVM block.
pub trait BlockEnvConstructor<'constructor, HardforkT, HeaderT> {
    /// Converts the instance into an EVM block.
    fn new_block_env(
        header: HeaderT,
        hardfork: HardforkT,
        scheduled_blob_params: Option<&'constructor ScheduledBlobParams>,
    ) -> Self;
}

/// Wrapper type combining a header with its associated hardfork.
///
/// Both are needed to implement the [`BlockEnvTrait`] trait.
pub struct HeaderAndEvmSpec<'env, BlockHeaderT: BlockEnvForHardfork<HardforkT>, HardforkT> {
    pub hardfork: HardforkT,
    pub header: &'env BlockHeaderT,
    pub scheduled_blob_params: Option<&'env ScheduledBlobParams>,
}

impl<'env, HardforkT, BlockHeaderT: BlockEnvForHardfork<HardforkT>>
    BlockEnvConstructor<'env, HardforkT, &'env BlockHeaderT>
    for HeaderAndEvmSpec<'env, BlockHeaderT, HardforkT>
{
    fn new_block_env(
        header: &'env BlockHeaderT,
        hardfork: HardforkT,
        scheduled_blob_params: Option<&'env ScheduledBlobParams>,
    ) -> HeaderAndEvmSpec<'env, BlockHeaderT, HardforkT> {
        HeaderAndEvmSpec {
            hardfork,
            header,
            scheduled_blob_params,
        }
    }
}

impl<HardforkT: Clone + Into<EvmSpecId>, BlockHeaderT: BlockEnvForHardfork<HardforkT>> BlockEnvTrait
    for HeaderAndEvmSpec<'_, BlockHeaderT, HardforkT>
{
    fn number(&self) -> U256 {
        self.header.number_for_hardfork(self.hardfork.clone())
    }

    fn beneficiary(&self) -> Address {
        self.header.beneficiary_for_hardfork(self.hardfork.clone())
    }

    fn timestamp(&self) -> U256 {
        self.header.timestamp_for_hardfork(self.hardfork.clone())
    }

    fn gas_limit(&self) -> u64 {
        self.header.gas_limit_for_hardfork(self.hardfork.clone())
    }

    fn basefee(&self) -> u64 {
        self.header.basefee_for_hardfork(self.hardfork.clone())
    }

    fn difficulty(&self) -> U256 {
        self.header.difficulty_for_hardfork(self.hardfork.clone())
    }

    fn prevrandao(&self) -> Option<B256> {
        self.header.prevrandao_for_hardfork(self.hardfork.clone())
    }

    fn blob_excess_gas_and_price(&self) -> Option<BlobExcessGasAndPrice> {
        self.header.blob_excess_gas_and_price_for_hardfork(
            self.hardfork.clone(),
            self.scheduled_blob_params,
        )
    }

    fn slot_num(&self) -> u64 {
        self.header.slot_number_for_hardfork(self.hardfork.clone())
    }
}
