use edr_chain_l1::rpc::{call::L1CallRequest, TransactionRequest};
use edr_chain_spec::{EvmSpecId, ExecutableTransaction, Transaction};
use edr_eth::{Blob, BlockSpec, BlockTag, PreEip1898BlockSpec};
use edr_primitives::{eip3860, eip7954, Address, Bytes, B256};
use edr_protocol::transaction::validate_intrinsic_gas;
use edr_transaction::TxKind;

use crate::{
    data::ProviderData,
    error::{ProviderErrorForChainSpec, TransactionCreationError},
    spec::HardforkValidationData,
    time::TimeSinceEpoch,
    ProviderError, ProviderSpec, SyncProviderSpec,
};

impl HardforkValidationData for TransactionRequest {
    fn to(&self) -> Option<&Address> {
        self.to.as_ref()
    }

    fn gas_price(&self) -> Option<&u128> {
        self.gas_price.as_ref()
    }

    fn max_fee_per_gas(&self) -> Option<&u128> {
        self.max_fee_per_gas.as_ref()
    }

    fn max_priority_fee_per_gas(&self) -> Option<&u128> {
        self.max_priority_fee_per_gas.as_ref()
    }

    fn access_list(&self) -> Option<&Vec<edr_eip2930::AccessListItem>> {
        self.access_list.as_ref()
    }

    fn blobs(&self) -> Option<&Vec<Blob>> {
        self.blobs.as_ref()
    }

    fn blob_hashes(&self) -> Option<&Vec<B256>> {
        self.blob_hashes.as_ref()
    }

    fn authorization_list(&self) -> Option<&Vec<edr_eip7702::SignedAuthorization>> {
        self.authorization_list.as_ref()
    }
}

impl HardforkValidationData for L1CallRequest {
    fn to(&self) -> Option<&Address> {
        self.to.as_ref()
    }

    fn gas_price(&self) -> Option<&u128> {
        self.gas_price.as_ref()
    }

    fn max_fee_per_gas(&self) -> Option<&u128> {
        self.max_fee_per_gas.as_ref()
    }

    fn max_priority_fee_per_gas(&self) -> Option<&u128> {
        self.max_priority_fee_per_gas.as_ref()
    }

    fn access_list(&self) -> Option<&Vec<edr_eip2930::AccessListItem>> {
        self.access_list.as_ref()
    }

    fn blobs(&self) -> Option<&Vec<Blob>> {
        self.blobs.as_ref()
    }

    fn blob_hashes(&self) -> Option<&Vec<B256>> {
        self.blob_hashes.as_ref()
    }

    fn authorization_list(&self) -> Option<&Vec<edr_eip7702::SignedAuthorization>> {
        self.authorization_list.as_ref()
    }
}

impl HardforkValidationData for edr_chain_l1::L1PooledTransaction {
    fn to(&self) -> Option<&Address> {
        Some(self.caller())
    }

    fn gas_price(&self) -> Option<&u128> {
        match self {
            edr_chain_l1::L1PooledTransaction::PreEip155Legacy(tx) => Some(&tx.gas_price),
            edr_chain_l1::L1PooledTransaction::PostEip155Legacy(tx) => Some(&tx.gas_price),
            edr_chain_l1::L1PooledTransaction::Eip2930(tx) => Some(&tx.gas_price),
            edr_chain_l1::L1PooledTransaction::Eip1559(_)
            | edr_chain_l1::L1PooledTransaction::Eip4844(_)
            | edr_chain_l1::L1PooledTransaction::Eip7702(_) => None,
        }
    }

    fn max_fee_per_gas(&self) -> Option<&u128> {
        ExecutableTransaction::max_fee_per_gas(self)
    }

    fn max_priority_fee_per_gas(&self) -> Option<&u128> {
        ExecutableTransaction::max_priority_fee_per_gas(self)
    }

