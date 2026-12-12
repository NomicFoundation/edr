//! Forge test runner for multiple contracts.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Read as _,
    marker::PhantomData,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use alloy_json_abi::JsonAbi;
use alloy_primitives::Bytes;
use derive_more::Debug;
use derive_where::derive_where;
use edr_artifact::ArtifactId;
use edr_chain_spec::{EvmHaltReason, HaltReasonTrait};
use edr_common::errors::FsPathError;
use edr_coverage::{reporter::SyncOnCollectedCoverageCallback, CodeCoverageReporter};
use edr_decoder_revert::RevertDecoder;
use edr_solidity::{config::IncludeTraces, contract_decoder::SyncNestedTraceDecoder};
use edr_solidity_collector_eip712::collector::Eip712TypeCollection;
use edr_solidity_parser_slang::{
    compilation::language_version_for_solc, exclusions::SourceExclusions, LanguageVersion,
};
use eyre::Result;
use foundry_cheatcodes::TestFunctionIdentifier;
use foundry_evm::{
    backend::Predeploy,
    contracts::ContractsByArtifact,
    evm_context::{
        BlockEnvTr, ChainContextTr, EvmBuilderTrait, EvmEnv, HardforkTr, TransactionEnvTr,
        TransactionErrorTrait,
    },
    executors::ExecutorBuilder,
    fork::CreateFork,
    inspectors::{cheatcodes::CheatsConfigOptions, CheatsConfig},
    opts::EvmOpts,
    traces::{identifier::TraceIdentifiers, CallTraceDecoderBuilder, TracingMode},
};
use rayon::iter::{IntoParallelIterator, ParallelIterator};
use semver::Version;

use crate::{
    config::CollectStackTraces,
    contracts::get_contract_name,
    error::TestRunnerError,
    fuzz::{invariant::InvariantConfig, FuzzConfig},
    inline_config::{self, ImportResolver, InlineConfigProfiles},
    result::{SuiteResult, SuiteRunOutcome, TestRunOutcome},
    runner::{ContractRunnerArtifacts, ContractRunnerOptions},
    test_source_error::{
        TestSourceCollectError, TestSourceErrorItem, TestSourceErrors, TestSourceProblem,
    },
    test_sources::{collect_test_sources, SourceCollections, TestSourceRoot, TestSourceRoots},
    ContractRunner, SolidityTestRunnerConfig, SolidityTestRunnerConfigError, TestFilter,
    TestFunctionConfigOverride, TestSourcePaths,
};

pub struct SuiteResultAndArtifactId<HaltReasonT> {
    pub artifact_id: ArtifactId,
    pub result: SuiteResult<HaltReasonT>,
}

/// A deployable test contract
#[derive(Debug, Clone)]
pub struct TestContract {
    /// The test contract abi
    pub abi: JsonAbi,
    /// The test contract bytecode
    pub bytecode: Bytes,
}

pub trait OnTestSuiteCompletedFn<HaltReasonT>:
    Fn(SuiteResultAndArtifactId<HaltReasonT>) + Send + Sync
{
}

impl<FnT, HaltReasonT> OnTestSuiteCompletedFn<HaltReasonT> for FnT where
    FnT: Fn(SuiteResultAndArtifactId<HaltReasonT>) + Send + Sync
{
}

pub type TestContracts = BTreeMap<ArtifactId, TestContract>;

pub struct SolidityTestResult {
    pub gas_report: Option<edr_gas_report::GasReport>,
}

pub struct SolidityTestsRunResult<HaltReasonT> {
    pub test_result: SolidityTestResult,
    pub suite_results: BTreeMap<String, SuiteResult<HaltReasonT>>,
}

/// A multi contract runner receives a set of contracts deployed in an EVM
/// instance and proceeds to run all test functions in these contracts.
#[derive_where(Clone; BlockT, HardforkT, NestedTraceDecoderT, TransactionT)]
#[derive(Debug)]
pub struct MultiContractRunner<
    BlockT: BlockEnvTr,
    ChainContextT: ChainContextTr,
    EvmBuilderT: EvmBuilderTrait<BlockT, ChainContextT, HaltReasonT, HardforkT, TransactionErrorT, TransactionT>,
    HaltReasonT: HaltReasonTrait,
    HardforkT: HardforkTr,
    NestedTraceDecoderT,
    TransactionErrorT: TransactionErrorTrait,
    TransactionT: TransactionEnvTr,
