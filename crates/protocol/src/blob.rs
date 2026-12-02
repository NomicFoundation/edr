use alloy_eips::eip7840::BlobParams;
use edr_chain_spec::BlobExcessGasAndPrice;

/// Returns the excess blob gas together with the blob gas price it implies
/// under the provided blob parameters.
pub fn blob_excess_gas_and_price(
    excess_blob_gas: u64,
    blob_params: &BlobParams,
) -> BlobExcessGasAndPrice {
    BlobExcessGasAndPrice::new(
        excess_blob_gas,
        blob_params
            .update_fraction
            .try_into()
            .expect("blob update fraction is too large"),
    )
}
