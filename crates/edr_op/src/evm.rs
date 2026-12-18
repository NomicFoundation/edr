use core::fmt::Debug;

use edr_chain_spec::{EvmTransactionValidationError, TransactionValidation};
use edr_chain_spec_evm::{
    handler::EthInstructions, to_evm_cfg_env, BlockEnvChainSpec, CfgEnv, Context,
    ContextForChainSpec, Database, Evm, EvmChainSpec, EvmExecutor, ExecuteEvm as _,
    ExecutionResultAndState, HeaderAndEvmSpec, InspectEvm as _, InterpreterResult, Journal,
    JournalTrait as _, LocalContext, PrecompileProvider, TransactionError,
};
use op_revm::{precompiles::OpPrecompiles, L1BlockInfo, OpEvm};
use revm_context::result::EVMError;

use crate::{
    transaction::signed::OpSignedTransaction, HaltReason, Hardfork, InvalidTransaction, OpChainSpec,
};

/// Runs OP transactions in op-revm.
pub struct OpEvmExecutor;

impl EvmExecutor<OpChainSpec> for OpEvmExecutor {
    type PrecompileProvider<BlockT: revm_context::Block, DatabaseT: Database> = OpPrecompiles;

    fn new_precompile_provider<BlockT: revm_context::Block, DatabaseT: Database>(
        hardfork: Hardfork,
    ) -> Self::PrecompileProvider<BlockT, DatabaseT> {
        OpPrecompiles::new_with_spec(hardfork.into())
    }

    fn dry_run<
        BlockT: revm_context::Block,
        DatabaseT: Database,
        PrecompileProviderT: PrecompileProvider<
            ContextForChainSpec<OpChainSpec, BlockT, DatabaseT>,
            Output = InterpreterResult,
        >,
    >(
        block: BlockT,
        cfg: CfgEnv<Hardfork>,
        transaction: OpSignedTransaction,
        mut database: DatabaseT,
        precompile_provider: PrecompileProviderT,
    ) -> Result<
        ExecutionResultAndState<HaltReason>,
        TransactionError<
            DatabaseT::Error,
            <OpSignedTransaction as TransactionValidation>::ValidationError,
        >,
    > {
        let cfg = to_evm_cfg_env::<OpChainSpec>(cfg);
        let hardfork = cfg.spec.into();
        let chain = L1BlockInfo::try_fetch(&mut database, block.number(), cfg.spec)
            .map_err(TransactionError::Database)?;

        let context = Context {
            block,
            tx: transaction,
            journaled_state: Journal::new(database),
            cfg,
            chain,
            local: LocalContext::default(),
            error: Ok(()),
        };

        let mut evm = OpEvm(Evm::new(
            context,
            EthInstructions::new_mainnet_with_spec(hardfork),
            precompile_provider,
        ));

        evm.replay().map_err(cast_evm_error)
    }

    fn dry_run_with_inspector<
        BlockT: revm_context::Block,
        DatabaseT: revm_context::Database,
        InspectorT: edr_chain_spec_evm::Inspector<ContextForChainSpec<OpChainSpec, BlockT, DatabaseT>>,
        PrecompileProviderT: PrecompileProvider<
            ContextForChainSpec<OpChainSpec, BlockT, DatabaseT>,
            Output = InterpreterResult,
        >,
    >(
        block: BlockT,
        cfg: CfgEnv<Hardfork>,
        transaction: OpSignedTransaction,
        mut database: DatabaseT,
        precompile_provider: PrecompileProviderT,
        inspector: InspectorT,
    ) -> Result<
        ExecutionResultAndState<HaltReason>,
        TransactionError<
            DatabaseT::Error,
            <OpSignedTransaction as TransactionValidation>::ValidationError,
        >,
    > {
        let cfg = to_evm_cfg_env::<OpChainSpec>(cfg);
        let hardfork = cfg.spec.into();
        let chain = L1BlockInfo::try_fetch(&mut database, block.number(), cfg.spec)
            .map_err(TransactionError::Database)?;

        let context = Context {
            block,
            // We need to pass a transaction here to properly initialize the context.
            // This default transaction is immediately overridden by the actual transaction passed
            // to `InspectEvm::inspect_tx`, so its values do not affect the inspection
            // process.
            tx: OpSignedTransaction::default(),
            journaled_state: Journal::new(database),
            cfg,
            chain,
            local: LocalContext::default(),
            error: Ok(()),
        };

        let mut evm = OpEvm(Evm::new_with_inspector(
            context,
            inspector,
            EthInstructions::new_mainnet_with_spec(hardfork),
            precompile_provider,
        ));

        evm.inspect_tx(transaction).map_err(cast_evm_error)
    }
}