> {
    /// The project root directory.
    project_root: PathBuf,
    /// Test contracts to deploy.
    test_contracts: TestContracts,
    /// Which file each test source's solc source name is read from. The
    /// sources of the suites a run selects are parsed for their inline
    /// configuration and EIP-712 struct definitions.
    test_source_paths: TestSourcePaths,
    /// Resolves the imports of those sources.
    import_resolver: ImportResolver,
    /// Keeps the sources it matches out of the EIP-712 collection.
    eip712_exclusions: SourceExclusions,
    /// Scopes those sources' inline-config directives by test profile.
    inline_config_profiles: InlineConfigProfiles,
    /// Known contracts by artifact id
    known_contracts: Arc<ContractsByArtifact>,
    /// Libraries to deploy.
    libs_to_deploy: Vec<Bytes>,
    /// Provides contract metadata from calldata and traces.
    contract_decoder: Arc<NestedTraceDecoderT>,
    /// Cheats config.
    cheats_config_options: Arc<CheatsConfigOptions>,
    /// The EVM instance used in the test runner
    evm_opts: EvmOpts<HardforkT>,
    /// The configured evm
    env: EvmEnv<BlockT, TransactionT, HardforkT>,
    /// The local predeploys
    local_predeploys: Vec<Predeploy>,
    /// Revert decoder. Contains all known errors and their selectors.
    revert_decoder: RevertDecoder,
    /// The fork to use at launch
    fork: Option<CreateFork<BlockT, TransactionT, HardforkT>>,
    /// Whether to collect stack traces.
    collect_stack_traces: CollectStackTraces,
    /// Whether to collect coverage info
    coverage: bool,
    /// Whether to enable trace mode and which traces to include in test
    /// results.
    include_traces: IncludeTraces,
    /// Whether to enable Solidity fuzz fixtures support
    enable_fuzz_fixtures: bool,
    /// Whether to enable table test support
    enable_table_tests: bool,
    fuzz_config: FuzzConfig,
    invariant_config: InvariantConfig,
    /// Optionally, a callback to be called when coverage is collected.
    #[debug(skip)]
    on_collected_coverage_fn: Option<Box<dyn SyncOnCollectedCoverageCallback>>,
    /// Whether to generate a gas report after running the tests.
    generate_gas_report: bool,
    #[allow(clippy::type_complexity)]
    _phantom: PhantomData<fn() -> (ChainContextT, EvmBuilderT, HaltReasonT, TransactionErrorT)>,
}

impl<
        BlockT: BlockEnvTr,
        ChainContextT: ChainContextTr,
        EvmBuilderT: EvmBuilderTrait<
            BlockT,
            ChainContextT,
            HaltReasonT,
            HardforkT,
            TransactionErrorT,
            TransactionT,
        >,
        HaltReasonT: 'static + HaltReasonTrait + TryInto<EvmHaltReason> + Send + Sync,
        HardforkT: HardforkTr,
        NestedTraceDecoderT: SyncNestedTraceDecoder<HaltReasonT>,
        TransactionErrorT: TransactionErrorTrait,
        TransactionT: TransactionEnvTr,
    >
    MultiContractRunner<
        BlockT,
        ChainContextT,
        EvmBuilderT,
        HaltReasonT,
        HardforkT,
        NestedTraceDecoderT,
        TransactionErrorT,
        TransactionT,
    >
{
    /// Creates a new multi contract runner.
    pub async fn new(
        config: SolidityTestRunnerConfig<HardforkT>,
        test_contracts: TestContracts,
        known_contracts: ContractsByArtifact,
        libs_to_deploy: Vec<Bytes>,
        contract_decoder: NestedTraceDecoderT,
        revert_decoder: RevertDecoder,
    ) -> Result<Self, SolidityTestRunnerConfigError> {
        let env = config
            .evm_opts
            .evm_env()
            .await
            .map_err(SolidityTestRunnerConfigError::EvmEnv)?;

        let fork = config.get_fork().await?;

        let SolidityTestRunnerConfig {
            collect_stack_traces,
            mut include_traces,
            coverage,
            mut evm_opts,
            project_root,
            cheats_config_options,
            mut fuzz,
            mut invariant,
            enable_fuzz_fixtures,
            enable_table_tests,
            local_predeploys,
            on_collected_coverage_fn,
            generate_gas_report,
            test_source_paths,
            import_resolver,
            eip712_exclude_globs,
            inline_config_profiles,
        } = config;

        // Built from the configured root rather than the canonicalized one
        // below, because that is how the file ids a glob is matched against
        // are spelled.
        let eip712_exclusions = SourceExclusions::new(
            &project_root,
            eip712_exclude_globs.iter().map(String::as_str),
        )?;

        // Do canonicalization in blocking context.
        // Canonicalization can touch the file system, hence the blocking thread
        let project_root = tokio::task::spawn_blocking(move || {
            dunce::canonicalize(project_root)
                .map_err(SolidityTestRunnerConfigError::InvalidProjectRoot)
        })
        .await
        .expect("Thread shouldn't panic")?;

        if generate_gas_report {
            // Traces are needed to generate a gas report
            include_traces = IncludeTraces::All;
            // Enable EVM isolation for more accurate gas measurements
            evm_opts.isolate = true;
        } else {
            // Nothing consumes gas-report samples, so don't collect them.
            fuzz.gas_report_samples = 0;
            invariant.gas_report_samples = 0;
        }

        Ok(Self {
            project_root,
            test_contracts,
            known_contracts: Arc::new(known_contracts),
            contract_decoder: Arc::new(contract_decoder),
            libs_to_deploy,
            cheats_config_options: Arc::new(cheats_config_options),
            evm_opts,
            env,
            local_predeploys,
            revert_decoder,
            fork,
            collect_stack_traces,
            coverage,
            include_traces,
            enable_fuzz_fixtures,
            enable_table_tests,
            fuzz_config: fuzz,
            invariant_config: invariant,
            on_collected_coverage_fn,
            _phantom: PhantomData,
            generate_gas_report,
            test_source_paths,
            import_resolver,
            eip712_exclusions,
            inline_config_profiles,
        })
    }

    /// Returns the known contracts.
    pub fn known_contracts(&self) -> &ContractsByArtifact {
        &self.known_contracts
    }

    /// Returns an iterator over all contracts that match the filter.
    fn matching_contracts<'a>(
        &'a self,
        filter: &'a dyn TestFilter,
    ) -> impl Iterator<Item = (&'a ArtifactId, &'a TestContract)> {
        self.test_contracts
            .iter()
            .filter(|&(id, _)| matches_contract(id, filter))
    }
}

