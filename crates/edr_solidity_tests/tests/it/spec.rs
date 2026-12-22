//! Integration tests for EVM specifications.

use std::collections::BTreeMap;

use edr_solidity_tests::revm::primitives::hardfork::SpecId;

use crate::helpers::{assert_multiple, SolidityTestFilter, TestConfig, TEST_DATA_PARIS};

#[tokio::test(flavor = "multi_thread")]
async fn test_shanghai_compat() {
    let filter = SolidityTestFilter::contract("^ShanghaiCompat$");
    let mut config = TEST_DATA_PARIS.config_with_mock_rpc();
    config.evm_opts.spec = SpecId::SHANGHAI;
    TestConfig::with_filter(
        TEST_DATA_PARIS.runner_with_fuzz_persistence(config).await,
        filter,
    )
    .run()
    .await;
}

/// Requirement: `evmVersion.lowercase-names`
#[tokio::test(flavor = "multi_thread")]
async fn test_function_override_evm_version() {
    let filter = SolidityTestFilter::contract("^ShanghaiCompat(Override)?$");
    let config = TEST_DATA_PARIS.config_with_mock_rpc();
    let runner = TEST_DATA_PARIS.runner_with_fuzz_persistence(config).await;
    let results = runner
        .test_collect(filter)
        .await
        .expect("the run produces results")
        .suite_results;

    // PUSH0 fails under the default Merge spec. Both Shanghai spellings enable it.
    assert_multiple(
        &results,
        BTreeMap::from([
            (
                "paris/spec/ShanghaiCompat.t.sol:ShanghaiCompat",
                vec![("testPush0()", false, None, None, None)],
            ),
            (
                "paris/spec/ShanghaiCompatOverride.t.sol:ShanghaiCompatOverride",
                vec![
                    ("testPush0()", true, None, None, None),
                    ("testPush0Lowercase()", true, None, None, None),
                    (
                        "testUnknownVersion()",
                        false,
                        Some("unknown EVM version: 'unknown'".to_owned()),
                        None,
                        None,
                    ),
                ],
            ),
        ]),
    );
}
