import chai, { assert } from "chai";
import chaiAsPromised from "chai-as-promised";
import * as path from "path";

import {
  EdrContext,
  SuiteResult,
  TestSourceError,
  TestSourceFileError,
  L1_CHAIN_TYPE,
  l1HardforkLatest,
  l1HardforkToString,
  l1SolidityTestRunnerFactory,
} from "..";
import { loadContract, runAllSolidityTests } from "./helpers";

chai.use(chaiAsPromised);

describe("Solidity Tests", () => {
  const context = new EdrContext();

  before(async () => {
    await context.registerSolidityTestRunnerFactory(
      L1_CHAIN_TYPE,
      l1SolidityTestRunnerFactory()
    );
  });

  it("executes basic tests", async function () {
    const artifacts = [
      loadContract("./data/artifacts/default/SetupConsistencyCheck.json"),
      loadContract("./data/artifacts/default/PaymentFailureTest.json"),
    ];
    // All artifacts are test suites.
    const testSuites = artifacts.map((artifact) => artifact.id);
    const config = {
      disableTransactionGasCap: true,
      projectRoot: __dirname,
      hardfork: l1HardforkToString(l1HardforkLatest()),
    };

    const [, results] = await runAllSolidityTests(
      context,
      L1_CHAIN_TYPE,
      artifacts,
      testSuites,
      config
    );

    assert.equal(results.length, artifacts.length);

    for (const res of results) {
      if (res.id.name.includes("SetupConsistencyCheck")) {
        assert.equal(res.testResults.length, 2);
        assert.equal(res.testResults[0].status, "Success");
        assert.equal(res.testResults[1].status, "Success");
      } else if (res.id.name.includes("PaymentFailureTest")) {
        assert.equal(res.testResults.length, 1);
        assert.equal(res.testResults[0].status, "Failure");
      } else {
        assert.fail("Unexpected test suite name: " + res.id.name);
      }
    }
  });

  it("exposes the stack-trace kind tag for a failing test", async function () {
    const artifacts = [
      loadContract("./data/artifacts/default/PaymentFailureTest.json"),
    ];
    const testSuites = artifacts.map((artifact) => artifact.id);

    const [, results] = await runAllSolidityTests(
      context,
      L1_CHAIN_TYPE,
      artifacts,
      testSuites,
      {
        disableTransactionGasCap: true,
        projectRoot: __dirname,
        hardfork: l1HardforkToString(l1HardforkLatest()),
      }
    );

    const failure = results[0].testResults[0];
    assert.equal(failure.status, "Failure");

    const trace = failure.stackTrace();
    if (trace === null) {
      // collectStackTraces defaults to OnFailure, so a failing test must
      // produce a stack trace; null would make the kind assertion vacuous.
      assert.fail("expected a stack-trace result for the failing test");
    } else {
      assert.oneOf(trace.kind, [
        "StackTrace",
        "UnexpectedError",
        "HeuristicFailed",
        "UnsafeToReplay",
      ]);
    }
  });

  it("throws errors", async function () {
    const artifacts = [
      loadContract("./data/artifacts/default/SetupConsistencyCheck.json"),
      loadContract("./data/artifacts/default/PaymentFailureTest.json"),
    ];
    // All artifacts are test suites.
    const testSuites = artifacts.map((artifact) => artifact.id);
    const config = {
      projectRoot: __dirname,
      hardfork: l1HardforkToString(l1HardforkLatest()),
      // Memory limit is too large
      memoryLimit: 2n ** 65n,
    };

    await assert.isRejected(
      runAllSolidityTests(
        context,
        L1_CHAIN_TYPE,
        artifacts,
        testSuites,
        config
      ),
      Error
    );
  });

  it("error callback is called if contract bytecode is invalid", async function () {
    const artifacts = [
      loadContract("./data/artifacts/default/SetupConsistencyCheck.json"),
      loadContract("./data/artifacts/default/PaymentFailureTest.json"),
    ];
    // All artifacts are test suites.
    const testSuites = artifacts.map((artifact) => artifact.id);
    const config = {
      projectRoot: __dirname,
      hardfork: l1HardforkToString(l1HardforkLatest()),
    };

    artifacts[0].contract.bytecode = "invalid bytecode";

    await assert.isRejected(
      runAllSolidityTests(
        context,
        L1_CHAIN_TYPE,
        artifacts,
        testSuites,
        config
      ),
      new RegExp("Hex decoding error")
    );
  });

  // The EIP-712 type cheatcodes resolve type names by parsing the running
  // test contract's Solidity sources. The sources are read from the absolute
  // paths supplied via `testSourcePaths` (keyed by the artifacts' solc source
  // names); mapped (non-relative) imports resolve through `importMappings`.
  const eip712TestSourcePaths = {
    "data/contracts/Eip712ResolveTest.t.sol": path.join(
      __dirname,
      "data/contracts/Eip712ResolveTest.t.sol"
    ),
    "data/contracts/Eip712UnknownTest.t.sol": path.join(
      __dirname,
      "data/contracts/Eip712UnknownTest.t.sol"
    ),
  };
  const eip712ImportMappings = {
    "@fixtures/Eip712External.sol": path.join(
      __dirname,
      "data/contracts/external/Eip712External.sol"
    ),
  };

  it("resolves EIP-712 types from the test contract's sources", async function () {
    const artifacts = [
      loadContract("./data/artifacts/default/Eip712ResolveTest.json"),
    ];
    const testSuites = artifacts.map((artifact) => artifact.id);

    const [, results] = await runAllSolidityTests(
      context,
      L1_CHAIN_TYPE,
      artifacts,
      testSuites,
      {
        disableTransactionGasCap: true,
        projectRoot: __dirname,
        hardfork: l1HardforkToString(l1HardforkLatest()),
        testSourcePaths: eip712TestSourcePaths,
        importMappings: eip712ImportMappings,
      }
    );

    assert.equal(results.length, 1);
    const suite = results[0];
    assert.isAbove(suite.testResults.length, 0);
    for (const res of suite.testResults) {
      assert.equal(
        res.status,
        "Success",
        `${res.name} failed: ${JSON.stringify(res.reason)}`
      );
    }
  });

  it("fails when an EIP-712 type cannot be resolved from sources", async function () {
    const artifacts = [
      loadContract("./data/artifacts/default/Eip712UnknownTest.json"),
    ];
    const testSuites = artifacts.map((artifact) => artifact.id);

    const [, results] = await runAllSolidityTests(
      context,
      L1_CHAIN_TYPE,
      artifacts,
      testSuites,
      {
        disableTransactionGasCap: true,
        projectRoot: __dirname,
        hardfork: l1HardforkToString(l1HardforkLatest()),
        testSourcePaths: eip712TestSourcePaths,
      }
    );

    assert.equal(results.length, 1);
    const suite = results[0];
    assert.equal(suite.testResults.length, 1);
    assert.equal(suite.testResults[0].status, "Failure");
  });

  it("resolves EIP-712 types across multiple suites in one run", async function () {
    // Exercises collection over two different root sources within a single
    // test run (the sources are parsed in parallel when the run starts).
    const artifacts = [
      loadContract("./data/artifacts/default/Eip712ResolveTest.json"),
      loadContract("./data/artifacts/default/Eip712UnknownTest.json"),
    ];
    const testSuites = artifacts.map((artifact) => artifact.id);

    const [, results] = await runAllSolidityTests(
      context,
      L1_CHAIN_TYPE,
      artifacts,
      testSuites,
      {
        disableTransactionGasCap: true,
        projectRoot: __dirname,
        hardfork: l1HardforkToString(l1HardforkLatest()),
        testSourcePaths: eip712TestSourcePaths,
        importMappings: eip712ImportMappings,
      }
    );

    assert.equal(results.length, 2);
    for (const suite of results) {
      if (suite.id.name.includes("Eip712ResolveTest")) {
        for (const res of suite.testResults) {
          assert.equal(res.status, "Success", `${res.name} failed`);
        }
      } else if (suite.id.name.includes("Eip712UnknownTest")) {
        assert.equal(suite.testResults[0].status, "Failure");
      } else {
        assert.fail("Unexpected test suite name: " + suite.id.name);
      }
    }
  });

  // `Eip712ExcludeTest.t.sol` reaches two different `Permit` structs, its own
  // and a vendored one. The name is ambiguous until `eip712ExcludeGlobs` drops
  // one of the two files, and the globs are matched relative to `projectRoot`.
  const eip712ExcludeTestSource = "data/contracts/Eip712ExcludeTest.t.sol";
  const eip712ExcludeTestSourcePaths = {
    [eip712ExcludeTestSource]: path.join(__dirname, eip712ExcludeTestSource),
  };
  const vendorExcludeGlob = "data/contracts/vendor/**";

  async function runEip712ExcludeSuite(
    eip712ExcludeGlobs: string[]
  ): Promise<SuiteResult> {
    const artifacts = [
      loadContract("./data/artifacts/default/Eip712ExcludeTest.json"),
    ];
    const testSuites = artifacts.map((artifact) => artifact.id);

    const [, results] = await runAllSolidityTests(
      context,
      L1_CHAIN_TYPE,
      artifacts,
      testSuites,
      {
        disableTransactionGasCap: true,
        projectRoot: __dirname,
        hardfork: l1HardforkToString(l1HardforkLatest()),
        testSourcePaths: eip712ExcludeTestSourcePaths,
        eip712ExcludeGlobs,
      }
    );

    assert.equal(results.length, 1);
    return results[0];
  }

  it("resolves a clashing EIP-712 type once the other source is excluded", async function () {
    const suite = await runEip712ExcludeSuite([vendorExcludeGlob]);

    assert.equal(suite.testResults.length, 1);
    assert.equal(
      suite.testResults[0].status,
      "Success",
      `${suite.testResults[0].name} failed: ${JSON.stringify(
        suite.testResults[0].reason
      )}`
    );
  });

  it("leaves a clashing EIP-712 type unresolvable without an exclusion", async function () {
    const suite = await runEip712ExcludeSuite([]);

    assert.equal(suite.testResults.length, 1);
    assert.equal(suite.testResults[0].status, "Failure");
    assert.include(suite.testResults[0].reason, "conflicting definitions");
  });

  it("rejects an exclusion glob that cannot be compiled", async function () {
    await assert.isRejected(
      runEip712ExcludeSuite(["data/contracts/["]),
      /invalid source exclusion glob `data\/contracts\/\[`/
    );
  });

  // A parsed source is identified by its file, so a file two source names
  // point at is rejected when the runner is built, before any test executes.
  it("rejects two source names pointing at one file", async function () {
    const artifacts = [
      loadContract("./data/artifacts/default/Eip712ExcludeTest.json"),
    ];
    const testSuites = artifacts.map((artifact) => artifact.id);
    const aliasSource = "data/contracts/Eip712ExcludeAlias.t.sol";

    await assert.isRejected(
      runAllSolidityTests(context, L1_CHAIN_TYPE, artifacts, testSuites, {
        disableTransactionGasCap: true,
        projectRoot: __dirname,
        hardfork: l1HardforkToString(l1HardforkLatest()),
        testSourcePaths: {
          ...eip712ExcludeTestSourcePaths,
          [aliasSource]: eip712ExcludeTestSourcePaths[eip712ExcludeTestSource],
        },
      }),
      new RegExp(
        `\`testSourcePaths\` entries \`${aliasSource}\` and \`${eip712ExcludeTestSource}\` name the same file: .*${path.basename(
          eip712ExcludeTestSource
        )}; one source name per file`
      )
    );
  });

  // A non-empty `testSourcePaths` must name the source of every selected test
  // suite, with no exceptions. A missing entry rejects the run before any test
  // executes, carrying the structured `testSourceErrors` array on the thrown
  // error.
  // Typed against the generated `TestSourceError` union rather than a
  // hand-written shape, so a typings regression fails to compile here.
  async function expectSourceErrors(
    run: Promise<unknown>
  ): Promise<TestSourceFileError[]> {
    let caught: unknown = null;
    try {
      await run;
    } catch (error) {
      caught = error;
    }
    assert.isNotNull(caught, "expected the run to reject");
    const { testSourceErrors } = caught as {
      testSourceErrors?: TestSourceError[];
    };
    assert.isArray(testSourceErrors);
    const sourceErrors = testSourceErrors!.filter(
      (entry): entry is TestSourceFileError => entry.kind === "source"
    );
    assert.equal(
      sourceErrors.length,
      testSourceErrors!.length,
      "expected only source-level problems"
    );
    return sourceErrors;
  }

  it("rejects when a test suite's source path is not provided", async function () {
    const artifacts = [
      loadContract("./data/artifacts/default/Eip712ResolveTest.json"),
      loadContract("./data/artifacts/default/Eip712UnknownTest.json"),
    ];
    const testSuites = artifacts.map((artifact) => artifact.id);

    const errors = await expectSourceErrors(
      runAllSolidityTests(context, L1_CHAIN_TYPE, artifacts, testSuites, {
        disableTransactionGasCap: true,
        projectRoot: __dirname,
        hardfork: l1HardforkToString(l1HardforkLatest()),
        // Non-empty, but missing the entry for Eip712UnknownTest.t.sol.
        testSourcePaths: {
          "data/contracts/Eip712ResolveTest.t.sol": path.join(
            __dirname,
            "data/contracts/Eip712ResolveTest.t.sol"
          ),
        },
        importMappings: eip712ImportMappings,
      })
    );

    assert.equal(errors.length, 1);
    assert.equal(errors[0].kind, "source");
    assert.equal(
      errors[0].sourceName,
      "data/contracts/Eip712UnknownTest.t.sol"
    );
    assert.equal(errors[0].problem.kind, "TestSourcePathNotProvided");
  });

  it("rejects when a test source cannot be parsed", async function () {
    const artifacts = [
      loadContract("./data/artifacts/default/Eip712UnknownTest.json"),
    ];
    const testSuites = artifacts.map((artifact) => artifact.id);

    const errors = await expectSourceErrors(
      runAllSolidityTests(context, L1_CHAIN_TYPE, artifacts, testSuites, {
        disableTransactionGasCap: true,
        projectRoot: __dirname,
        hardfork: l1HardforkToString(l1HardforkLatest()),
        // Point the suite's source at a file that cannot be parsed to an
        // AST, simulating an on-disk source that diverged from its compiled
        // artifact.
        testSourcePaths: {
          "data/contracts/Eip712UnknownTest.t.sol": path.join(
            __dirname,
            "data/contracts/Eip712SyntaxError.sol"
          ),
        },
      })
    );

    assert.equal(errors.length, 1);
    assert.equal(
      errors[0].sourceName,
      "data/contracts/Eip712UnknownTest.t.sol"
    );
    assert.equal(errors[0].problem.kind, "TestSourceParseErrors");
  });

  // A solc version older than the oldest grammar Slang ships.
  const PRE_0_8_VERSION = "0.7.6";

  it("runs the suite with a warning when its source predates the oldest Solidity grammar", async function () {
    const artifact = loadContract(
      "./data/artifacts/default/Eip712UnknownTest.json"
    );
    // Collection requires solc 0.8, so this version leaves the suite
    // without EIP-712 types. Its test looks one up by name.
    artifact.id = { ...artifact.id, solcVersion: PRE_0_8_VERSION };

    const [, results] = await runAllSolidityTests(
      context,
      L1_CHAIN_TYPE,
      [artifact],
      [artifact.id],
      {
        disableTransactionGasCap: true,
        projectRoot: __dirname,
        hardfork: l1HardforkToString(l1HardforkLatest()),
        testSourcePaths: {
          "data/contracts/Eip712UnknownTest.t.sol": path.join(
            __dirname,
            "data/contracts/Eip712UnknownTest.t.sol"
          ),
        },
      }
    );

    assert.equal(results.length, 1);
    const suite = results[0];
    assert.equal(suite.warnings.length, 1);
    assert.include(suite.warnings[0], PRE_0_8_VERSION);
    assert.equal(suite.testResults.length, 1);
    assert.equal(suite.testResults[0].status, "Failure");
    assert.include(
      suite.testResults[0].reason,
      "no Solidity source was collected for this test suite"
    );
  });

  it("filters tests according to pattern", async function () {
    const artifacts = [
      loadContract("./data/artifacts/default/SetupConsistencyCheck.json"),
    ];
    // All artifacts are test suites.
    const testSuites = artifacts.map((artifact) => artifact.id);

    const [, results] = await runAllSolidityTests(
      context,
      L1_CHAIN_TYPE,
      artifacts,
      testSuites,
      {
        disableTransactionGasCap: true,
        projectRoot: __dirname,
        hardfork: l1HardforkToString(l1HardforkLatest()),
        testPattern: "Multiply",
      }
    );

    assert.equal(results.length, artifacts.length);

    for (const res of results) {
      if (res.id.name.includes("SetupConsistencyCheck")) {
        assert.equal(res.testResults.length, 1);
        assert.equal(res.testResults[0].name, "testMultiply()");
      } else {
        assert.fail("Unexpected test suite name: " + res.id.name);
      }
    }
  });

  it("excludes tests according to pattern", async function () {
    const artifacts = [
      loadContract("./data/artifacts/default/SetupConsistencyCheck.json"),
    ];
    // All artifacts are test suites.
    const testSuites = artifacts.map((artifact) => artifact.id);

    const [, results] = await runAllSolidityTests(
      context,
      L1_CHAIN_TYPE,
      artifacts,
      testSuites,
      {
        disableTransactionGasCap: true,
        projectRoot: __dirname,
        hardfork: l1HardforkToString(l1HardforkLatest()),
        excludeTestPattern: "Multiply",
      }
    );

    assert.equal(results.length, artifacts.length);

    for (const res of results) {
      if (res.id.name.includes("SetupConsistencyCheck")) {
        assert.equal(res.testResults.length, 1);
        assert.equal(res.testResults[0].name, "testAdd()");
      } else {
        assert.fail("Unexpected test suite name: " + res.id.name);
      }
    }
  });

  it("combines testPattern and excludeTestPattern", async function () {
    const artifacts = [
      loadContract("./data/artifacts/default/SetupConsistencyCheck.json"),
    ];
    // All artifacts are test suites.
    const testSuites = artifacts.map((artifact) => artifact.id);

    const [, results] = await runAllSolidityTests(
      context,
      L1_CHAIN_TYPE,
      artifacts,
      testSuites,
      {
        disableTransactionGasCap: true,
        projectRoot: __dirname,
        hardfork: l1HardforkToString(l1HardforkLatest()),
        // `testPattern` selects both `testAdd` and `testMultiply`, while
        // `excludeTestPattern` removes `testMultiply`, leaving only `testAdd`.
        testPattern: "test",
        excludeTestPattern: "Multiply",
      }
    );

    assert.equal(results.length, artifacts.length);

    for (const res of results) {
      if (res.id.name.includes("SetupConsistencyCheck")) {
        assert.equal(res.testResults.length, 1);
        assert.equal(res.testResults[0].name, "testAdd()");
      } else {
        assert.fail("Unexpected test suite name: " + res.id.name);
      }
    }
  });
});