impl<
        BlockT: BlockEnvTr,
        ChainContextT: 'static + ChainContextTr + Send + Sync,
        EvmBuilderT: 'static
            + EvmBuilderTrait<
                BlockT,
                ChainContextT,
                HaltReasonT,
                HardforkT,
                TransactionErrorT,
                TransactionT,
            >,
        HaltReasonT: 'static + HaltReasonTrait + TryInto<EvmHaltReason> + Send + Sync,
        HardforkT: HardforkTr,
        NestedTraceDecoderT: SyncNestedTraceDecoder<HaltReasonT>,
        TransactionErrorT: TransactionErrorTrait,
        TransactionT: TransactionEnvTr,
    >
    MultiContractRunner<
        BlockT,
        ChainContextT,
        EvmBuilderT,
        HaltReasonT,
        HardforkT,
        NestedTraceDecoderT,
        TransactionErrorT,
        TransactionT,
    >
{
    /// Reads and parses the sources of the selected `test_contracts`, keyed by
    /// source name, or `None` when collection is disabled.
    ///
    /// Several suites can share one source, which is parsed once. A selected
    /// source missing from the result was reported as a problem, which fails
    /// the run before the result is used.
    fn collect_sources<'a>(
        &self,
        test_contracts: impl IntoIterator<Item = &'a ArtifactId>,
    ) -> Result<Option<HashMap<PathBuf, SourceCollections>>, TestRunnerError> {
        let Some((roots, mut source_errors)) =
            test_source_roots(&self.test_source_paths, test_contracts)
        else {
            return Ok(None);
        };

        // The sources that could not be located are reported together with the
        // problems found in the ones that could, so a run surfaces every
        // problem at once.
        let collected_sources = match collect_test_sources(
            &roots,
            &self.import_resolver,
            &self.inline_config_profiles,
            &self.eip712_exclusions,
        ) {
            Ok(collected_sources) => collected_sources,
            Err(collect_errors) => {
                source_errors.extend(collect_errors);
                HashMap::new()
            }
        };

        if !source_errors.is_empty() {
            let errors = TestSourceErrors::try_from(source_errors)
                .expect("the problems were just checked to be non-empty");
            return Err(TestRunnerError::TestSources(errors));
        }

        Ok(Some(collected_sources))
    }

    /// Pairs each suite of `contracts` with the inline configuration and
    /// EIP-712 types extracted from its own source.
    ///
    /// With collection disabled every suite runs with neither.
    fn collect_suite_sources(
        &self,
        contracts: Vec<(ArtifactId, TestContract)>,
    ) -> Result<Vec<(ArtifactId, TestContract, SuiteSourceData)>, TestRunnerError> {
        let collected_sources = self.collect_sources(contracts.iter().map(|(id, _)| id))?;

        Ok(contracts
            .into_iter()
            .map(|(artifact_id, contract)| {
                let source = collected_sources.as_ref().map_or_else(
                    SuiteSourceData::default,
                    |collected_sources| {
                        let Some(collections) = collected_sources.get(&artifact_id.source) else {
                            // A source compiled at both a pre-0.8 and a 0.8
                            // version is parsed with the newer grammar, so
                            // only a wholly pre-0.8 one goes uncollected.
                            // `language_version_for_solc` is `None` only
                            // below 0.8.0, so the source's newest version
                            // lacking a grammar means this artifact's does too.
                            assert!(
                                language_version_for_solc(&artifact_id.version).is_none(),
                                "every selected source was collected or reported"
                            );

                            return SuiteSourceData::unparsable_source(&artifact_id.version);
                        };

                        SuiteSourceData::new(collections, &artifact_id, &contract.abi)
                    },
                );

                (artifact_id, contract, source)
            })
            .collect())
    }

    fn run_test_suite(
        &self,
        artifact_id: &ArtifactId,
        contract: &TestContract,
        source: SuiteSourceData,
        fork: Option<CreateFork<BlockT, TransactionT, HardforkT>>,
        filter: &dyn TestFilter,
        handle: &tokio::runtime::Handle,
    ) -> Result<
        (
            SuiteResult<HaltReasonT>,
            Option<crate::gas_report::GasReport>,
        ),
        TestRunnerError,
    > {
        let identifier = artifact_id.identifier();
        let mut span_name = identifier.as_str();

        if !enabled!(tracing::Level::TRACE) {
            span_name = get_contract_name(&identifier);
        }
        let span = debug_span!("suite", name = %span_name);
        let span_local = span.clone();
        let _guard = span_local.enter();

        debug!("start executing all tests in contract");

        let SuiteSourceData {
            test_function_overrides,
            allow_internal_expect_revert,
            warnings: inline_config_warnings,
            eip712_types,
        } = source;

        let cheats_config = CheatsConfig::new(
            self.project_root.clone(),
            (*self.cheats_config_options).clone(),
            self.evm_opts.clone(),
            self.known_contracts.clone(),
            artifact_id.clone(),
            allow_internal_expect_revert,
            eip712_types,
        );

        let tracing_mode = match self.collect_stack_traces {
            CollectStackTraces::Always => TracingMode::WithSteps,
            CollectStackTraces::OnFailure => match self.include_traces {
                IncludeTraces::Failing | IncludeTraces::All => TracingMode::WithoutSteps,
                IncludeTraces::None => TracingMode::None,
            },
        };

        let executor_builder =
            ExecutorBuilder::<BlockT, TransactionT, HardforkT, ChainContextT>::new()
                .env(self.env.clone())
                .fork(fork)
                .gas_limit(self.evm_opts.gas_limit())
                .inspectors(|stack| {
                    stack
                        .cheatcodes(cheats_config)
                        .trace(tracing_mode)
                        .code_coverage(
                            self.on_collected_coverage_fn
                                .clone()
                                .map(CodeCoverageReporter::new),
                        )
                        .coverage(self.coverage)
                        .enable_isolation(self.evm_opts.isolate)
                })
                .spec(self.evm_opts.spec)
                .local_predeploys(self.local_predeploys.clone());

        if !enabled!(tracing::Level::TRACE) {
            span_name = &artifact_id.name;
        }
        let _guard = info_span!("run_tests", name = span_name).entered();

        debug!("start executing all tests in contract");

        let runner: ContractRunner<'_, _, _, EvmBuilderT, HaltReasonT, _, _, _, _> =
            ContractRunner::new(
                &identifier,
                artifact_id,
                executor_builder,
                contract,
                ContractRunnerArtifacts {
                    revert_decoder: &self.revert_decoder,
                    known_contracts: &self.known_contracts,
                    libs_to_deploy: &self.libs_to_deploy,
                    contract_decoder: Arc::clone(&self.contract_decoder),
                    _phantom: PhantomData,
                },
                ContractRunnerOptions {
                    initial_balance: self.evm_opts.initial_balance,
                    sender: self.evm_opts.sender,
                    enable_fuzz_fixtures: self.enable_fuzz_fixtures,
                    enable_table_tests: self.enable_table_tests,
                    fuzz_config: &self.fuzz_config,
                    invariant_config: &self.invariant_config,
                    test_function_overrides: &test_function_overrides,
                    generate_gas_report: self.generate_gas_report,
                    include_traces: self.include_traces,
                },
                span,
            );
        let SuiteRunOutcome {
            duration,
            mut setup_traces,
            test_outcomes,
            mut warnings,
        } = runner.run_tests(filter, handle)?;
        warnings.extend(inline_config_warnings);

        let mut gas_report = self
            .generate_gas_report
            .then(crate::gas_report::GasReport::default);

        let test_results = if self.include_traces == IncludeTraces::None {
            test_outcomes
                .into_iter()
                .map(|(signature, outcome)| (signature, outcome.result))
                .collect()
        } else {
            let mut decoder = CallTraceDecoderBuilder::new().build();
            let mut trace_identifier = TraceIdentifiers::new().with_local(&self.known_contracts);

            // Setup traces are shared across all tests in the suite, so decode and analyze
            // them only once.
            tokio::task::block_in_place(|| {
                handle.block_on(
                    setup_traces.identify_and_decode(&mut decoder, &mut trace_identifier),
                );
            });

            if let Some(gas_report) = gas_report.as_mut() {
                tokio::task::block_in_place(|| {
                    handle.block_on(
                        gas_report.analyze(setup_traces.iter().map(|(_, a)| &a.arena), &decoder),
                    );
                });
            }

            test_outcomes
                .into_iter()
                .map(|(signature, outcome)| {
                    let TestRunOutcome {
                        mut result,
                        gas_report_samples,
                    } = outcome;

                    if self
                        .include_traces
                        .should_include(|| result.status.is_failure())
                    {
                        decoder.clear_addresses();
                        decoder.labels.extend(
                            result
                                .labeled_addresses
                                .iter()
                                .map(|(k, v)| (*k, v.clone())),
                        );

                        // Re-execute setup traces to collect identities of deployed contracts.
                        for (_, arena) in &setup_traces {
                            decoder.identify(arena, &mut trace_identifier);
                        }

                        tokio::task::block_in_place(|| {
                            handle.block_on(
                                result
                                    .execution_traces
                                    .identify_and_decode(&mut decoder, &mut trace_identifier),
                            );
                        });

                        if let Some(gas_report) = gas_report.as_mut() {
                            tokio::task::block_in_place(|| {
                                handle.block_on(gas_report.analyze(
                                    result.execution_traces.iter().map(|arena| &arena.arena),
                                    &decoder,
                                ));
                            });

                            for trace in gas_report_samples.into_iter().flatten() {
                                decoder.clear_addresses();

                                // Re-execute setup traces to collect identities of deployed
                                // contracts.
                                for (_, arena) in &setup_traces {
                                    decoder.identify(arena, &mut trace_identifier);
                                }

                                for arena in trace {
                                    decoder.identify(&arena, &mut trace_identifier);
                                    tokio::task::block_in_place(|| {
                                        handle.block_on(gas_report.analyze([&arena], &decoder));
                                    });
                                }
                            }
                        }
                    }

                    (signature, result)
                })
                .collect()
        };

        let r = SuiteResult::new(duration, setup_traces, test_results, warnings);
        debug!(duration=?r.duration, "executed all tests in contract");

        Ok((r, gas_report))
    }

    /// Executes _all_ tests that match the given `filter`.
    ///
    /// The same as [`test`](Self::test), but returns the results instead of
    /// streaming them.
    ///
    /// Note that this method returns only when all tests have been executed.
    pub async fn test_collect(
        self,
        filter: impl TestFilter + 'static,
    ) -> Result<SolidityTestsRunResult<HaltReasonT>, TestRunnerError> {
        let (tx_results, mut rx_results) =
            tokio::sync::mpsc::unbounded_channel::<SuiteResultAndArtifactId<HaltReasonT>>();

        let test_result = self.test(
            tokio::runtime::Handle::current(),
            Arc::new(filter),
            Arc::new(move |suite_result| {
                let _ = tx_results.clone().send(suite_result);
            }),
        )?;

        let mut suite_results = BTreeMap::new();

        while let Some(SuiteResultAndArtifactId {
            artifact_id,
            result,
        }) = rx_results.recv().await
        {
            suite_results.insert(artifact_id.identifier(), result);
        }

        Ok(SolidityTestsRunResult {
            test_result,
            suite_results,
        })
    }

    /// Executes _all_ tests that match the given `filter`.
    ///
    /// The method _blocks_ until all test suites have completed. The result of
    /// each test suite is sent back via the callback function as soon as it's
    /// completed.
    ///
    /// This will create the runtime based on the configured `evm` ops and
    /// create the `Backend` before executing all contracts and their tests
    /// in _parallel_.
    ///
    /// Each Executor gets its own instance of the `Backend`.
    pub fn test(
        mut self,
        tokio_handle: tokio::runtime::Handle,
        filter: Arc<impl TestFilter + 'static>,
        on_test_suite_completed_fn: Arc<dyn OnTestSuiteCompletedFn<HaltReasonT>>,
    ) -> Result<SolidityTestResult, TestRunnerError> {
        trace!("running all tests");

        // Before any suite starts, so that suites running in parallel never race
        // on the removal.
        if let Some(failure_persist_root) = self.fuzz_config.failure_persist_root() {
            remove_legacy_fuzz_failure_file(&failure_persist_root)?;
        }

        let fork = self.fork.take();

        let find_timer = Instant::now();
        let contracts = self
            .matching_contracts(filter.as_ref())
            .map(|(id, contract)| (id.clone(), contract.clone()))
            .collect::<Vec<_>>();
        let find_time = find_timer.elapsed();
        debug!(
            "Found {} test contracts out of {} in {:?}",
            contracts.len(),
            self.test_contracts.len(),
            find_time,
        );

        // Any problem collection finds fails the run here, before any test
        // executes.
        let contracts = self.collect_suite_sources(contracts)?;

        // Gas reports are collected for each suite and merged at the end to allow
        // parallel execution of test suites.
        let gas_reports = contracts
            .into_par_iter()
            .map(|(id, contract, source)| {
                let _guard = tokio_handle.enter();
                let (result, gas_report) = self.run_test_suite(
                    &id,
                    &contract,
                    source,
                    fork.clone(),
                    filter.as_ref(),
                    &tokio_handle,
                )?;

                on_test_suite_completed_fn(SuiteResultAndArtifactId {
                    artifact_id: id,
                    result,
                });

                Ok::<_, TestRunnerError>(gas_report)
            })
            .collect::<Result<Vec<_>, _>>()?;

        // Merge gas reports
        let gas_report = self.generate_gas_report.then(|| {
            gas_reports
                .into_iter()
                .flatten()
                .map(edr_gas_report::GasReport::from)
                .fold(edr_gas_report::GasReport::default(), |mut acc, report| {
                    acc.merge(report);
                    acc
                })
        });

        Ok(SolidityTestResult { gas_report })
    }
}