    fn access_list(&self) -> Option<&Vec<edr_eip2930::AccessListItem>> {
        match self {
            edr_chain_l1::L1PooledTransaction::PreEip155Legacy(_)
            | edr_chain_l1::L1PooledTransaction::PostEip155Legacy(_) => None,
            edr_chain_l1::L1PooledTransaction::Eip2930(tx) => Some(tx.access_list.0.as_ref()),
            edr_chain_l1::L1PooledTransaction::Eip1559(tx) => Some(tx.access_list.0.as_ref()),
            edr_chain_l1::L1PooledTransaction::Eip4844(tx) => Some(&tx.payload().access_list),
            edr_chain_l1::L1PooledTransaction::Eip7702(tx) => Some(tx.access_list.0.as_ref()),
        }
    }

    fn blobs(&self) -> Option<&Vec<Blob>> {
        match self {
            edr_chain_l1::L1PooledTransaction::Eip4844(tx) => Some(tx.blobs_ref()),
            _ => None,
        }
    }

    fn blob_hashes(&self) -> Option<&Vec<B256>> {
        match self {
            edr_chain_l1::L1PooledTransaction::Eip4844(tx) => Some(&tx.payload().blob_hashes),
            _ => None,
        }
    }

    fn authorization_list(&self) -> Option<&Vec<edr_eip7702::SignedAuthorization>> {
        match self {
            edr_chain_l1::L1PooledTransaction::Eip7702(tx) => Some(tx.authorization_list.as_ref()),
            _ => None,
        }
    }
}

/// Validates a `TransactionRequest` against the provided `ProviderData`.
pub fn validate_send_transaction_request<
    ChainSpecT: SyncProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch,
>(
    data: &ProviderData<ChainSpecT, TimerT>,
    request: &TransactionRequest,
) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
    if let Some(chain_id) = request.chain_id {
        let expected = data.chain_id();
        if chain_id != expected {
            return Err(ProviderError::InvalidChainId {
                expected,
                actual: chain_id,
            });
        }
    }

    if let Some(request_data) = &request.data {
        validate_max_initcode_size::<ChainSpecT, TimerT>(
            data.hardfork(),
            data.allow_unlimited_initcode_size(),
            request.to.as_ref(),
            request_data,
        )?;
    }

    if request.blob_hashes.is_some() || request.blobs.is_some() {
        return Err(ProviderError::Eip4844TransactionUnsupported);
    }

    if let Some(transaction_type) = request.transaction_type
        && transaction_type == u8::from(edr_chain_l1::L1TransactionType::Eip4844)
    {
        return Err(ProviderError::Eip4844TransactionUnsupported);
    }

    validate_transaction_and_call_request::<ChainSpecT, TimerT>(data.hardfork(), request).map_err(|err| match err {
        ProviderError::UnsupportedEIP1559Parameters {
            minimum_hardfork, ..
        } => ProviderError::InvalidArgument(format!("\
EIP-1559 style fee params (maxFeePerGas or maxPriorityFeePerGas) received but they are not supported by the current hardfork.

You can use them by running Hardhat Network with 'hardfork' {minimum_hardfork:?} or later.
        ")),
        err => err,
    })
}

fn validate_transaction_spec<ChainSpecT: ProviderSpec<TimerT>, TimerT: Clone + TimeSinceEpoch>(
    hardfork: ChainSpecT::ProtocolHardfork,
    value: &impl HardforkValidationData,
) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
    let spec_id = hardfork.into();
    if spec_id < EvmSpecId::BERLIN && value.access_list().is_some() {
        return Err(ProviderError::UnsupportedAccessListParameter {
            current_hardfork: spec_id,
            minimum_hardfork: EvmSpecId::BERLIN,
        });
    }

    if spec_id < EvmSpecId::LONDON
        && (value.max_fee_per_gas().is_some() || value.max_priority_fee_per_gas().is_some())
    {
        return Err(ProviderError::UnsupportedEIP1559Parameters {
            current_hardfork: spec_id,
            minimum_hardfork: EvmSpecId::BERLIN,
        });
    }

    if spec_id < EvmSpecId::CANCUN && (value.blobs().is_some() || value.blob_hashes().is_some()) {
        return Err(ProviderError::UnsupportedEIP4844Parameters {
            current_hardfork: spec_id,
            minimum_hardfork: EvmSpecId::CANCUN,
        });
    }

    if spec_id < EvmSpecId::PRAGUE && value.authorization_list().is_some() {
        return Err(ProviderError::UnsupportedEip7702Parameters {
            current_hardfork: spec_id,
        });
    }

    if value.gas_price().is_some() {
        if value.max_fee_per_gas().is_some() {
            return Err(ProviderError::InvalidTransactionInput(
                "Cannot send both gasPrice and maxFeePerGas params".to_string(),
            ));
        }

        if value.max_priority_fee_per_gas().is_some() {
            return Err(ProviderError::InvalidTransactionInput(
                "Cannot send both gasPrice and maxPriorityFeePerGas".to_string(),
            ));
        }

        if value.blobs().is_some() {
            return Err(ProviderError::InvalidTransactionInput(
                "Cannot send both gasPrice and blobs".to_string(),
            ));
        }

        if value.blob_hashes().is_some() {
            return Err(ProviderError::InvalidTransactionInput(
                "Cannot send both gasPrice and blobHashes".to_string(),
            ));
        }

        if value.authorization_list().is_some() {
            return Err(ProviderError::InvalidTransactionInput(
                "Cannot send both gasPrice and authorizationList".to_string(),
            ));
        }
    }

    if let Some(max_fee_per_gas) = value.max_fee_per_gas()
        && let Some(max_priority_fee_per_gas) = value.max_priority_fee_per_gas()
        && max_priority_fee_per_gas > max_fee_per_gas
    {
        return Err(ProviderError::InvalidTransactionInput(format!(
            "maxPriorityFeePerGas ({max_priority_fee_per_gas}) is bigger than maxFeePerGas ({max_fee_per_gas})"
        )));
    }

    if (value.blobs().is_some() || value.blob_hashes().is_some()) && value.to().is_none() {
        return Err(ProviderError::Eip4844TransactionMissingReceiver);
    }

    if let Some(authorization_list) = value.authorization_list() {
        if value.to().is_none() {
            return Err(ProviderError::Eip7702TransactionMissingReceiver);
        }

        if authorization_list.is_empty() {
            return Err(ProviderError::Eip7702TransactionWithoutAuthorizations);
        }
    }

    Ok(())
}