fn cast_evm_error<DatabaseErrorT: Debug + std::error::Error>(
    error: EVMError<DatabaseErrorT, InvalidTransaction>,
) -> TransactionError<DatabaseErrorT, InvalidTransaction> {
    match error {
        EVMError::Custom(error) => TransactionError::Custom(error),
        EVMError::CustomAny(error) => TransactionError::CustomAny(error),
        EVMError::Database(error) => TransactionError::Database(error),
        EVMError::Header(error) => TransactionError::InvalidHeader(error),
        EVMError::Transaction(error) => {
            if let InvalidTransaction::Base(EvmTransactionValidationError::LackOfFundForMaxFee {
                fee,
                balance,
            }) = error
            {
                TransactionError::LackOfFundForMaxFee { fee, balance }
            } else {
                TransactionError::InvalidTransaction(error)
            }
        }
    }
}

impl BlockEnvChainSpec for OpChainSpec {
    type BlockEnv<'header, BlockHeaderT>
        = HeaderAndEvmSpec<'header, BlockHeaderT, Self::ProtocolHardfork>
    where
        BlockHeaderT: 'header + edr_chain_spec::BlockEnvForHardfork<Self::ProtocolHardfork>;
}

impl EvmChainSpec for OpChainSpec {
    type Evm = crate::OpEvmExecutor;
}

#[cfg(test)]
mod tests {
    use edr_block_header::{BlobGas, BlockHeader};
    use edr_chain_spec_evm::{BlockEnvConstructor as _, BlockEnvTrait as _};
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

    #[test]
    fn op_block_constructor_should_not_default_excess_blob_gas_for_cancun() {
        let header = build_block_header(None); // No blob gas information

        let block = <OpChainSpec as BlockEnvChainSpec>::BlockEnv::new_block_env(
            &header,
            Hardfork::Ecotone,
            None,
        );
        assert_eq!(block.blob_excess_gas_and_price(), None);
    }

    #[test]
    fn op_block_constructor_should_not_default_excess_blob_gas_before_cancun() {
        let header = build_block_header(None); // No blob gas information

        let block = <OpChainSpec as BlockEnvChainSpec>::BlockEnv::new_block_env(
            &header,
            Hardfork::Canyon,
            None,
        );
        assert_eq!(block.blob_excess_gas_and_price(), None);
    }

    #[test]
    fn op_block_constructor_should_not_default_excess_blob_gas_after_cancun() {
        let header = build_block_header(None); // No blob gas information

        let block = <OpChainSpec as BlockEnvChainSpec>::BlockEnv::new_block_env(
            &header,
            Hardfork::Isthmus,
            None,
        );
        assert_eq!(block.blob_excess_gas_and_price(), None);
    }

    #[test]
    fn op_block_constructor_should_use_existing_excess_blob_gas() {
        let excess_gas = 0x80000u64;
        let blob_gas = BlobGas {
            excess_gas,
            gas_used: 0x80000u64,
        };
        let header = build_block_header(Some(blob_gas)); // blob gas present

        let block = <OpChainSpec as BlockEnvChainSpec>::BlockEnv::new_block_env(
            &header,
            Hardfork::Ecotone,
            None,
        );

        let blob_excess_gas = block
            .blob_excess_gas_and_price()
            .expect("Blob excess gas should be set");
        assert_eq!(blob_excess_gas.excess_blob_gas, excess_gas);
    }
}