/// First line of the `proptest` seed files that earlier EDR versions persisted
/// fuzz failures in.
const LEGACY_FUZZ_FAILURE_FILE_HEADER: &[u8] =
    b"# Seeds for failure cases proptest has generated in the past";

/// Removes the fuzz failure file written by versions of EDR that persisted
/// fuzz failures as a single `proptest` seed file at
/// `<failure_persist_dir>/failures`.
///
/// Fuzz failures are now persisted as one JSON counterexample per test in a
/// directory of the same name, so a leftover regular file at that path would
/// prevent the directory from being created. A file that does not start with
/// the `proptest` header was not written by EDR and is left in place.
fn remove_legacy_fuzz_failure_file(failure_persist_root: &Path) -> Result<(), TestRunnerError> {
    if !failure_persist_root.is_file() {
        return Ok(());
    }

    let mut header = Vec::with_capacity(LEGACY_FUZZ_FAILURE_FILE_HEADER.len());
    edr_common::fs::open(failure_persist_root)
        .and_then(|file| {
            file.take(LEGACY_FUZZ_FAILURE_FILE_HEADER.len() as u64)
                .read_to_end(&mut header)
                .map_err(|err| FsPathError::read(err, failure_persist_root))
        })
        .map_err(TestRunnerError::LegacyFuzzFailureFile)?;
    if header != LEGACY_FUZZ_FAILURE_FILE_HEADER {
        return Err(TestRunnerError::UnknownFileAtFuzzFailureDir(
            failure_persist_root.to_path_buf(),
        ));
    }

    warn!(
        "Removing legacy fuzz failure file {} to make room for the fuzz failure directory.",
        failure_persist_root.display()
    );
    edr_common::fs::remove_file(failure_persist_root)
        .map_err(TestRunnerError::LegacyFuzzFailureFile)
}