/// Validates a `L1CallRequest` and `BlockSpec` against the provided hardfork.
pub fn validate_call_request<ChainSpecT: ProviderSpec<TimerT>, TimerT: Clone + TimeSinceEpoch>(
    hardfork: ChainSpecT::ProtocolHardfork,
    call_request: &L1CallRequest,
    block_spec: &BlockSpec,
) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
    validate_post_merge_block_tags::<ChainSpecT, TimerT>(hardfork.clone(), block_spec)?;

    if call_request.blobs.is_some() | call_request.blob_hashes.is_some() {
        return Err(ProviderError::Eip4844CallRequestUnsupported);
    }

    validate_transaction_and_call_request::<ChainSpecT, TimerT>(
        hardfork,
        call_request
    ).map_err(|err| match err {
        ProviderError::UnsupportedEIP1559Parameters {
            minimum_hardfork, ..
        } => ProviderError::InvalidArgument(format!("\
EIP-1559 style fee params (maxFeePerGas or maxPriorityFeePerGas) received but they are not supported by the current hardfork.

You can use them by running Hardhat Network with 'hardfork' {minimum_hardfork:?} or later.
        ")),
        err => err,
    })
}

pub(crate) fn validate_transaction_and_call_request<
    ChainSpecT: ProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch,
>(
    hardfork: ChainSpecT::ProtocolHardfork,
    validation_data: &impl HardforkValidationData,
) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
    validate_transaction_spec::<ChainSpecT, TimerT>(hardfork, validation_data).map_err(|err| {
        match err {
            ProviderError::UnsupportedAccessListParameter {
                minimum_hardfork, ..
            } => ProviderError::InvalidArgument(format!(
                "\
Access list received but is not supported by the current hardfork. 

You can use them by running Hardhat Network with 'hardfork' {minimum_hardfork:?} or later.
        "
            )),
            err => err,
        }
    })
}

