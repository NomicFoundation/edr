#![cfg(feature = "test-utils")]

use std::{
    str::FromStr as _,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use edr_chain_l1::{
    rpc::{call::L1CallRequest, receipt::L1RpcTransactionReceipt, TransactionRequest},
    L1ChainSpec,
};
use edr_chain_spec::ExecutableTransaction as _;
use edr_gas_report::GasReport;
use edr_primitives::{bytes, Address, Bytes, HashSet, B256};
use edr_provider::{
    config::ProviderConfig,
    test_utils::{create_test_config, mine_block},
    MethodInvocation, Provider, ProviderErrorForChainSpec, ProviderRequest,
};
use edr_rpc_eth::jsonrpc;
use edr_signer::public_key_to_address;
use parking_lot::Mutex;

use crate::common::{
    blob::{fake_raw_transaction, fake_transaction},
    provider::{
        new_provider_from_config, send_transaction as send_transaction_request, transaction_receipt,
    },
};

/// JSON-RPC code of an internal error.
const INTERNAL_ERROR: i16 = -32603;

const INCREMENT_DEPLOYMENT_BYTECODE: &str =
    include_str!("../../../../data/deployment_bytecode/Increment.bin");

// > cast calldata 'function incBy(uint)' 1
const INCREMENT_CALLDATA: Bytes =
    bytes!("0x70119d060000000000000000000000000000000000000000000000000000000000000001");

// > cast calldata 'function incBy(uint)' 0
// Reverts after the first hit.
const INCREMENT_BY_ZERO_CALLDATA: Bytes =
    bytes!("0x70119d060000000000000000000000000000000000000000000000000000000000000000");

#[derive(Default)]
struct CoverageReporter {
    /// The hits passed to each callback call, in order.
    calls: Vec<HashSet<Bytes>>,
    hits: HashSet<Bytes>,
}

#[derive(Default)]
pub struct GasReporter {
    report: GasReport,
}

struct Fixture {
    deployed_address: Address,
    from: Address,
    provider: Provider<L1ChainSpec>,
}

fn assert_hits(reporter: &CoverageReporter) {
    assert_eq!(reporter.hits.len(), 2);
    assert_eq!(
        reporter.hits,
        [
            bytes!("0x0000000000000000000000000000000000000000000000000000000000000001"),
            bytes!("0x0000000000000000000000000000000000000000000000000000000000000002")
        ]
        .into_iter()
        .collect()
    );
}

fn provider_with_deployed_test_contract(
    coverage_reporter: Arc<Mutex<CoverageReporter>>,
    gas_reporter: Arc<Mutex<GasReporter>>,
) -> Fixture {
    let mut config = create_test_config();
    config.observability.on_collected_coverage_fn = Some(Box::new(move |hits| {
        let mut coverage_reporter = coverage_reporter.lock();
        coverage_reporter.calls.push(hits.clone());
        coverage_reporter.hits.extend(hits);

        Ok(())
    }));
    config.observability.on_collected_gas_report_fn = Some(Box::new(move |report| {
        let mut gas_reporter = gas_reporter.lock();
        gas_reporter.report.merge(report);
        Ok(())
    }));

    deploy_test_contract(config)
}

/// Creates a provider from `config` and deploys the test contract with its
/// first owned account.
fn deploy_test_contract(config: ProviderConfig<edr_chain_l1::Hardfork>) -> Fixture {
    let from = {
        let secret_key = config
            .owned_accounts
            .first()
            .expect("should have an account");

        public_key_to_address(secret_key.public_key())
    };

    let provider = new_provider_from_config(config).expect("Failed to construct provider");

    // Deploy test contract
    let transaction_hash = {
        let response = provider
            .handle_request(ProviderRequest::with_single(
                MethodInvocation::SendTransaction(TransactionRequest {
                    from,
                    data: Some(
                        Bytes::from_str(INCREMENT_DEPLOYMENT_BYTECODE).expect("Invalid bytecode"),
                    ),
                    ..TransactionRequest::default()
                }),
            ))
            .expect("Failed to deploy test contract");

        response
            .deserialize_result::<B256>()
            .expect("Failed to deserialize transaction hash")
    };

    // Retrieve the deployed address
    let deployed_address = {
        let response = provider
            .handle_request(ProviderRequest::with_single(
                MethodInvocation::GetTransactionReceipt(transaction_hash),
            ))
            .expect("Failed to get transaction receipt");

        let receipt: L1RpcTransactionReceipt = response
            .deserialize_result()
            .expect("Failed to deserialize transaction receipt");

        receipt
            .contract_address
            .expect("Failed to get contract address")
    };

    Fixture {
        deployed_address,
        from,
        provider,
    }
}

/// Returns a provider with the test contract deployed, whose coverage callback
/// fails from then on.
fn provider_with_failing_coverage_callback() -> Fixture {
    let fail = Arc::new(AtomicBool::new(false));

    let mut config = create_test_config();
    config.observability.on_collected_coverage_fn = Some(Box::new({
        let fail = fail.clone();
        move |_hits| {
            if fail.load(Ordering::SeqCst) {
                Err("coverage callback failed".into())
            } else {
                Ok(())
            }
        }
    }));

    let fixture = deploy_test_contract(config);
    fail.store(true, Ordering::SeqCst);

    fixture
}

/// Asserts that `result` failed with an internal error (`-32603`).
fn assert_internal_error<T: std::fmt::Debug>(
    result: Result<T, ProviderErrorForChainSpec<L1ChainSpec>>,
) {
    let error = result.expect_err("the failing coverage callback should fail the request");
    assert_eq!(jsonrpc::Error::from(error).code, INTERNAL_ERROR);
}

/// Requirement: `observability.codeCoverage.reported-for-executed-transaction`
#[tokio::test(flavor = "multi_thread")]
async fn call() -> anyhow::Result<()> {
    let coverage_reporter = Arc::new(Mutex::default());
    let gas_reporter = Arc::new(Mutex::default());

    let Fixture {
        deployed_address,
        from,
        provider,
    } = provider_with_deployed_test_contract(coverage_reporter.clone(), gas_reporter.clone());

    let _response =
        provider.handle_request(ProviderRequest::with_single(MethodInvocation::Call(
            L1CallRequest {
                from: Some(from),
                to: Some(deployed_address),
                data: Some(INCREMENT_CALLDATA),
                ..L1CallRequest::default()
            },
            None,
            None,
        )))?;

    assert_hits(&coverage_reporter.lock());

    Ok(())
}

/// Requirement: `observability.codeCoverage.hits-per-execution`
#[tokio::test(flavor = "multi_thread")]
async fn call_reports_its_hits_in_a_single_callback_call() -> anyhow::Result<()> {
    let coverage_reporter = Arc::new(Mutex::<CoverageReporter>::default());
    let gas_reporter = Arc::new(Mutex::default());

    let Fixture {
        deployed_address,
        from,
        provider,
    } = provider_with_deployed_test_contract(coverage_reporter.clone(), gas_reporter.clone());
    coverage_reporter.lock().calls.clear();

    let _response =
        provider.handle_request(ProviderRequest::with_single(MethodInvocation::Call(
            L1CallRequest {
                from: Some(from),
                to: Some(deployed_address),
                data: Some(INCREMENT_CALLDATA),
                ..L1CallRequest::default()
            },
            None,
            None,
        )))?;

    let coverage_reporter = coverage_reporter.lock();
    assert_eq!(coverage_reporter.calls.len(), 1);
    assert_eq!(
        coverage_reporter.calls[0],
        [
            bytes!("0x0000000000000000000000000000000000000000000000000000000000000001"),
            bytes!("0x0000000000000000000000000000000000000000000000000000000000000002")
        ]
        .into_iter()
        .collect()
    );

    Ok(())
}

/// Requirement: `observability.codeCoverage.reported-for-executed-transaction`
#[tokio::test(flavor = "multi_thread")]
async fn debug_trace_call() -> anyhow::Result<()> {
    let coverage_reporter = Arc::new(Mutex::default());
    let gas_reporter = Arc::new(Mutex::default());

    let Fixture {
        deployed_address,
        from,
        provider,
    } = provider_with_deployed_test_contract(coverage_reporter.clone(), gas_reporter.clone());

    let _response = provider.handle_request(ProviderRequest::with_single(
        MethodInvocation::DebugTraceCall(
            L1CallRequest {
                from: Some(from),
                to: Some(deployed_address),
                data: Some(INCREMENT_CALLDATA),
                ..L1CallRequest::default()
            },
            None,
            None,
        ),
    ))?;

    assert_hits(&coverage_reporter.lock());

    Ok(())
}

/// Requirement: `observability.codeCoverage.reported-for-executed-transaction`
#[tokio::test(flavor = "multi_thread")]
async fn debug_trace_transaction() -> anyhow::Result<()> {
    let coverage_reporter = Arc::new(Mutex::default());
    let gas_reporter = Arc::new(Mutex::default());

    let Fixture {
        deployed_address,
        from,
        provider,
    } = provider_with_deployed_test_contract(coverage_reporter.clone(), gas_reporter.clone());

    let transaction_hash: B256 = {
        let response = provider.handle_request(ProviderRequest::with_single(
            MethodInvocation::SendTransaction(TransactionRequest {
                from,
                to: Some(deployed_address),
                data: Some(INCREMENT_CALLDATA),
                ..TransactionRequest::default()
            }),
        ))?;

        response
            .deserialize_result()
            .expect("Failed to deserialize transaction hash")
    };

    // Reset the hits after the transaction
    coverage_reporter.lock().hits.clear();

    let _response = provider.handle_request(ProviderRequest::with_single(
        MethodInvocation::DebugTraceTransaction(transaction_hash, None),
    ))?;

    assert_hits(&coverage_reporter.lock());

    Ok(())
}

/// Requirement: `observability.codeCoverage.reported-for-executed-transaction`
#[tokio::test(flavor = "multi_thread")]
async fn debug_trace_transaction_reports_only_the_traced_transaction() -> anyhow::Result<()> {
    let coverage_reporter = Arc::new(Mutex::<CoverageReporter>::default());
    let gas_reporter = Arc::new(Mutex::default());

    let Fixture {
        deployed_address,
        from,
        provider,
    } = provider_with_deployed_test_contract(coverage_reporter.clone(), gas_reporter.clone());

    provider.handle_request(ProviderRequest::with_single(
        MethodInvocation::EvmSetAutomine(false),
    ))?;

    // Two transactions in the same block: the first is re-executed, unobserved,
    // before the second is traced.
    let mut transaction_hashes = Vec::new();
    for _ in 0..2 {
        let response = provider.handle_request(ProviderRequest::with_single(
            MethodInvocation::SendTransaction(TransactionRequest {
                from,
                to: Some(deployed_address),
                data: Some(INCREMENT_CALLDATA),
                // Small enough for both transactions to fit in one block.
                gas: Some(1_000_000),
                ..TransactionRequest::default()
            }),
        ))?;
        transaction_hashes.push(response.deserialize_result::<B256>()?);
    }
    provider.handle_request(ProviderRequest::with_single(MethodInvocation::EvmMine(
        None,
    )))?;

    coverage_reporter.lock().calls.clear();

    let _response = provider.handle_request(ProviderRequest::with_single(
        MethodInvocation::DebugTraceTransaction(transaction_hashes[1], None),
    ))?;

    let coverage_reporter = coverage_reporter.lock();
    assert_eq!(coverage_reporter.calls.len(), 1);
    assert_eq!(
        coverage_reporter.calls[0],
        [
            bytes!("0x0000000000000000000000000000000000000000000000000000000000000001"),
            bytes!("0x0000000000000000000000000000000000000000000000000000000000000002")
        ]
        .into_iter()
        .collect()
    );

    Ok(())
}

/// Requirement: `observability.codeCoverage.reported-for-executed-transaction`
#[tokio::test(flavor = "multi_thread")]
async fn estimate_gas() -> anyhow::Result<()> {
    let coverage_reporter = Arc::new(Mutex::default());
    let gas_reporter = Arc::new(Mutex::default());

    let Fixture {
        deployed_address,
        from,
        provider,
    } = provider_with_deployed_test_contract(coverage_reporter.clone(), gas_reporter.clone());

    let _response =
        provider.handle_request(ProviderRequest::with_single(MethodInvocation::EstimateGas(
            L1CallRequest {
                from: Some(from),
                to: Some(deployed_address),
                data: Some(INCREMENT_CALLDATA),
                ..L1CallRequest::default()
            },
            None,
        )))?;

    assert_hits(&coverage_reporter.lock());

    Ok(())
}

/// Requirement: `observability.codeCoverage.reported-for-executed-transaction`
#[tokio::test(flavor = "multi_thread")]
async fn send_transaction() -> anyhow::Result<()> {
    let coverage_reporter = Arc::new(Mutex::default());
    let gas_reporter = Arc::new(Mutex::default());

    let Fixture {
        deployed_address,
        from,
        provider,
    } = provider_with_deployed_test_contract(coverage_reporter.clone(), gas_reporter.clone());

    let _response = provider.handle_request(ProviderRequest::with_single(
        MethodInvocation::SendTransaction(TransactionRequest {
            from,
            to: Some(deployed_address),
            data: Some(INCREMENT_CALLDATA),
            ..TransactionRequest::default()
        }),
    ))?;

    assert_hits(&coverage_reporter.lock());

    Ok(())
}

/// Requirement: `observability.codeCoverage.reported-for-executed-transaction`
/// Requirement: `observability.codeCoverage.hits-per-execution`
#[tokio::test(flavor = "multi_thread")]
async fn mined_block_reports_each_transaction_in_block_order() -> anyhow::Result<()> {
    let coverage_reporter = Arc::new(Mutex::<CoverageReporter>::default());
    let gas_reporter = Arc::new(Mutex::default());

    let Fixture {
        deployed_address,
        from,
        provider,
    } = provider_with_deployed_test_contract(coverage_reporter.clone(), gas_reporter.clone());

    provider.handle_request(ProviderRequest::with_single(
        MethodInvocation::EvmSetAutomine(false),
    ))?;

    // Different hits per transaction, to tell their callback calls apart.
    let transaction_hashes = [INCREMENT_BY_ZERO_CALLDATA, INCREMENT_CALLDATA]
        .into_iter()
        .map(|data| {
            send_transaction_request(
                &provider,
                TransactionRequest {
                    from,
                    to: Some(deployed_address),
                    data: Some(data),
                    // Small enough for both transactions to fit in one block.
                    gas: Some(1_000_000),
                    ..TransactionRequest::default()
                },
            )
        })
        .collect::<anyhow::Result<Vec<_>>>()?;

    coverage_reporter.lock().calls.clear();
    mine_block(&provider);

    let first_receipt = transaction_receipt(&provider, transaction_hashes[0])?;
    let second_receipt = transaction_receipt(&provider, transaction_hashes[1])?;
    assert_eq!(first_receipt.block_hash, second_receipt.block_hash);
    assert_eq!(first_receipt.transaction_index, 0);
    assert_eq!(second_receipt.transaction_index, 1);

    let coverage_reporter = coverage_reporter.lock();
    assert_eq!(
        coverage_reporter.calls,
        [
            [bytes!(
                "0x0000000000000000000000000000000000000000000000000000000000000001"
            )]
            .into_iter()
            .collect::<HashSet<_>>(),
            [
                bytes!("0x0000000000000000000000000000000000000000000000000000000000000001"),
                bytes!("0x0000000000000000000000000000000000000000000000000000000000000002")
            ]
            .into_iter()
            .collect()
        ]
    );

    Ok(())
}

/// Tests that coverage instrumentation preserves the returndata buffer across
/// various scenarios (forwarded calls, reverts, child deployments).
mod returndata {
    use std::sync::Arc;

    use edr_chain_l1::{rpc::call::L1CallRequest, L1ChainSpec};
    use edr_primitives::{bytes, Bytes};
    use edr_provider::{
        test_utils::{create_test_config, deploy_contract},
        time::CurrentTime,
        MethodInvocation, NoopLogger, Provider, ProviderRequest,
    };
    use edr_signer::public_key_to_address;
    use parking_lot::RwLock;
    use tokio::runtime;

    const COVERAGE_CALL_BYTECODE: &str =
        include_str!("../../../../data/deployment_bytecode/CoverageCall.bin");

    struct Fixture {
        from: edr_primitives::Address,
        provider: Provider<L1ChainSpec>,
    }

    fn create_provider_with_coverage() -> Fixture {
        let mut config = create_test_config();
        // We need to activate coverage measurement for these tests, but don't use the
        // result.
        config.observability.on_collected_coverage_fn = Some(Box::new(move |_hits| Ok(())));

        let from = {
            let secret_key = config
                .owned_accounts
                .first_mut()
                .expect("should have an account");
            public_key_to_address(secret_key.public_key())
        };

        let logger = Box::new(NoopLogger::<L1ChainSpec>::default());
        let subscriber = Box::new(|_event| {});
        let provider = Provider::new(
            runtime::Handle::current(),
            logger,
            subscriber,
            config,
            Arc::new(RwLock::default()),
            CurrentTime,
        )
        .expect("Failed to construct provider");

        Fixture { from, provider }
    }

    fn coverage_call_bytecode() -> Bytes {
        let hex = COVERAGE_CALL_BYTECODE.trim().strip_prefix("0x").unwrap();
        Bytes::from(hex::decode(hex).expect("invalid hex in CoverageCall.bin"))
    }

    /// Decodes the revert reason from a hex-encoded `Error(string)` return
    /// value.
    fn decode_revert_reason(hex_result: &str) -> String {
        let bytes: Bytes = hex_result.parse().expect("invalid hex");
        let return_data = edr_solidity::return_data::ReturnData::new(&bytes);
        assert!(
            return_data.is_error_return_data(),
            "expected error revert data, got: {hex_result}"
        );
        return_data.decode_error().expect("failed to decode error")
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn forward_successful_call() -> anyhow::Result<()> {
        let Fixture { from, provider } = create_provider_with_coverage();

        let bytecode = coverage_call_bytecode();
        let deployed_address = deploy_contract(&provider, from, bytecode)?;

        // forwardSuccessfulCall() => 0xc07303ab
        let calldata: Bytes = bytes!("0xc07303ab");

        let response =
            provider.handle_request(ProviderRequest::with_single(MethodInvocation::Call(
                L1CallRequest {
                    from: Some(from),
                    to: Some(deployed_address),
                    data: Some(calldata),
                    ..L1CallRequest::default()
                },
                None,
                None,
            )))?;

        // Target.getValue() returns uint256(42), forwarded via returndatacopy.
        let result: String = response.deserialize_result()?;
        let expected = format!("0x{:0>64}", hex::encode(42u32.to_be_bytes()));
        assert_eq!(result, expected, "forwardSuccessfulCall() should return 42");

        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn forward_reverted_call() -> anyhow::Result<()> {
        let Fixture { from, provider } = create_provider_with_coverage();

        let bytecode = coverage_call_bytecode();
        let deployed_address = deploy_contract(&provider, from, bytecode)?;

        // forwardRevertedCall() => 0x4cc06e6d
        let calldata: Bytes = bytes!("0x4cc06e6d");

        let response =
            provider.handle_request(ProviderRequest::with_single(MethodInvocation::Call(
                L1CallRequest {
                    from: Some(from),
                    to: Some(deployed_address),
                    data: Some(calldata),
                    ..L1CallRequest::default()
                },
                None,
                None,
            )))?;

        // forwardRevertedCall() returns the raw ABI-encoded revert data from
        // Target.willRevert() via returndatacopy.
        let result: String = response.deserialize_result()?;
        let reason = decode_revert_reason(&result);
        assert_eq!(reason, "expected revert reason");

        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn deploy_child() -> anyhow::Result<()> {
        let Fixture { from, provider } = create_provider_with_coverage();

        let bytecode = coverage_call_bytecode();
        let deployed_address = deploy_contract(&provider, from, bytecode)?;

        // deployChild() => 0x2053bfe6
        let calldata: Bytes = bytes!("0x2053bfe6");

        let response =
            provider.handle_request(ProviderRequest::with_single(MethodInvocation::Call(
                L1CallRequest {
                    from: Some(from),
                    to: Some(deployed_address),
                    data: Some(calldata),
                    ..L1CallRequest::default()
                },
                None,
                None,
            )))?;

        // The EVM does not populate returndata for successful deployments, so
        // returndatasize() is 0 and the raw assembly return produces empty output.
        let result: String = response.deserialize_result()?;
        assert_eq!(
            result, "0x",
            "deployChild() should return empty data after successful CREATE"
        );

        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn deploy_reverting_child() -> anyhow::Result<()> {
        let Fixture { from, provider } = create_provider_with_coverage();

        let bytecode = coverage_call_bytecode();
        let deployed_address = deploy_contract(&provider, from, bytecode)?;

        // deployRevertingChild() => 0xe2a529b6
        let calldata: Bytes = bytes!("0xe2a529b6");

        let response =
            provider.handle_request(ProviderRequest::with_single(MethodInvocation::Call(
                L1CallRequest {
                    from: Some(from),
                    to: Some(deployed_address),
                    data: Some(calldata),
                    ..L1CallRequest::default()
                },
                None,
                None,
            )))?;

        // deployRevertingChild() returns the raw ABI-encoded revert data from the
        // failed CoverageDeployRevert constructor via returndatacopy.
        let result: String = response.deserialize_result()?;
        let reason = decode_revert_reason(&result);
        assert_eq!(reason, "constructor failed");

        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn failing_callback_fails_send_transaction_with_internal_error() -> anyhow::Result<()> {
    let Fixture {
        deployed_address,
        from,
        provider,
    } = provider_with_failing_coverage_callback();

    assert_internal_error(provider.handle_request(ProviderRequest::with_single(
        MethodInvocation::SendTransaction(TransactionRequest {
            from,
            to: Some(deployed_address),
            data: Some(INCREMENT_CALLDATA),
            ..TransactionRequest::default()
        }),
    )));

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn failing_callback_fails_mine_with_internal_error() -> anyhow::Result<()> {
    let Fixture {
        deployed_address,
        from,
        provider,
    } = provider_with_failing_coverage_callback();

    provider.handle_request(ProviderRequest::with_single(
        MethodInvocation::EvmSetAutomine(false),
    ))?;
    for _ in 0..2 {
        provider.handle_request(ProviderRequest::with_single(
            MethodInvocation::SendTransaction(TransactionRequest {
                from,
                to: Some(deployed_address),
                data: Some(INCREMENT_CALLDATA),
                // Small enough for both transactions to fit in one block.
                gas: Some(1_000_000),
                ..TransactionRequest::default()
            }),
        ))?;
    }

    assert_internal_error(provider.handle_request(ProviderRequest::with_single(
        MethodInvocation::EvmMine(None),
    )));

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn failing_callback_fails_call_with_internal_error() -> anyhow::Result<()> {
    let Fixture {
        deployed_address,
        from,
        provider,
    } = provider_with_failing_coverage_callback();

    assert_internal_error(provider.handle_request(ProviderRequest::with_single(
        MethodInvocation::Call(
            L1CallRequest {
                from: Some(from),
                to: Some(deployed_address),
                data: Some(INCREMENT_CALLDATA),
                ..L1CallRequest::default()
            },
            None,
            None,
        ),
    )));

    Ok(())
}

/// Blob transactions are mined on their own, not through the mempool.
#[tokio::test(flavor = "multi_thread")]
async fn failing_callback_fails_send_blob_transaction_with_internal_error() -> anyhow::Result<()> {
    let mut config = create_test_config();
    config.chain_id = fake_transaction()
        .chain_id()
        .expect("Blob transaction has chain ID");
    config.observability.on_collected_coverage_fn =
        Some(Box::new(|_hits| Err("coverage callback failed".into())));
    let provider = new_provider_from_config(config)?;

    assert_internal_error(provider.handle_request(ProviderRequest::with_single(
        MethodInvocation::SendRawTransaction(fake_raw_transaction()),
    )));

    Ok(())
}