fn matches_contract(id: &ArtifactId, filter: &dyn TestFilter) -> bool {
    filter.matches_path(&id.source) && filter.matches_contract(&id.name)
}

/// Splits the selected test contracts' sources into the roots to parse and
/// the problems found while locating them.
///
/// Roots are keyed by file id, a source declaring several selected contracts
/// being parsed once, and problems are sorted by source, so they are reported
/// in a deterministic order.
///
/// Yields `None` when `test_source_paths` is empty, which disables collection
/// entirely (for callers using neither inline configuration nor the EIP-712
/// cheatcodes, and for those whose sources predate the oldest grammar Slang
/// ships). A *non-empty* map must name the source of every selected test
/// contract whose solc version has a grammar, with no exceptions. One without
/// an entry is reported as a problem rather than silently going uncollected,
/// and one whose solc version has no grammar is skipped.
fn test_source_roots<'a>(
    test_source_paths: &TestSourcePaths,
    test_contracts: impl IntoIterator<Item = &'a ArtifactId>,
) -> Option<(TestSourceRoots, Vec<TestSourceErrorItem>)> {
    if test_source_paths.is_empty() {
        return None;
    }

    // One source can back several artifacts. A file can declare multiple
    // contracts, and the same file can be compiled at more than one version
    // when its pragma admits a range. Parse it with the newest of those
    // versions because the oldest may predate Slang's grammars. That costs a
    // suite compiled at a supported version its collection.
    let mut versions_by_source: BTreeMap<&PathBuf, &Version> = BTreeMap::new();
    for artifact_id in test_contracts {
        versions_by_source
            .entry(&artifact_id.source)
            .and_modify(|version| *version = (*version).max(&artifact_id.version))
            .or_insert(&artifact_id.version);
    }

    let mut roots = TestSourceRoots::new();
    let mut errors = Vec::new();
    for (source, version) in versions_by_source {
        let problem = match (
            test_source_paths.get(source),
            language_version_for_solc(version),
        ) {
            (Some(file), Some(language_version)) => {
                // Keyed by the file id the entry carries. One source name per
                // file, so no root can displace another.
                roots.insert(
                    file.file_id.to_owned(),
                    TestSourceRoot {
                        source: source.clone(),
                        path: file.path.to_path_buf(),
                        version: language_version,
                    },
                );
                continue;
            }
            // Keep this skip until the deprecation period ends. Reverting
            // it reinstates `TestSourceCollectError::UnsupportedSolcVersion`,
            // which rejects the whole run. A skipped source is never opened,
            // so it needs no entry in the map either, which is why this arm
            // precedes `(None, _)`.
            (_, None) => continue,
            (None, _) => TestSourceCollectError::SourcePathNotProvided,
        };

        errors.push(TestSourceErrorItem {
            source_name: source.clone(),
            problem: TestSourceProblem::Source(problem),
        });
    }

    Some((roots, errors))
}