/// Validates a transaction before it's sent or run.
///
/// `None` disables the EIP-7825 check on execution gas.
pub(crate) fn validate_transaction<TransactionT: Transaction>(
    transaction: TransactionT,
    spec_id: EvmSpecId,
    transaction_execution_gas_bound: Option<u64>,
) -> Result<TransactionT, TransactionCreationError> {
    if transaction.kind() == TxKind::Create && transaction.input().is_empty() {
        return Err(TransactionCreationError::ContractMissingData);
    }

    validate_intrinsic_gas(&transaction, spec_id, transaction_execution_gas_bound)?;

    Ok(transaction)
}

/// Validates the init code size of a deployment transaction against the
/// hardfork's limit.
pub(crate) fn validate_max_initcode_size<
    ChainSpecT: ProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch,
>(
    hardfork: ChainSpecT::ProtocolHardfork,
    allow_unlimited_initcode_size: bool,
    to: Option<&Address>,
    data: &Bytes,
) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
    if to.is_some() || allow_unlimited_initcode_size {
        return Ok(());
    }

    if let Some(max_initcode_size) = max_initcode_size_for_hardfork(hardfork.into())
        && data.len() > max_initcode_size
    {
        return Err(ProviderError::InvalidArgument(format!("
Trying to send a deployment transaction whose init code length is {}. The max length allowed by the current hardfork is {max_initcode_size}.

Enable the 'allowUnlimitedContractSize' option to allow init codes of any length.", data.len())));
    }

    Ok(())
}

/// The init code size limit of the hardfork: EIP-3860's from Shanghai, raised
/// by EIP-7954 at Amsterdam, or `None` before any limit existed.
fn max_initcode_size_for_hardfork(evm_spec_id: EvmSpecId) -> Option<usize> {
    if evm_spec_id >= EvmSpecId::AMSTERDAM {
        Some(eip7954::MAX_INITCODE_SIZE)
    } else if evm_spec_id >= EvmSpecId::SHANGHAI {
        Some(eip3860::MAX_INITCODE_SIZE)
    } else {
        None
    }
}

pub enum ValidationBlockSpec<'a> {
    PreEip1898(&'a PreEip1898BlockSpec),
    PostEip1898(&'a BlockSpec),
}

impl<'a> From<&'a PreEip1898BlockSpec> for ValidationBlockSpec<'a> {
    fn from(value: &'a PreEip1898BlockSpec) -> Self {
        Self::PreEip1898(value)
    }
}

impl<'a> From<&'a BlockSpec> for ValidationBlockSpec<'a> {
    fn from(value: &'a BlockSpec) -> Self {
        Self::PostEip1898(value)
    }
}

impl<'a> From<ValidationBlockSpec<'a>> for BlockSpec {
    fn from(value: ValidationBlockSpec<'a>) -> Self {
        match value {
            ValidationBlockSpec::PreEip1898(PreEip1898BlockSpec::Number(block_number)) => {
                BlockSpec::Number(*block_number)
            }
            ValidationBlockSpec::PreEip1898(PreEip1898BlockSpec::Tag(block_tag)) => {
                BlockSpec::Tag(*block_tag)
            }
            ValidationBlockSpec::PostEip1898(block_spec) => block_spec.clone(),
        }
    }
}

pub(crate) fn validate_post_merge_block_tags<
    'a,
    ChainSpecT: ProviderSpec<TimerT>,
    TimerT: Clone + TimeSinceEpoch,
>(
    hardfork: ChainSpecT::ProtocolHardfork,
    block_spec: impl Into<ValidationBlockSpec<'a>>,
) -> Result<(), ProviderErrorForChainSpec<ChainSpecT>> {
    let block_spec: ValidationBlockSpec<'a> = block_spec.into();

    let evm_spec_id: EvmSpecId = hardfork.clone().into();

    if evm_spec_id < EvmSpecId::MERGE {
        match block_spec {
            ValidationBlockSpec::PreEip1898(PreEip1898BlockSpec::Tag(
                tag @ (BlockTag::Safe | BlockTag::Finalized),
            ))
            | ValidationBlockSpec::PostEip1898(BlockSpec::Tag(
                tag @ (BlockTag::Safe | BlockTag::Finalized),
            )) => {
                return Err(ProviderError::InvalidBlockTag {
                    block_tag: *tag,
                    hardfork,
                });
            }
            _ => (),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use edr_chain_l1::L1ChainSpec;
    use edr_primitives::U256;

    use super::*;
    use crate::time::CurrentTime;

    fn assert_mixed_eip_1559_parameters(spec: edr_chain_l1::Hardfork) {
        let mixed_request = TransactionRequest {
            from: Address::ZERO,
            gas_price: Some(0),
            max_fee_per_gas: Some(0),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(spec, &mixed_request),
            Err(ProviderError::InvalidTransactionInput(_))
        ));

        let mixed_request = TransactionRequest {
            from: Address::ZERO,
            gas_price: Some(0),
            max_priority_fee_per_gas: Some(0),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(spec, &mixed_request),
            Err(ProviderError::InvalidTransactionInput(_))
        ));

        let request_with_too_low_max_fee = TransactionRequest {
            from: Address::ZERO,
            max_fee_per_gas: Some(0),
            max_priority_fee_per_gas: Some(1),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(
                spec,
                &request_with_too_low_max_fee
            ),
            Err(ProviderError::InvalidTransactionInput(_))
        ));
    }

    fn assert_unsupported_eip_1559_parameters(spec: edr_chain_l1::Hardfork) {
        let eip_1559_request = TransactionRequest {
            from: Address::ZERO,
            max_fee_per_gas: Some(0),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(spec, &eip_1559_request),
            Err(ProviderError::UnsupportedEIP1559Parameters { .. })
        ));

        let eip_1559_request = TransactionRequest {
            from: Address::ZERO,
            max_priority_fee_per_gas: Some(0),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(spec, &eip_1559_request),
            Err(ProviderError::UnsupportedEIP1559Parameters { .. })
        ));
    }

    fn assert_unsupported_eip_4844_parameters(spec: edr_chain_l1::Hardfork) {
        let eip_4844_request = TransactionRequest {
            from: Address::ZERO,
            blobs: Some(Vec::new()),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(spec, &eip_4844_request),
            Err(ProviderError::UnsupportedEIP4844Parameters { .. })
        ));

        let eip_4844_request = TransactionRequest {
            from: Address::ZERO,
            blob_hashes: Some(Vec::new()),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(spec, &eip_4844_request),
            Err(ProviderError::UnsupportedEIP4844Parameters { .. })
        ));
    }

    fn assert_unsuporrted_eip_7702_parameters(spec: edr_chain_l1::Hardfork) {
        let eip_7702_request = TransactionRequest {
            from: Address::ZERO,
            authorization_list: Some(Vec::new()),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(spec, &eip_7702_request),
            Err(ProviderError::UnsupportedEip7702Parameters { .. })
        ));
    }

    #[test]
    fn validate_transaction_spec_eip_155_invalid_inputs() {
        let eip155_spec = edr_chain_l1::Hardfork::MuirGlacier;
        let valid_request = TransactionRequest {
            from: Address::ZERO,
            gas_price: Some(0),
            ..TransactionRequest::default()
        };

        assert!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(eip155_spec, &valid_request)
                .is_ok()
        );

        let eip_2930_request = TransactionRequest {
            from: Address::ZERO,
            access_list: Some(Vec::new()),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(eip155_spec, &eip_2930_request),
            Err(ProviderError::UnsupportedAccessListParameter { .. })
        ));

        assert_unsupported_eip_1559_parameters(eip155_spec);
        assert_unsupported_eip_4844_parameters(eip155_spec);
        assert_unsuporrted_eip_7702_parameters(eip155_spec);
    }

    #[test]
    fn validate_transaction_spec_eip_2930_invalid_inputs() {
        let eip2930_spec = edr_chain_l1::Hardfork::Berlin;
        let valid_request = TransactionRequest {
            from: Address::ZERO,
            gas_price: Some(0),
            access_list: Some(Vec::new()),
            ..TransactionRequest::default()
        };

        assert!(validate_transaction_spec::<L1ChainSpec, CurrentTime>(
            eip2930_spec,
            &valid_request
        )
        .is_ok());

        assert_unsupported_eip_1559_parameters(eip2930_spec);
        assert_unsupported_eip_4844_parameters(eip2930_spec);
        assert_unsuporrted_eip_7702_parameters(eip2930_spec);
    }

    #[test]
    fn validate_transaction_spec_eip_1559_invalid_inputs() {
        let eip1559_spec = edr_chain_l1::Hardfork::London;
        let valid_request = TransactionRequest {
            from: Address::ZERO,
            max_fee_per_gas: Some(0),
            max_priority_fee_per_gas: Some(0),
            access_list: Some(Vec::new()),
            ..TransactionRequest::default()
        };

        assert!(validate_transaction_spec::<L1ChainSpec, CurrentTime>(
            eip1559_spec,
            &valid_request
        )
        .is_ok());

        assert_unsupported_eip_4844_parameters(eip1559_spec);
        assert_unsuporrted_eip_7702_parameters(eip1559_spec);
        assert_mixed_eip_1559_parameters(eip1559_spec);
    }

    #[test]
    fn validate_transaction_spec_eip_4844_invalid_inputs() {
        let eip4844_spec = edr_chain_l1::Hardfork::Cancun;
        let valid_request = TransactionRequest {
            from: Address::ZERO,
            to: Some(Address::ZERO),
            max_fee_per_gas: Some(0),
            max_priority_fee_per_gas: Some(0),
            access_list: Some(Vec::new()),
            blobs: Some(Vec::new()),
            blob_hashes: Some(Vec::new()),
            ..TransactionRequest::default()
        };

        assert!(validate_transaction_spec::<L1ChainSpec, CurrentTime>(
            eip4844_spec,
            &valid_request
        )
        .is_ok());
        assert_mixed_eip_1559_parameters(eip4844_spec);

        let mixed_request = TransactionRequest {
            from: Address::ZERO,
            gas_price: Some(0),
            blobs: Some(Vec::new()),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(eip4844_spec, &mixed_request),
            Err(ProviderError::InvalidTransactionInput(_))
        ));

        let mixed_request = TransactionRequest {
            from: Address::ZERO,
            gas_price: Some(0),
            blob_hashes: Some(Vec::new()),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(eip4844_spec, &mixed_request),
            Err(ProviderError::InvalidTransactionInput(_))
        ));

        let missing_receiver_request = TransactionRequest {
            from: Address::ZERO,
            blobs: Some(Vec::new()),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(
                eip4844_spec,
                &missing_receiver_request
            ),
            Err(ProviderError::Eip4844TransactionMissingReceiver)
        ));

        let missing_receiver_request = TransactionRequest {
            from: Address::ZERO,
            blob_hashes: Some(Vec::new()),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(
                eip4844_spec,
                &missing_receiver_request
            ),
            Err(ProviderError::Eip4844TransactionMissingReceiver)
        ));

        assert_unsuporrted_eip_7702_parameters(eip4844_spec);
    }

    #[test]
    fn validate_transaction_spec_eip_7702_invalid_inputs() {
        let eip7702_spec = edr_chain_l1::Hardfork::Prague;
        let valid_request = TransactionRequest {
            from: Address::ZERO,
            to: Some(Address::ZERO),
            max_fee_per_gas: Some(0),
            max_priority_fee_per_gas: Some(0),
            access_list: Some(Vec::new()),
            authorization_list: Some(vec![edr_eip7702::SignedAuthorization::new_unchecked(
                edr_eip7702::Authorization {
                    chain_id: U256::ZERO,
                    address: Address::ZERO,
                    nonce: 1,
                },
                0,
                U256::ZERO,
                U256::ZERO,
            )]),
            ..TransactionRequest::default()
        };

        assert!(validate_transaction_spec::<L1ChainSpec, CurrentTime>(
            eip7702_spec,
            &valid_request
        )
        .is_ok());
        assert_mixed_eip_1559_parameters(eip7702_spec);

        let mixed_request = TransactionRequest {
            from: Address::ZERO,
            gas_price: Some(0),
            authorization_list: Some(Vec::new()),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(eip7702_spec, &mixed_request),
            Err(ProviderError::InvalidTransactionInput(_))
        ));

        let missing_receiver_request = TransactionRequest {
            from: Address::ZERO,
            authorization_list: Some(Vec::new()),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(
                eip7702_spec,
                &missing_receiver_request
            ),
            Err(ProviderError::Eip7702TransactionMissingReceiver)
        ));

        let empty_authorization_list_request = TransactionRequest {
            from: Address::ZERO,
            to: Some(Address::ZERO),
            authorization_list: Some(Vec::new()),
            ..TransactionRequest::default()
        };

        assert!(matches!(
            validate_transaction_spec::<L1ChainSpec, CurrentTime>(
                eip7702_spec,
                &empty_authorization_list_request
            ),
            Err(ProviderError::Eip7702TransactionWithoutAuthorizations)
        ));
    }

    #[test]
    fn max_initcode_size_by_hardfork() {
        assert_eq!(max_initcode_size_for_hardfork(EvmSpecId::MERGE), None);
        assert_eq!(
            max_initcode_size_for_hardfork(EvmSpecId::SHANGHAI),
            Some(eip3860::MAX_INITCODE_SIZE)
        );
        assert_eq!(
            max_initcode_size_for_hardfork(EvmSpecId::OSAKA),
            Some(eip3860::MAX_INITCODE_SIZE)
        );
        assert_eq!(
            max_initcode_size_for_hardfork(EvmSpecId::AMSTERDAM),
            Some(eip7954::MAX_INITCODE_SIZE)
        );
    }

    mod validate_transaction {
        use super::*;

        /// Requirement: `request-validation.contract-creation-without-data`
        #[test]
        fn rejects_contract_creation_without_data() {
            let caller = Address::random();

            let request = edr_chain_l1::request::Eip155 {
                nonce: 0,
                gas_price: 0,
                gas_limit: 30_000,
                kind: TxKind::Create,
                value: U256::ZERO,
                input: Bytes::new(),
                chain_id: 123,
            };

            let transaction = request.fake_sign(caller);
            let transaction = edr_chain_l1::L1SignedTransaction::from(transaction);

            let result = validate_transaction(transaction, EvmSpecId::BERLIN, None);

            assert!(matches!(
                result,
                Err(TransactionCreationError::ContractMissingData)
            ));

            assert_eq!(
                result.unwrap_err().to_string(),
                "Contract creation without any data provided"
            );
        }

        /// Requirement: `request-validation.intrinsic-gas`
        #[test]
        fn reports_insufficient_intrinsic_gas_with_the_protocol_message() {
            const TOO_LOW_GAS_LIMIT: u64 = 100;

            let caller = Address::random();

            let request = edr_chain_l1::request::Eip155 {
                nonce: 0,
                gas_price: 0,
                gas_limit: TOO_LOW_GAS_LIMIT,
                kind: TxKind::Call(caller),
                value: U256::ZERO,
                input: Bytes::new(),
                chain_id: 123,
            };

            let transaction = request.fake_sign(caller);
            let transaction = edr_chain_l1::L1SignedTransaction::from(transaction);

            let result = validate_transaction(transaction, EvmSpecId::BERLIN, None);

            assert_eq!(
                result.unwrap_err().to_string(),
                format!("Transaction requires at least 21000 gas but got {TOO_LOW_GAS_LIMIT}")
            );
        }
    }
}
