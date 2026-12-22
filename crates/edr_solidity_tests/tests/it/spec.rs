//! Integration tests for EVM specifications.

use std::collections::BTreeMap;

use edr_solidity_tests::revm::primitives::hardfork::SpecId;

use crate::helpers::{assert_multiple, SolidityTestFilter, TestConfig, TEST_DATA_PARIS};

#[tokio::test(flavor = "multi_thread")]
async fn test_shanghai_compat() {
    let filter = SolidityTestFilter::new("", "ShanghaiCompat", ".*spec");
    let mut config = TEST_DATA_PARIS.config_with_mock_rpc();
    config.evm_opts.spec = SpecId::SHANGHAI;
    TestConfig::with_filter(
        TEST_DATA_PARIS.runner_with_fuzz_persistence(config).await,
        filter,
    )
    .run()
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_function_override_evm_version() {
    let filter = SolidityTestFilter::new(".*", ".*", ".*spec/ShanghaiCompat.t.sol");

    // Without override, PUSH0 is not available in the Merge spec, so the test
    // fails.
    let config = TEST_DATA_PARIS.config_with_mock_rpc();
    let runner = TEST_DATA_PARIS.runner_with_fuzz_persistence(config).await;
    let results = runner
        .test_collect(filter.clone())
        .await
        .expect("the run produces results")
        .suite_results;

    assert_multiple(
        &results,
        BTreeMap::from([(
            "paris/spec/ShanghaiCompat.t.sol:ShanghaiCompat",
            vec![("testPush0()", false, None, None, None)],
        )]),
    );

    // With the inline `evmVersion` directive (in `ShanghaiCompatOverride.t.sol`)
    // set to Shanghai, PUSH0 becomes available and the test passes.
    let override_filter =
        SolidityTestFilter::new(".*", ".*", ".*spec/ShanghaiCompatOverride.t.sol");
    let config = TEST_DATA_PARIS.config_with_mock_rpc();
    let runner = TEST_DATA_PARIS.runner_with_fuzz_persistence(config).await;
    let results = runner
        .test_collect(override_filter)
        .await
        .expect("the run produces results")
        .suite_results;

    assert_multiple(
        &results,
        BTreeMap::from([(
            "paris/spec/ShanghaiCompatOverride.t.sol:ShanghaiCompatOverride",
            vec![("testPush0()", true, None, None, None)],
        )]),
    );
}

/// On Amsterdam, a test that creates state after calling a cheatcode has the
/// state gas reservoir to pay for it.
#[tokio::test(flavor = "multi_thread")]
async fn test_state_gas_after_cheatcode_on_amsterdam() {
    let test_data = crate::helpers::L1ForgeTestData::new(
        crate::helpers::ForgeTestProfile::Default,
        edr_chain_l1::Hardfork::Amsterdam,
    )
    .expect("linking ok");
    let filter = SolidityTestFilter::new(".*", ".*", ".*spec/StateGasAfterCheatcode.t.sol");
    let runner = test_data.runner().await;
    let results = runner
        .test_collect(filter)
        .await
        .expect("the run produces results")
        .suite_results;

    assert_multiple(
        &results,
        BTreeMap::from([(
            "default/spec/StateGasAfterCheatcode.t.sol:StateGasAfterCheatcodeTest",
            vec![("testCreateAfterCheatcode()", true, None, None, None)],
        )]),
    );
}
