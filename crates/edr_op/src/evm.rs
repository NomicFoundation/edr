use core::fmt::Debug;

use edr_chain_spec::{EvmTransactionValidationError, TransactionValidation};
use edr_chain_spec_evm::{
    handler::EthInstructions, to_evm_cfg_env, CfgEnv, Context, ContextForChainSpec, Database, Evm,
    EvmExecutor, ExecuteEvm as _, ExecutionResultAndState, InspectEvm as _, InterpreterResult,
    Journal, JournalTrait as _, LocalContext, PrecompileProvider, TransactionError,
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
