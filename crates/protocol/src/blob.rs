use alloy_eips::eip7840::BlobParams;
use edr_chain_spec::{BlobExcessGasAndPrice, EvmSpecId};
use edr_eip7892::ScheduledBlobParams;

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

/// Returns the blob parameters in effect at the provided hardfork and
/// timestamp, including scheduled blob-parameter-only hardforks from Osaka.
pub fn blob_params_for_hardfork(
    evm_spec_id: EvmSpecId,
    timestamp: u64,
    scheduled_blob_params: Option<&ScheduledBlobParams>,
) -> BlobParams {
    if evm_spec_id >= EvmSpecId::OSAKA {
        if let Some(blob_param) = scheduled_blob_params
            .and_then(|params| params.active_scheduled_params_at_timestamp(timestamp))
        {
            *blob_param
        } else {
            BlobParams::osaka()
        }
    } else if evm_spec_id >= EvmSpecId::PRAGUE {
        BlobParams::prague()
    } else {
        BlobParams::cancun()
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use super::*;

    fn to_timestamp(time: SystemTime) -> u64 {
        time.duration_since(UNIX_EPOCH).unwrap().as_secs()
    }
    const ONE_HOUR: Duration = Duration::from_secs(60 * 60);
    const ONE_DAY: Duration = Duration::from_secs(60 * 6 * 24);

    #[test]
    fn test_blob_params_for_hardfork_should_not_return_bpo_values_before_osaka() {
        let now = to_timestamp(SystemTime::now());
        let an_hour_ago = to_timestamp(SystemTime::now().checked_sub(ONE_HOUR).unwrap());
        let scheduled_blob_params: ScheduledBlobParams =
            vec![(an_hour_ago, BlobParams::bpo1())].into();
        let blob_params =
            blob_params_for_hardfork(EvmSpecId::PRAGUE, now, Some(&scheduled_blob_params));
        assert_eq!(blob_params, BlobParams::prague());
    }

    #[test]
    fn test_blob_params_for_hardfork_should_not_return_bpo_values_after_osaka_if_not_activated_yet()
    {
        let now = to_timestamp(SystemTime::now());
        let in_one_hour = to_timestamp(SystemTime::now().checked_add(ONE_HOUR).unwrap());
        let scheduled_blob_params: ScheduledBlobParams =
            vec![(in_one_hour, BlobParams::bpo1())].into();
        let blob_params =
            blob_params_for_hardfork(EvmSpecId::OSAKA, now, Some(&scheduled_blob_params));
        assert_eq!(blob_params, BlobParams::osaka());
    }

    #[test]
    fn test_blob_params_for_hardfork_should_return_bpo_values_after_osaka_if_activated() {
        let now = to_timestamp(SystemTime::now());
        let an_hour_ago = to_timestamp(SystemTime::now().checked_sub(ONE_HOUR).unwrap());
        let scheduled_blob_params: ScheduledBlobParams =
            vec![(an_hour_ago, BlobParams::bpo1())].into();
        let blob_params =
            blob_params_for_hardfork(EvmSpecId::OSAKA, now, Some(&scheduled_blob_params));
        assert_eq!(blob_params, BlobParams::bpo1());
    }

    #[test]
    fn test_blob_params_for_hardfork_should_return_more_recent_activated_param() {
        let now = to_timestamp(SystemTime::now());
        let an_hour_ago = to_timestamp(SystemTime::now().checked_sub(ONE_HOUR).unwrap());
        let a_day_ago = to_timestamp(SystemTime::now().checked_sub(ONE_DAY).unwrap());
        let scheduled_blob_params: ScheduledBlobParams = vec![
            (an_hour_ago, BlobParams::bpo2()),
            (a_day_ago, BlobParams::bpo1()),
        ]
        .into();
        let blob_params =
            blob_params_for_hardfork(EvmSpecId::OSAKA, now, Some(&scheduled_blob_params));
        assert_eq!(blob_params, BlobParams::bpo2());
    }
}