/// The data extracted from a test suite's source when the run starts: its
/// inline configuration resolved against the contract's ABI, and the EIP-712
/// struct definitions served to the `eip712HashType`/`eip712HashStruct`
/// cheatcodes.
#[derive(Debug, Default)]
struct SuiteSourceData {
    /// Per-test-function config overrides.
    test_function_overrides: HashMap<TestFunctionIdentifier, TestFunctionConfigOverride>,
    /// The test functions that opted into `allowInternalExpectRevert`.
    allow_internal_expect_revert: HashSet<TestFunctionIdentifier>,
    /// Warnings for directives that cannot take effect, e.g. on a function
    /// that matches nothing in the contract ABI. Reported on the suite's
    /// result.
    warnings: Vec<String>,
    /// The EIP-712 struct definitions reachable from the suite's source.
    /// Shared, not copied: every suite in a source serves the same types.
    /// `None` when the suite's source was not collected, because
    /// `test_source_paths` is empty and collection is disabled, or because
    /// the source's solc version has no grammar.
    eip712_types: Option<Arc<Eip712TypeCollection>>,
}

impl SuiteSourceData {
    /// Builds the data of a suite whose source was not parsed, because the
    /// solc version it was compiled with predates the oldest grammar Slang
    /// ships. The suite runs without inline configuration and without EIP-712
    /// types, carrying a deprecation warning on its result.
    fn unparsable_source(version: &Version) -> Self {
        let oldest = Version::from(LanguageVersion::EARLIEST);

        Self {
            warnings: vec![format!(
                "This suite's source was compiled with solc {version}, which predates {oldest}, \
                 so it was not parsed. Inline test configuration and EIP-712 type names are \
                 unavailable for this suite. Running such a suite with test source collection \
                 enabled is deprecated and will be rejected in a future release. Compile it with \
                 solc {oldest} or newer."
            )],
            ..Self::default()
        }
    }

