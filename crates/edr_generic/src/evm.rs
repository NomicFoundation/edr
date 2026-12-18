use edr_chain_l1::L1EvmExecutor;
use edr_chain_spec::{BlobExcessGasAndPrice, BlockEnvForHardfork};
use edr_chain_spec_evm::{
    BlockEnvChainSpec, BlockEnvConstructor, BlockEnvTrait, EvmChainSpec, HeaderAndEvmSpec,
};
use edr_eip7892::ScheduledBlobParams;
use edr_primitives::{Address, B256, U256};
use edr_protocol::blob::{blob_excess_gas_and_price, blob_params_for_hardfork};

use crate::GenericChainSpec;

pub struct HeaderAndEvmSpecWithFallback<
    'header,
    BlockHeaderT: BlockEnvForHardfork<edr_chain_l1::Hardfork>,
> {
    inner: HeaderAndEvmSpec<'header, BlockHeaderT, edr_chain_l1::Hardfork>,
}

impl<'env, BlockHeaderT: BlockEnvForHardfork<edr_chain_l1::Hardfork>>
    BlockEnvConstructor<'env, edr_chain_l1::Hardfork, &'env BlockHeaderT>
    for HeaderAndEvmSpecWithFallback<'env, BlockHeaderT>
{
    fn new_block_env(
        header: &'env BlockHeaderT,
        hardfork: edr_chain_l1::Hardfork,
        scheduled_blob_params: Option<&'env ScheduledBlobParams>,
    ) -> Self {
        Self {
            inner: HeaderAndEvmSpec::new_block_env(header, hardfork, scheduled_blob_params),
        }
    }
}

impl<'header, BlockHeaderT: BlockEnvForHardfork<edr_chain_l1::Hardfork>> BlockEnvTrait
    for HeaderAndEvmSpecWithFallback<'header, BlockHeaderT>
{
    fn number(&self) -> U256 {
        self.inner.number()
    }

    fn beneficiary(&self) -> Address {
        self.inner.beneficiary()
    }

    fn timestamp(&self) -> U256 {
        self.inner.timestamp()
    }

    fn gas_limit(&self) -> u64 {
        self.inner.gas_limit()
    }

    fn basefee(&self) -> u64 {
        self.inner.basefee()
    }

    fn difficulty(&self) -> U256 {
        self.inner.difficulty()
    }

    fn prevrandao(&self) -> Option<B256> {
        self.inner.prevrandao()
    }

    fn slot_num(&self) -> u64 {
        self.inner.slot_num()
    }

    fn blob_excess_gas_and_price(&self) -> Option<BlobExcessGasAndPrice> {
        self.inner.blob_excess_gas_and_price().or_else(|| {
            // If the hardfork requires it, set ExcessGasAndPrice default value
            // see https://github.com/NomicFoundation/edr/issues/947
            if self.inner.hardfork >= edr_chain_l1::Hardfork::Cancun {
                let timestamp: u64 = self
                    .inner
                    .timestamp()
                    .try_into()
                    .expect("Timestamp must not exceed u64");
                let blob_params = blob_params_for_hardfork(
                    self.inner.hardfork.into(),
                    timestamp,
                    self.inner.scheduled_blob_params,
                );

                Some(blob_excess_gas_and_price(0u64, &blob_params))
            } else {
                None
            }
        })
    }
}

impl BlockEnvChainSpec for GenericChainSpec {
    type BlockEnv<'header, BlockHeaderT>
        = HeaderAndEvmSpecWithFallback<'header, BlockHeaderT>
    where
        BlockHeaderT: 'header + BlockEnvForHardfork<Self::ProtocolHardfork>;
}

impl EvmChainSpec for GenericChainSpec {
    type Evm = L1EvmExecutor;
}

#[cfg(test)]
mod tests {
    use alloy_eips::eip7840::BlobParams;
    use edr_block_header::{BlobGas, BlockHeader};
    use edr_primitives::{Address, Bloom, Bytes, B256, B64, U256};

