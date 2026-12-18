use edr_chain_spec::{
    BlockEnvForHardfork, ChainSpec, ContextChainSpec, EvmSpecId, ProtocolHardforkChainSpec,
    TransactionValidation,
};
use edr_chain_spec_evm::{
    handler::{EthInstructions, EthPrecompiles},
    interpreter::InterpreterResult,
    to_evm_cfg_env, BlockEnvChainSpec, BlockEnvTrait, CfgEnv, Context, ContextForChainSpec,
    Database, Evm, EvmChainSpec, EvmExecutor, ExecuteEvm as _, ExecutionResultAndState,
    HeaderAndEvmSpec, InspectEvm as _, Inspector, Journal, JournalTrait as _, LocalContext,
    PrecompileProvider, Transaction, TransactionError,
};

use crate::{HaltReason, InvalidTransaction, L1ChainSpec};

/// Runs transactions in revm for L1 and the chains that share its execution
/// rules.
pub struct L1EvmExecutor;

impl<
        ChainSpecT: ChainSpec<
                HaltReason = HaltReason,
                SignedTransaction: Default
                                       + Transaction
                                       + TransactionValidation<ValidationError = InvalidTransaction>,
            > + ContextChainSpec<Context = ()>
            + ProtocolHardforkChainSpec<EvmHardfork = EvmSpecId>,
    > EvmExecutor<ChainSpecT> for L1EvmExecutor
{
    type PrecompileProvider<BlockEnvT: BlockEnvTrait, DatabaseT: Database> = EthPrecompiles;

    fn new_precompile_provider<BlockEnvT: BlockEnvTrait, DatabaseT: Database>(
        hardfork: ChainSpecT::ProtocolHardfork,
    ) -> Self::PrecompileProvider<BlockEnvT, DatabaseT> {
        EthPrecompiles::new(hardfork.into())
    }

    fn dry_run<
        BlockEnvT: BlockEnvTrait,
        DatabaseT: Database,
        PrecompileProviderT: PrecompileProvider<
            ContextForChainSpec<ChainSpecT, BlockEnvT, DatabaseT>,
            Output = InterpreterResult,
        >,
    >(
        block: BlockEnvT,
        cfg: CfgEnv<ChainSpecT::ProtocolHardfork>,
        transaction: ChainSpecT::SignedTransaction,
        database: DatabaseT,
        precompile_provider: PrecompileProviderT,
    ) -> Result<
        ExecutionResultAndState<ChainSpecT::HaltReason>,
        TransactionError<
            DatabaseT::Error,
            <ChainSpecT::SignedTransaction as TransactionValidation>::ValidationError,
        >,
    > {
        let cfg = to_evm_cfg_env::<ChainSpecT>(cfg);
        let hardfork = cfg.spec;
        let context = Context {
            block,
            tx: transaction,
            journaled_state: Journal::new(database),
            cfg,
            chain: (),
            local: LocalContext::default(),
            error: Ok(()),
        };

        let mut evm = Evm::new(
            context,
            EthInstructions::new_mainnet_with_spec(hardfork),
            precompile_provider,
        );

        evm.replay().map_err(TransactionError::from)
    }

    fn dry_run_with_inspector<
        BlockEnvT: BlockEnvTrait,
        DatabaseT: Database,
        InspectorT: Inspector<ContextForChainSpec<ChainSpecT, BlockEnvT, DatabaseT>>,
        PrecompileProviderT: PrecompileProvider<
            ContextForChainSpec<ChainSpecT, BlockEnvT, DatabaseT>,
            Output = InterpreterResult,
        >,
    >(
        block: BlockEnvT,
        cfg: CfgEnv<ChainSpecT::ProtocolHardfork>,
        transaction: ChainSpecT::SignedTransaction,
        database: DatabaseT,
        precompile_provider: PrecompileProviderT,
        inspector: InspectorT,
    ) -> Result<
        ExecutionResultAndState<ChainSpecT::HaltReason>,
        TransactionError<
            DatabaseT::Error,
            <ChainSpecT::SignedTransaction as TransactionValidation>::ValidationError,
        >,
    > {
        let cfg = to_evm_cfg_env::<ChainSpecT>(cfg);
        let hardfork = cfg.spec;
        let context = Context {
            block,
            // We need to pass a transaction here to properly initialize the context.
            // This default transaction is immediately overridden by the actual transaction passed
            // to `InspectEvm::inspect_tx`, so its values do not affect the inspection
            // process.
            tx: ChainSpecT::SignedTransaction::default(),
            cfg,
            journaled_state: Journal::new(database),
            chain: (),
            local: LocalContext::default(),
            error: Ok(()),
        };

        let mut evm = Evm::new_with_inspector(
            context,
            inspector,
            EthInstructions::new_mainnet_with_spec(hardfork),
            precompile_provider,
        );

        evm.inspect_tx(transaction).map_err(TransactionError::from)
    }
}

impl BlockEnvChainSpec for L1ChainSpec {
    type BlockEnv<'header, BlockHeaderT>
        = HeaderAndEvmSpec<'header, BlockHeaderT, Self::ProtocolHardfork>
    where
        BlockHeaderT: 'header + BlockEnvForHardfork<Self::ProtocolHardfork>;
}

impl EvmChainSpec for L1ChainSpec {
    type Evm = crate::L1EvmExecutor;
}
