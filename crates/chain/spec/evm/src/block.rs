use edr_chain_spec::{BlobExcessGasAndPrice, BlockEnvConstructor, BlockEnvForHardfork, EvmSpecId};
use edr_eip7892::ScheduledBlobParams;
use edr_primitives::{Address, B256, U256};

use crate::BlockEnvTrait;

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