    use super::*;

    fn build_block_header(blob_gas: Option<BlobGas>) -> BlockHeader {
        BlockHeader {
            parent_hash: B256::default(),
            ommers_hash: B256::default(),
            beneficiary: Address::default(),
            state_root: B256::default(),
            transactions_root: B256::default(),
            receipts_root: B256::default(),
            logs_bloom: Bloom::default(),
            difficulty: U256::default(),
            number: 124,
            gas_limit: u64::default(),
            gas_used: 1337,
            timestamp: 0,
            extra_data: Bytes::default(),
            mix_hash: B256::default(),
            nonce: B64::from(99u64),
            base_fee_per_gas: None,
            withdrawals_root: None,
            blob_gas,
            parent_beacon_block_root: None,
            requests_hash: Some(B256::random()),
            block_access_list_hash: None,
            slot_number: None,
        }
    }

    /// Requirement: `generic-blob-gas.missing-excess-blob-gas-defaults-to-zero`
    #[test]
    fn generic_block_constructor_should_default_excess_blob_gas_for_cancun() {
        let header = build_block_header(None); // No blob gas information
        let spec_id = edr_chain_l1::Hardfork::Cancun;

        let block = <GenericChainSpec as BlockEnvChainSpec>::BlockEnv::new_block_env(
            &header, spec_id, None,
        );
        assert_eq!(
            block.blob_excess_gas_and_price(),
            Some(blob_excess_gas_and_price(0u64, &BlobParams::cancun()))
        );
    }

    /// Requirement: `generic-blob-gas.missing-excess-blob-gas-defaults-to-zero`
    #[test]
    fn generic_block_constructor_should_default_excess_blob_gas_for_prague() {
        let header = build_block_header(None); // No blob gas information
        let spec_id = edr_chain_l1::Hardfork::Prague;

        let block = <GenericChainSpec as BlockEnvChainSpec>::BlockEnv::new_block_env(
            &header, spec_id, None,
        );
        assert_eq!(
            block.blob_excess_gas_and_price(),
            Some(blob_excess_gas_and_price(0u64, &BlobParams::prague()))
        );
    }

    /// Requirement: `generic-blob-gas.missing-excess-blob-gas-defaults-to-zero`
    #[test]
    fn generic_block_constructor_should_default_excess_blob_gas_for_osaka() {
        let header = build_block_header(None); // No blob gas information
        let spec_id = edr_chain_l1::Hardfork::Osaka;

        let block = <GenericChainSpec as BlockEnvChainSpec>::BlockEnv::new_block_env(
            &header, spec_id, None,
        );
        assert_eq!(
            block.blob_excess_gas_and_price(),
            Some(blob_excess_gas_and_price(0u64, &BlobParams::osaka()))
        );
    }

    #[test]
    fn generic_block_constructor_should_not_default_excess_blob_gas_before_cancun() {
        let header = build_block_header(None); // No blob gas information

        let block = <GenericChainSpec as BlockEnvChainSpec>::BlockEnv::new_block_env(
            &header,
            edr_chain_l1::Hardfork::Shanghai,
            None,
        );
        assert_eq!(block.blob_excess_gas_and_price(), None);
    }

    #[test]
    fn generic_block_constructor_should_use_existing_excess_blob_gas() {
        let excess_gas = 0x80000u64;
        let blob_gas = BlobGas {
            excess_gas,
            gas_used: 0x80000u64,
        };
        let header = build_block_header(Some(blob_gas)); // blob gas present
        let spec_id = edr_chain_l1::Hardfork::Cancun;

        let block = <GenericChainSpec as BlockEnvChainSpec>::BlockEnv::new_block_env(
            &header, spec_id, None,
        );

        let blob_excess_gas = block
            .blob_excess_gas_and_price()
            .expect("Blob excess gas should be set");
        assert_eq!(blob_excess_gas.excess_blob_gas, excess_gas);
    }
}
