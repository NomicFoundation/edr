mod block;
pub mod config;
mod error;
pub mod handler;
pub mod interpreter;
pub mod result;

use edr_chain_spec::{
    ChainSpec, ContextChainSpec, EvmHardforkChainSpec, EvmTransactionValidationError,
    ProtocolHardforkChainSpec, TransactionValidation,
};
pub use edr_database_components::DatabaseComponentError;
pub use revm_context::{
    Block as BlockEnvTrait, Cfg, CfgEnv, Context, ContextError, ContextTr as ContextTrait,
    Database, Evm, Journal, JournalEntry, JournalTr as JournalTrait, LocalContext, Transaction,
};
pub use revm_handler::{ExecuteEvm, PrecompileProvider};
use revm_inspector::NoOpInspector;
pub use revm_inspector::{InspectEvm, Inspector};

pub use self::{
    block::{BlockEnvChainSpec, BlockEnvConstructor, HeaderAndEvmSpec},
    error::{TransactionError, TransactionErrorForChainSpec},
};
pub use crate::{interpreter::InterpreterResult, result::ExecutionResultAndState};

/// Helper type for a chain-specific [`Context`].
pub type ContextForChainSpec<ChainSpecT, BlockEnvT, DatabaseT> = Context<
    BlockEnvT,
    <ChainSpecT as ChainSpec>::SignedTransaction,
    CfgEnv<<ChainSpecT as EvmHardforkChainSpec>::EvmHardfork>,
    DatabaseT,
    Journal<DatabaseT>,
    <ChainSpecT as ContextChainSpec>::Context,
>;

/// Retypes a [`CfgEnv`] keyed on the chain's protocol-level hardfork into one
/// keyed on its EVM-level hardfork, preserving all other fields.
pub fn to_evm_cfg_env<ChainSpecT: ProtocolHardforkChainSpec>(
    cfg: CfgEnv<ChainSpecT::ProtocolHardfork>,
) -> CfgEnv<ChainSpecT::EvmHardfork> {
    let spec: ChainSpecT::EvmHardfork = cfg.spec.clone().into();
    // Pass the original gas params through to avoid recomputing them.
    let gas_params = cfg.gas_params.clone();
    cfg.with_spec_and_gas_params(spec, gas_params)
}

/// Trait for specifying the type that runs a chain's transactions in revm.
pub trait EvmChainSpec:
    ChainSpec<
        SignedTransaction: Transaction
                               + TransactionValidation<
            ValidationError: From<EvmTransactionValidationError>,
        >,
    > + ContextChainSpec
    + ProtocolHardforkChainSpec
{
    /// Type that runs the chain's transactions.
    type Evm: EvmExecutor<Self>;
}

/// Trait for running a chain's transactions in revm.
pub trait EvmExecutor<
    ChainSpecT: ?Sized
        + ChainSpec<
            SignedTransaction: Transaction
                                   + TransactionValidation<
                ValidationError: From<EvmTransactionValidationError>,
            >,
        > + ContextChainSpec
        + ProtocolHardforkChainSpec,
>
{
    /// Type representing a precompile provider.
    type PrecompileProvider<BlockT: BlockEnvTrait, DatabaseT: Database>: PrecompileProvider<
        ContextForChainSpec<ChainSpecT, BlockT, DatabaseT>,
        Output = InterpreterResult,
    >;

    /// Constructs the precompile provider for the given hardfork.
    fn new_precompile_provider<BlockT: BlockEnvTrait, DatabaseT: Database>(
        hardfork: ChainSpecT::ProtocolHardfork,
    ) -> Self::PrecompileProvider<BlockT, DatabaseT>;

    /// Runs a transaction without committing the changes.
    #[allow(clippy::type_complexity)]
    fn dry_run<
        BlockT: BlockEnvTrait,
        DatabaseT: Database,
        PrecompileProviderT: PrecompileProvider<
            ContextForChainSpec<ChainSpecT, BlockT, DatabaseT>,
            Output = InterpreterResult,
        >,
    >(
        block: BlockT,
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
        Self::dry_run_with_inspector(
            block,
            cfg,
            transaction,
            database,
            precompile_provider,
            NoOpInspector,
        )
    }

    /// Runs a transaction without committing the changes, while an inspector
    /// is observing the execution.
    #[allow(clippy::type_complexity)]
    fn dry_run_with_inspector<
        BlockT: BlockEnvTrait,
        DatabaseT: Database,
        InspectorT: Inspector<ContextForChainSpec<ChainSpecT, BlockT, DatabaseT>>,
        PrecompileProviderT: PrecompileProvider<
            ContextForChainSpec<ChainSpecT, BlockT, DatabaseT>,
            Output = InterpreterResult,
        >,
    >(
        block: BlockT,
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
    >;
}