    /// Builds a suite's data by resolving its source's parsed inline
    /// configuration against the contract's ABI and attaching the source's
    /// EIP-712 types.
    ///
    /// A contract-level configuration (NatSpec above the contract definition)
    /// applies to every test function in the contract's ABI — including
    /// inherited ones — with function-level directives taking per-key
    /// precedence.
    ///
    /// A contract that carries no inline configuration yields empty overrides.
    /// Nothing that went wrong during collection reaches here: every such
    /// problem fails the run before any test executes (see
    /// [`MultiContractRunner::collect_suite_sources`]).
    fn new(collections: &SourceCollections, artifact_id: &ArtifactId, abi: &JsonAbi) -> Self {
        let parsed = collections
            .overrides
            .get(&artifact_id.name)
            .cloned()
            .unwrap_or_default();

        let mut warnings = Vec::new();

        // Key the overrides by selector because every overload is a
        // distinct test with a distinct selector.
        let mut by_selector: HashMap<String, TestFunctionConfigOverride> = HashMap::new();
        for function_override in parsed.functions {
            let mut matched = false;
            for function in abi
                .functions()
                .filter(|function| function.name == function_override.function_name)
            {
                matched = true;
                by_selector.insert(
                    function.selector().to_string(),
                    function_override.config.clone(),
                );
            }
            // A name matching no ABI function (e.g. not externally callable)
            // can't be run as a test, so its override would silently do
            // nothing. Warn instead.
            if !matched {
                warnings.push(format!(
                    "Found inline configuration for function \"{}\" in contract \"{}\", but no \
                     matching function exists in the contract ABI (it may not be externally \
                     callable), so it will not run as a test and its configuration is ignored.",
                    function_override.function_name, artifact_id.name,
                ));
            }
        }

        // Apply the contract-level configuration underneath every test
        // function's own overrides. Walking the ABI (rather than the source)
        // covers inherited test functions too.
        if let Some(contract_config) = &parsed.contract {
            for function in abi.functions() {
                if !inline_config::is_test_function(&function.name) {
                    continue;
                }
                by_selector
                    .entry(function.selector().to_string())
                    .or_default()
                    .fill_unset_from(contract_config);
            }
        }

        let mut test_function_overrides = HashMap::new();
        let mut allow_internal_expect_revert = HashSet::new();

        for (function_selector, config) in by_selector {
            let identifier = TestFunctionIdentifier {
                contract_artifact: artifact_id.clone(),
                function_selector,
            };
            if config.allow_internal_expect_revert == Some(true) {
                allow_internal_expect_revert.insert(identifier.clone());
            }
            test_function_overrides.insert(identifier, config);
        }

        Self {
            test_function_overrides,
            allow_internal_expect_revert,
            warnings,
            eip712_types: Some(Arc::clone(&collections.eip712_types)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`test_source_roots`] of a non-empty map, which enables collection.
    fn enabled_test_source_roots<'a>(
        test_source_paths: &TestSourcePaths,
        test_contracts: impl IntoIterator<Item = &'a ArtifactId>,
    ) -> (TestSourceRoots, Vec<TestSourceErrorItem>) {
        test_source_roots(test_source_paths, test_contracts).expect("collection is enabled")
    }

    /// The entries of a map naming one file per source name.
    fn source_paths(entries: &[(&str, &str)]) -> TestSourcePaths {
        entries
            .iter()
            .map(|(source, path)| (PathBuf::from(source), PathBuf::from(path)))
            .collect::<HashMap<_, _>>()
            .try_into()
            .expect("one source name per file")
    }

    /// The sole root collection yielded.
    fn only_root(roots: &TestSourceRoots) -> &TestSourceRoot {
        assert_eq!(roots.len(), 1, "{roots:?}");

        roots.values().next().expect("one root")
    }

    fn test_contracts(entries: &[(&str, Version)]) -> TestContracts {
        entries
            .iter()
            .map(|(source, version)| {
                (
                    ArtifactId {
                        name: "Test".to_owned(),
                        source: PathBuf::from(source),
                        version: version.clone(),
                    },
                    TestContract {
                        abi: JsonAbi::new(),
                        bytecode: Bytes::new(),
                    },
                )
            })
            .collect()
    }

    #[test]
    fn empty_source_paths_disable_collection() {
        let contracts = test_contracts(&[("test/A.t.sol", Version::new(0, 8, 24))]);

        assert!(test_source_roots(&TestSourcePaths::default(), contracts.keys()).is_none());
    }

    #[test]
    fn parseable_source_without_entry_is_an_error() {
        let contracts = test_contracts(&[
            ("test/A.t.sol", Version::new(0, 8, 24)),
            ("test/B.t.sol", Version::new(0, 8, 24)),
        ]);
        let paths = source_paths(&[("test/A.t.sol", "/project/test/A.t.sol")]);

        let (roots, errors) = enabled_test_source_roots(&paths, contracts.keys());

        assert_eq!(only_root(&roots).source, PathBuf::from("test/A.t.sol"));
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].source_name, PathBuf::from("test/B.t.sol"));
        assert!(matches!(
            &errors[0].problem,
            TestSourceProblem::Source(TestSourceCollectError::SourcePathNotProvided)
        ));
    }

    /// Locates a 0.8 source and a pre-0.8 one against `paths`, asserting
    /// that only the 0.8 source becomes a root and nothing is a problem.
    fn assert_pre_0_8_source_is_skipped(paths: &TestSourcePaths) {
        let contracts = test_contracts(&[
            ("test/A.t.sol", Version::new(0, 8, 24)),
            ("test/Legacy.t.sol", Version::new(0, 6, 12)),
        ]);

        let (roots, errors) = enabled_test_source_roots(paths, contracts.keys());

        assert_eq!(only_root(&roots).source, PathBuf::from("test/A.t.sol"));
        assert!(errors.is_empty(), "{errors:?}");
    }

    /// Collection requires solc 0.8. A source compiled with an older version
    /// gets no root and no problem, so the rest of the run collects as usual.
    #[test]
    fn pre_0_8_source_is_skipped() {
        assert_pre_0_8_source_is_skipped(&source_paths(&[
            ("test/A.t.sol", "/project/test/A.t.sol"),
            ("test/Legacy.t.sol", "/project/test/Legacy.t.sol"),
        ]));
    }

    /// A skipped source is never opened, so the map naming every other
    /// selected source is complete without it.
    #[test]
    fn pre_0_8_source_needs_no_path() {
        assert_pre_0_8_source_is_skipped(&source_paths(&[(
            "test/A.t.sol",
            "/project/test/A.t.sol",
        )]));
    }

    /// The warning a skipped suite carries names the version that was too old
    /// and the oldest one Slang parses.
    #[test]
    fn unparsable_source_warns_with_both_versions() {
        let version = Version::new(0, 5, 17);

        let source = SuiteSourceData::unparsable_source(&version);

        assert_eq!(source.warnings.len(), 1, "{:?}", source.warnings);
        let warning = &source.warnings[0];
        assert!(warning.contains(&version.to_string()), "{warning}");
        assert!(
            warning.contains(&Version::from(LanguageVersion::EARLIEST).to_string()),
            "{warning}"
        );
        assert!(source.eip712_types.is_none());
        assert!(source.test_function_overrides.is_empty());
        assert!(source.allow_internal_expect_revert.is_empty());
    }

    /// An empty map disables collection, so a pre-0.8 source is not a
    /// problem. The run simply collects nothing.
    #[test]
    fn pre_0_8_source_is_fine_when_collection_is_disabled() {
        let contracts = test_contracts(&[("test/Legacy.t.sol", Version::new(0, 6, 12))]);

        assert!(test_source_roots(&TestSourcePaths::default(), contracts.keys()).is_none());
    }

    /// A source backing artifacts compiled at several versions is parsed with
    /// the newest grammar any of them needs, so a pre-0.8 artifact does not
    /// exempt a source that a 0.8 artifact also comes from.
    #[test]
    fn source_is_collected_from_when_any_artifact_is_0_8() {
        let contracts = test_contracts(&[
            ("test/A.t.sol", Version::new(0, 6, 12)),
            ("test/A.t.sol", Version::new(0, 8, 24)),
        ]);
        let paths = source_paths(&[("test/A.t.sol", "/project/test/A.t.sol")]);

        let (roots, errors) = enabled_test_source_roots(&paths, contracts.keys());

        assert_eq!(only_root(&roots).version, LanguageVersion::V0_8_24);
        assert!(errors.is_empty(), "{errors:?}");
    }
}
