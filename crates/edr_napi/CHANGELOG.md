# @nomicfoundation/edr

## 0.27.3

### Patch Changes

- 5ffc965: Fixed `eth_feeHistory` in fork mode returning values of the wrong blocks, and one base fee too many, when the requested range includes the fork block or earlier blocks.
- 8fc1f83: Removed the built-in chain configuration of Lyra Chain (chain ID 957), which was dropped from the superchain registry.

## 0.27.2

### Patch Changes

- 5b3d549: Added support for Solidity 0.9 in the coverage library.

## 0.27.1

### Patch Changes

- 4743e20: Added the Amsterdam hardfork activation on Hoodi, so EDR infers it from the block timestamp when forking

## 0.27.0

### Minor Changes

- 36f32bc: BREAKING CHANGE: Removed the `eip712CanonicalTypes` field of `SolidityTestRunnerConfigArgs`. The `eip712HashType` and `eip712HashStruct` cheatcodes now resolve type names by parsing the running test contract's Solidity sources. They are no longer handed a pre-computed list of canonical type strings.

  To migrate:

  - drop `eip712CanonicalTypes`;
  - declare each struct you look up by name in the test contract's own source, or in a file it imports;
  - give every test suite an entry in `testSourcePaths`;
  - add `importMappings` entries for the non-relative import paths those sources use.

  Optionally, add `eip712ExcludeGlobs` entries for any file whose structs should not be collected.

  The consequences below are worth checking before you upgrade.

  Name resolution is now scoped per suite rather than run-wide. A lookup sees only the structs declared in the running suite's own source and its transitive imports. `eip712CanonicalTypes` was instead one list shared by every suite. A struct declared in an unrelated test file is no longer reachable. An entry never backed by a real Solidity struct has no replacement at all.

  `testSourcePaths` must now name the source of every test suite a run selects, with no exceptions. Every source backing a selected suite is parsed, and an entry no selected suite uses is never parsed as a root. A missing entry or an unreadable file rejects the run before any test executes. So does a source that does not parse, one whose import does not parse, or one compiled with a solc version older than 0.8. Two entries naming one file reject the run when the runner is built, on their own and before any source is read, because each file is parsed and collected from once, under one name. Nothing is left silently uncollected. Every such problem across every source is accumulated and reported together, so one run surfaces them all.

  Both features require solc 0.8 or newer, and there is no per-source exemption. Omitting the map, or passing an empty one, still disables collection entirely. That is now the only way to run test sources solc 0.8 cannot parse. The whole run then loses inline configuration and EIP-712 types.

  `importMappings` keys are matched exactly, not by prefix, and an import with no entry stays unresolved. Parsing then degrades to what it can still reach. A struct behind an unmapped import therefore resolves as an unknown type, rather than reporting the import as the cause.

  `eip712ExcludeGlobs` keeps the sources it matches out of EIP-712 collection. Each glob is matched against a source file's path relative to `projectRoot`, spelled with forward slashes, for example `contracts/vendor/**` or `node_modules/@uniswap/permit2/**`, written without a leading `./` or `/`. A `*` does not cross a `/`, while a `**` does, and a file outside the project root is matched by its absolute path instead.

  A struct declared in a matching file is not collected, even when the matching file is the running test's own source. A struct whose member resolves to a declaration in a matching file is rejected as well, even when a collected file declares a struct of the same name, and the lookup names the excluded file. That is how a project settles two reachable structs that share a name but declare different members, which is otherwise rejected as ambiguous. Exclusion affects EIP-712 collection alone: an excluded source still contributes its inline configuration, is still parsed, and a syntax error in it still rejects the run.

  There is no setting for the opposite direction, because every struct a test source reaches is collected, dependencies included. Nothing has to be listed to be found.

  Three new failure modes have no equivalent under the old configuration. EIP-712 cannot encode a mapping, a function, or a fixed-point number. A struct with such a member is unusable, as is any struct referencing it. Two same-named structs in a source's import graph may declare different members, which leaves the name ambiguous. The suite's own definition still wins a lookup by that name, but any struct _referencing_ it is rejected. A canonical type identifies its dependencies by bare name, so the wrong body could otherwise be encoded.

  Each test source is read and Slang-parsed once per run, serving both inline configuration and EIP-712 collection. The cost is proportional to the number of test suites a run selects and the size of their import closures. Only selected suites are parsed, but that narrowing happens against the `TestFilter`, which the JS API does not expose. A consumer that already decides which suites to pass in sees no reduction from it.

  BREAKING CHANGE: the structured error array on the thrown error is renamed from `inlineConfigErrors` to `testSourceErrors`. The source-level types it carries are renamed to match, because they now report problems that have nothing to do with inline configuration. A run using no directives at all can be rejected by one of them:

  - `InlineConfigError` changed to `TestSourceError`;
  - `InlineConfigSourceError` changed to `TestSourceFileError`;
  - `InlineConfigSourceProblem` changed to `TestSourceFileProblem`;
  - `InlineConfigSourceFileNotFound` changed to `TestSourceFileNotFound`;
  - `InlineConfigDirectiveLocation` changed to `TestSourceDirectiveLocation`.

  The directive-level types keep their `InlineConfig` names, because they do describe inline configuration.

  Problems that reject a run are reported through the structured `testSourceErrors` array on the thrown error, even when you use no inline configuration. The thrown error's `message` now begins `Could not collect from the test sources:` rather than `Found invalid inline configuration in test sources:`. The new wording covers problems that are not about directives. `TestSourcePathNotProvided` and `TestSourceParseErrors` are new, and `InlineConfigInvalidSolcVersion` is replaced by `TestSourceUnsupportedSolcVersion`, which carries the offending `version`. Narrowing on the old `kind` no longer compiles.

### Patch Changes

- a091d0d: Removed the built-in chain configurations of the OP Stack chains that were sunset and dropped from the superchain registry: Automata Mainnet, Lisk, Lisk Sepolia Testnet, Mint Mainnet, Polynomial, Redstone, Superseed and Xterio Chain (ETH).

## 0.26.0

### Minor Changes

- c45d58c: - Added parallel workers for fuzz tests, capped by the new `workers` fuzz option (defaults to the available threads). On fuzz-heavy suites this trades higher CPU time and peak memory for shorter wall time; lower `workers` to bound that cost. With more than one worker, the runs before a failure and the reported counterexample depend on scheduling; set `workers: 1` for full reproducibility. Inputs for a given `seed` differ from earlier versions.
  - Fixed `vm.random*` repeating the same sequence in every fuzz run under a fixed `seed`.
  - Changed fuzz tests to report the logs of the failing run without `showLogs`.
  - Changed fuzz inputs rejected by `vm.assume` to no longer count as runs.
  - Changed fuzz failure persistence to one JSON counterexample per test at `<failurePersistDir>/failures/<contract>/<test>` (`<test>-<selector>` for overloaded functions), replayed first on the next run. A leftover `proptest` seed file at `<failurePersistDir>/failures` is removed when the test run starts; the run fails if it cannot be removed, or if another file is at that path.
  - BREAKING CHANGE: Removed the `failurePersistFile` fuzz option; the failure directory under `failurePersistDir` is always named `failures`, as in Foundry. A value passed anyway is ignored, and failures persisted under a custom name are not replayed.
  - BREAKING CHANGE: `maxTestRejects = 0` now disables the `vm.assume` reject limit instead of failing on the first rejected input, and requires a fuzz `timeout`.

### Patch Changes

- ee0dece: Fixed `eth_estimateGas` over-estimating at historical blocks on forked chains whose hardfork differs from the configured one.
- 362539b: Fixed blocks mined on top of a fork using default blob and base fee parameters instead of the forked chain's when the configured `chainId` differs from the remote chain's.
- 261307b: Added support for instrumentation of Solidity 0.8.36, 0.8.37 and 0.8.38

## 0.25.1

### Patch Changes

- fc977dd: Improved the performance of `Provider` by reducing the memory used to record the call traces of executed transactions and calls.
- e37042b: - Added the EIP-8037 gas dimensions to `debug_traceTransaction` and `debug_traceCall` responses from the Amsterdam hardfork: the default tracer's top-level frame and the `callTracer`'s root call frame gain `executionGasUsed`, `stateGasUsed` and `gasRefund`, and each `structLogs` entry gains `stateGasReservoir`, plus a signed `stateGasCost` on the steps that charge or refill state gas.
  - Added the `stateGasTracer`, which reports a transaction's gas in both dimensions on every hardfork, with zero state gas before Amsterdam.
- 923142f: Changed the experimental EIP-2780 support: from the Amsterdam hardfork, contract-creation transactions no longer pay a value charge.
- 21098dc: Added experimental EIP-8038 support: from the Amsterdam hardfork, state-access operations are repriced.
- b660a08: Added the `isIsolateMode()` cheatcode, which returns whether the running Solidity test is executed in isolation mode.
- 22e052e: Fixed Solidity tests switching to the default hardfork after `vm.createSelectFork`, `vm.selectFork` or `vm.rollFork`, instead of keeping the configured hardfork or inline `evm_version`.
- cfa3dea: Fixed missing EIP-8037 state gas for repeated contract deployments in Amsterdam Solidity tests.
- d6698e2: - Added the `rollSlot(uint64)` and `getSlotNumber()` cheatcodes, which set and read `block.slotnum` (EIP-7843) without changing the block number or timestamp. Both revert on EVM versions before Amsterdam.
  - Fixed `block.slotnum` returning 0 in forked Solidity tests instead of the forked block's slot number.

## 0.25.0

### Minor Changes

- e676f90:
  - Fixed EIP-8037 state gas accounting not being enabled in Solidity tests running on the Amsterdam hardfork, including isolated calls and creates, so `Vm.Gas.gasStateUsed` is now reported. `Vm.Gas.gasTotalUsed` excludes state gas that spilled past the reservoir.
  - Fixed isolated Solidity test calls and creates paying a flat 21000 intrinsic gas instead of the transaction's real intrinsic gas, which ignored calldata, access lists, authorizations and init code on every hardfork.
  - Changed `Vm.Gas.gasTotalUsed` for isolated frames to report the transaction's regular gas before refunds, with `gasRefunded` reported separately.
  - Changed `snapshotGasLastCall`, `snapshotGasLastFrame` and `startSnapshotGas`/`stopSnapshotGas` to report the receipt gas of an isolated frame's transaction, so the value no longer depends on the gas forwarded to the call or on refunds.
  - Fixed isolated frames whose intrinsic gas or calldata floor exceeded the forwarded gas reporting zero gas and returning the forwarded gas to the caller. They now consume their whole budget.
  - Fixed isolated calls reverting when the gas forwarded to them is below their calldata's EIP-7623 floor, while the same call succeeds without isolation.
  - Fixed consecutive `startSnapshotGas` regions in one function including the previous region's cheatcode overhead in their value.
  - Changed isolated frames to no longer be validated against the transaction gas cap and the block gas limit, which the enclosing test transaction already satisfied.
- 034998c: Added `Response::traces` method with a raw trace format compatible with EthereumJS' VM. A failed create reports no `contractAddress`, unlike EthereumJS.
- a05a1c2: Changed `defaultTransactionGasLimit` in the provider config to be optional.

  When it is omitted, a request without `gas` uses the bound of its block. That bound is `2^32 - 1` from Amsterdam (EIP-8037), `2^24` from Osaka (EIP-7825), and the block gas limit before. The block gas limit caps each of these. Before Amsterdam, a configured `transactionGasCap` replaces the hardfork's bound.

  When the derived value is the block gas limit, a transaction without `gas` reserves the whole block. With manual or interval mining, a block then fits fewer such transactions. Their senders also need a larger upfront balance.

- a05a1c2: Changed provider creation to fail when `defaultTransactionGasLimit` exceeds the transaction gas bound of the configured hardfork and transaction gas cap. Before, every request without `gas` failed instead. A configured value is used as is. A request at a block whose bound is lower fails like a request with an explicit `gas` above that bound.

### Patch Changes

- 8b6dff5: Fixed cheatcodes added in forge-std v1.17.0 being reported by their raw selector instead of their name when they are not yet supported
- 9a0dbc0: Removed the Amsterdam hardfork activation on Hoodi, because the upgrade was postponed without a new date
- c16de2d: Fixed a crash on macOS when the native addon is loaded from two different paths in one process.
- a05a1c2: Fixed calls and gas estimates at remote blocks of a forked blockchain being checked against the provider's transaction gas cap. Remote blocks are the fork block and the blocks before it. Those requests now use the cap of the remote chain's hardfork at that block. For example, an Osaka provider no longer rejects an explicit `gas` above `2^24` at a pre-Osaka remote block. A Prague provider now enforces that cap at an Osaka remote block. Replays by `debug_traceCall` and `debug_traceTransaction` at remote blocks also use the gas cap of their block.

## 0.24.0

### Minor Changes

- 1da28b2: Added Solidity stack traces for build infos with `compilerType: "slang"`. The compiler output must include the per-source `debugSymbols` output selection; without it, the build info contributes no contracts to stack traces and a warning is logged.

### Patch Changes

- 5ce1648: Added the Amsterdam hardfork activation on Hoodi, so EDR infers it from the block timestamp when forking
- 87bb637: Added experimental EIP-7954 support: from the Amsterdam hardfork, deployment transactions may carry up to 128 KiB of init code and deploy up to 64 KiB of contract code.
- a83d0a1: Fixed `GASLIMIT` returning `1_000_000` while a block is mined with the block gas limit disabled. It now returns the parent block's gas limit, which the mined block's header already carried.
- bc64432: Fixed simulated OP networks not charging the L1 data fee: the `L1Block` predeploy's genesis storage now sets `baseFeeScalar` and `blobBaseFeeScalar`, so transactions pay the fee and receipts report it.

## 0.23.0

### Minor Changes

- c50b85f: Added the `lastFrameGas` and `snapshotGasLastFrame` cheatcodes, which also record CREATE and CREATE2 frames, and deprecated `lastCallGas` and `snapshotGasLastCall` in their favour. The `Vm.Gas` struct gained a sixth field, `int64 gasStateUsed`; the field is always zero for now, as EIP-8037 state gas is not supported yet.
- 994eba4: Fixed Solidity stack traces after a precompile call. A call that follows a precompile call in the same function is now attributed to the right line. A failing precompile call now produces a `PRECOMPILE_ERROR` entry instead of an unrecognized-contract error. JSON-RPC call traces therefore include calls to precompiles, as Solidity test call traces already did.

### Patch Changes

- 4906ddf: Fixed the default gas limit of Solidity test transactions being lowered to the EIP-7825 cap from the Amsterdam hardfork, where the cap bounds execution gas only.
- e577740: Added support for EIP-8246 to the Amsterdam hardfork: a contract that self-destructs in the transaction that created it keeps its balance instead of burning it.
- d1666ba: Fixed Solidity stack-trace construction to recognise `console.log` calls by the Hardhat console address.
- 40ebe1b: Fixed the transaction `Value` shown in the node logs dropping the leading zeros of the fractional part (e.g. 0.01 ETH was logged as `0.1 ETH`), and whole amounts being logged with a trailing dot (e.g. `1. ETH`).
- 2b0fc35: Added experimental EIP-2780 support: from the Amsterdam hardfork, intrinsic transaction gas is priced per resource instead of a flat 21,000

## 0.22.2

### Patch Changes

- 2a14608: Added the Amsterdam hardfork activation on Sepolia, so EDR infers it from the block timestamp when forking
- 7493ae1: Removed the built-in chain configuration of the Holesky testnet (chain ID 17000), which was shut down in 2025: EDR no longer ships its hardfork activation history and blob parameter schedule, nor a default RPC URL for the `holesky` chain alias in Solidity tests.

## 0.22.1

### Patch Changes

- 7f3fbca: Added the EIP-7997 deterministic `CREATE2` factory to the genesis state from the Amsterdam hardfork onward.
- 1a84229: Added experimental EIP-8037 support: from the Amsterdam hardfork, blocks meter execution gas and state gas separately, `gasUsed` reports the larger of the two, transactions are admitted per dimension, the EIP-7825 gas cap (including a configured `transactionGasCap`) applies to execution gas only, and `tx.gas` is capped at 2^32 − 1. Transaction receipts are unchanged.
- 161434a: Changed the error messages of the `eip712HashType` and `eip712HashStruct` cheatcodes to describe the failure in user terms. The unknown-type error now suggests passing the full type definition or configuring the type in the test runner.
- 169493d: Fixed the EIP-4788 beacon roots and EIP-2935 history storage genesis accounts to have nonce `1`, matching their on-chain deployments, which changes the genesis block hash of local Cancun+ networks.

## 0.22.0

### Minor Changes

- 451b5d1: Added profile support to Solidity test inline configuration. `SolidityTestRunnerConfigArgs` now accepts `testProfile` and `declaredTestProfiles`. Unprefixed directives apply to every profile, while profile-prefixed directives apply only when that profile is selected and override unprefixed directives with the same key. Undeclared profile prefixes are rejected.

  BREAKING CHANGE: Renamed the `InlineConfigUnsupportedProfile` inline config problem to `InlineConfigUndeclaredProfile`. The replacement also includes the declared profile names in `declaredProfiles`.

### Patch Changes

- 3b35410: Fixed fork requests to loopback URLs (`localhost`, `*.localhost`, `127.0.0.0/8`, `0.0.0.0`, `::1`) being sent through `HTTP_PROXY`/`HTTPS_PROXY`.

## 0.21.0

### Minor Changes

- c08c761: Raised the minimum supported version of glibc for the prebuilt Linux gnu binaries (`@nomicfoundation/edr-linux-x64-gnu`, `@nomicfoundation/edr-linux-arm64-gnu`) from 2.30 to 2.34.
- e4ca492: Added support for the `vm.broadcastRawTransaction(bytes)` cheatcode in Solidity tests. The RLP-encoded signed transaction is decoded and executed against the current EVM state from the address recovered from its signature, matching Foundry's behavior in a test context. This makes it possible to replay pre-signed transactions such as deterministic-deployment bootstraps (Nick's method), which cannot be reproduced with `vm.prank`.
- 8fda95e:
  - Added `L1Hardfork` enum, with all post-Byzantium L1 hardforks. Discriminants of the variants match those of `SpecId`.
  - Fixed an issue for forked blockchains where a block that precedes its oldest supported hardfork was silently accepted. Now it fails with an error naming the oldest supported hardfork.
  - BREAKING CHANGE: Removed `SpecId`. Instead, use `L1Hardfork`. Using any of the pre-Byzantium hardforks (`Frontier`, `FrontierThawing`, `Homestead`, `DaoFork`, `Tangerine` and `SpuriousDragon`) previously resulted in a runtime error. Now, they are no longer representable.
- eab0190: Added a synchronous, native secp256k1 public key derivation: `secp256k1PublicKeyFromSecretKey`.
- 8fda95e:
  - Changed the hardfork name strings to match Hardhat's definitions: names are now camelCase (e.g. `"byzantium"`, `"muirGlacier"`, `"bedrock"`). `l1HardforkToString`/`opHardforkToString` return the new names, and `l1HardforkFromString`/`opHardforkFromString` and provider configs accept only them — passing an old-style name (e.g. `"Byzantium"`) fails.
  - BREAKING CHANGE: Removed hardfork name string constants (`BYZANTIUM`, …, `AMSTERDAM` and `BEDROCK`, …, `ISTHMUS`). Instead, obtain them using `l1HardforkToString` (e.g. replace `OSAKA` with `l1HardforkToString(L1Hardfork.Osaka)`).

### Patch Changes

- d8579ed: Fixed the missing stack trace for an invariant test whose `afterInvariant()` reverts. The replay used to look for the revert reason in the passing `invariant()` call, so the runner discarded the failure's stack trace as unreproducible.
- fc66e0d: Improved the performance of the `vm.addr`, `vm.sign` and `vm.signCompact` cheatcodes by caching the private key to address derivation per test suite.

## 0.20.0

### Minor Changes

- e1974f4: Added an optional `blockTimestamp` field to logs, as specified by [ethereum/execution-apis#639](https://github.com/ethereum/execution-apis/pull/639). Logs returned by `eth_getLogs`, `eth_getFilterLogs`, `eth_getFilterChanges`, `eth_subscribe("logs")` and in transaction receipts now carry the timestamp of the block the log is in, as a hex QUANTITY.

  Matching the spec, the field is populated for locally mined blocks. When forking, it is passed through from the remote node, which every major client now serves; a log from a node that predates the spec change keeps the field absent rather than defaulting it, so a missing timestamp stays distinguishable from a real one.

- 9637a17: Added a synchronous, native Keccak-256 implementation: `keccak256`.
- e1974f4: Added a version subdirectory to the RPC response cache on disk, to invalidate outdated cache types. Cache entries now live under `rpc_cache/v2`, so everything else in `rpc_cache` is ignored and can be deleted.
- 883a780: Added support for contract-level inline configurations in Solidity tests.

  As part of this, the `function` field of `InlineConfigDirectiveError` and `InlineConfigDirectiveLocation` changed from `string` to `string | undefined`: it is absent when the directive is contract-level rather than function-level.

- def04e7:
  - Fixed interval mining accepting a `[min, max]` range that it could not honour. A range with `min > max` crashed the provider on its first interval-mined block, and `[0, 0]` starved the provider of incoming requests. A range must now satisfy `1 <= min <= max`, and is rejected when the provider is created, when `evm_setIntervalMining` is called (JSON-RPC error `-32602`), and when a recorded scenario is loaded. Both bounds remain inclusive.

    BREAKING CHANGE: `[0, 0]` and `[0, N]` interval ranges are no longer accepted. Neither previously worked as configured, but a configuration that is forwarded today will now fail when the provider is created. A scalar `0` still disables interval mining; a zero minimum inside a range must be normalised by the caller.

  - Fixed `evm_setIntervalMining` not restarting the interval timer when called with the interval that was already configured. A range draws a new interval before each block, so an unchanged configuration does not imply an unchanged schedule.

### Patch Changes

- ba201a9: Fixed calls through proxy contracts being reported as `<unrecognized-selector>` in logged transactions and calls. When a function selector is not found in the called contract's ABI, it is now resolved against the ABI of the implementation behind the proxy, and the call is labeled with the full delegation chain, e.g. `Proxy>Implementation#setValue`. This works for any proxy that forwards the selector via `DELEGATECALL`.
- 7fff2bd: Moved JSON-RPC request handling onto a dedicated provider thread, reducing the JS scenario benchmark by ~27%
- 089eaf1: Fixed build-info parsing rejecting compiler input whose `optimizer.runs` exceeds 32 bits. Projects using vanity runs values such as `444444444444` (aave-v4's historical setting) failed the whole build-info parse — disabling stack traces — even though solc accepts the value; the field is now read as 64-bit, matching solc and foundry-compilers.
- 0684fdf: Fixed provider threads accumulating until the process ran out of them. Each provider owns a dedicated OS thread, which V8 could not see, so an unreachable provider was never collected and its thread never joined. On macOS, whose per-process thread limit is far below Linux's, a suite creating hundreds of providers exhausted it.

  `createProvider` now rejects when the OS refuses a thread, instead of panicking and leaving its promise pending forever.

## 0.19.0

### Minor Changes

- df14790: Removed the built-in chain configurations for Base Mainnet and Base Sepolia, as well as for the other chains dropped from the superchain registry (Arena-Z, Swell, Creator Chain testnet, Ethernity Sepolia).

### Patch Changes

- 475519d: - Added support for compilation artifacts with `slang-solx` compiler type string.
  - BREAKING CHANGE: Removed support for compilation artifacts with `slangSolx` compiler type string. Instead, use the `slang-solx` compiler type string.

## 0.18.0

### Minor Changes

- d5f8a73: Added native inline configuration parsing in Solidity tests. Ill-formed inline configuration rejects the whole run up front, reporting one problem per affected test function; the rejected `runSolidityTests` promise carries the structured, located problems as the `inlineConfigErrors` array on the thrown error.

  Removed inline config associated types from NAPI: `TestFunctionOverride`, `TestFunctionIdentifier`, `TestFunctionConfigOverride`, `FuzzConfigOverride`, `InvariantConfigOverride`, and `TimeoutConfig`. Removed the `testFunctionOverrides` field of `SolidityTestRunnerConfigArgs`.

## 0.17.0

### Minor Changes

- 1d9452c: Added the `os`, `cpu` and `libc` fields to the platform-specific `@nomicfoundation/edr-*` packages, so package managers install only the build matching the host. Without them, the `optionalDependencies` introduced in 0.16.0 still resolved to every platform.

## 0.16.0

### Minor Changes

- 4613af6: Changed the platform-specific `@nomicfoundation/edr-*` packages from `dependencies` to `optionalDependencies`, so installs only download the build for the current platform instead of all of them. Note: npm < 11.3.0 may skip the platform package when reusing a lockfile created on a different platform (npm/cli#4828); if affected, upgrade with `npm install -g npm@11`.
- 60c6e29: - Added support for compilation artifacts with `slangSolx` compiler type string.
  - BREAKING CHANGE: Removed support for compilation arifacts with `solx` compiler type string. Instead, use the `slangSolx` compiler type string.

### Patch Changes

- ca75f51: Fixed missing Solidity test stack trace when `setUp()` fails and stack traces are collected with `CollectStackTraces::Always`.

## 0.15.0

### Minor Changes

- ae83f8f: Added support for Solidity stack traces from solx-compiled artifacts.

### Patch Changes

- b5e9399: Fixed empty Solidity test stack trace on failure when running with `CollectStackTraces::Always`.
- 4822804: Fixed missing Solidity test stack trace when an invariant is already broken at the campaign's initial check and stack traces are collected with `CollectStackTraces::Always`.
- 48af36f: Added experimental EIP-7843 support: blocks on Amsterdam+ now include the `slotNumber` header field, and the `SLOTNUM` (`0x4b`) opcode returns it. EDR has no consensus layer, so the value is simulated: increments by one per mined block, starting at 0 on local blockchains.
- 440e770: Fixed solx stack traces misreporting returndata-size mismatches and calls to codeless accounts as generic reverts at the call site, dropping the called function's frame from cross-contract modifier reverts, and — under non-default optimizer modes — reporting modifier reverts at the function declaration line or collapsing bare modifier reverts to `OtherExecutionError` at the contract declaration.
- 1822e8b: Fixed missing recursion frames in solx stack traces for external self-recursive calls.

## 0.14.2

### Patch Changes

- 51990cc: Added experimental EIP-7928 support: blocks on Amsterdam+ now include the `blockAccessListHash` header field. The value is simulated, not the real `keccak256(rlp(blockAccessList))`. Within a single blockchain it is unique per block, and a block with no state changes uses the empty-list hash `keccak256(rlp([]))` as the EIP specifies; it is not, however, guaranteed to be consistent across provider configurations (e.g. a different hardfork).
- 57a286f: Added experimental EIP-7778 support: from the Amsterdam hardfork, a block's `gasUsed` excludes gas refunds. Transaction receipts are unchanged.

## 0.14.1

### Patch Changes

- d35fa0e: Fixed JSON-RPC provider call traces omitting event logs

## 0.14.0

### Minor Changes

- cfff1da: Raised the minimum supported Node.js version to 22. Node.js 20 has reached end-of-life and is no longer supported; the package now targets Node.js 22, 24, and 26.
- 99e2d33: - Changed the `reason`, `counterexample`, and `valueSnapshotGroups` fields on `TestResult` to class getters returning `T | undefined`.
  - Changed `SuiteResult` from a class to a plain object; field shapes are unchanged.
  - Changed the `result` field on `SubscriptionEvent` from `any` to `unknown`.
  - Fixed exceptions thrown by the `decodeConsoleLogInputsCallback` and `printLineCallback` logger callbacks from being swallowed or crashing the process. They now surface as JSON-RPC internal-error responses carrying the JS error message.

### Patch Changes

- 5ad2418: Added experimental support for the Amsterdam hardfork, starting with EIP-7708 (ETH transfers emit logs). It is opt-in and not yet stable, so support is incomplete and its behavior may still change.

## 0.13.0

### Minor Changes

- 6ca30cd: Added a new `excludeTestPattern` option to the Solidity test runner config for negative test name filtering

### Patch Changes

- b59337e: Fixed stack traces for unsupported cheatcode errors not being identified when compiled with `viaIR`.

## 0.12.1

### Patch Changes

- b02d57f: Added the optional `gasEstimationMode` provider configuration that controls the success criteria of `eth_estimateGas`: the default `TopLevelSuccess` preserves the previous behavior, while `NoInternalOutOfGas` returns estimations that also avoid internal calls running out of gas, erroring when no such estimation exists.
- 6b146a5: Fixed `eth_estimateGas` erroring on Osaka+ when the binary search probed gas values above the EIP-7825 per-transaction cap
- e43de3e: Added the `logs` field on `RevertResult` and `HaltResult` so logs emitted before a revert or halt are propagated through NAPI
- e43de3e: Added `daFootPrintGasScalar` field to RPC receipts for OP stack (post-Jovian)

## 0.12.0

### Minor Changes

- 3974769: Added `callTraces()` to `Response` object, inclusion of which is configurable through the `includeCallTraces` option on the `ObservabilityConfig`
- 7bf3576: Added the ability to specify the hardfork when running Solidity tests. Added support for the Osaka hardfork in Solidity tests.
- e4920d5: Added support for the `eth_getProof` JSON-RPC method. Support is currently limited to the local blockchain.
- 321af18: Added support for the `eth_getProof` JSON-RPC method on forked blockchains. Currently, only remote blocks are supported; requests for locally mined blocks will return an error.
- 8e32c14: - Added `LocalConfig` to specify configuration for locally mined blockchains.
  - Added `MiningConfig.blockGasLimit` to optionally specify a block gas limit. When omitted, block gas limit enforcement is disabled.
  - Added `ProviderConfig.defaultTransactionGasLimit` to specify a default transaction gas limit to use for RPC call and transaction requests when a `gas` value is not specified.
  - Added `ProviderConfig.network` to specify whether a fork or locally mined blockchain is used.
  - Changed type of `ProviderConfig.transactionGasCap` to also accept `false`. This allows disabling of the transaction gas cap.
  - BREAKING CHANGE: Removed `ProviderConfig.blockGasLimit`. Instead:
    - Use `MiningConfig.blockGasLimit` to set the block gas limit used for mining blocks.
    - Use `ProviderConfig.defaultTransactionGasLimit` to set the default transaction gas limit used for RPC call and transaction requests when a `gas` value is not specified.
    - Use `LocalConfig.genesisBlockGasLimit` to set the block gas limit of the genesis block for locally mined blockchains.
  - BREAKING CHANGE: Removed `ProviderConfig.fork`. Instead, use `ProviderConfig.network` with a `ForkConfig` object.
  - BREAKING CHANGE: Removed `ProviderConfig.initialBlobGas`. Instead, use `LocalConfig.genesisBlobGas` to set the initial blob gas for locally mined blockchains.
  - BREAKING CHANGE: Removed `ProviderConfig.initialDate`. Instead, use `LocalConfig.genesisDate` to set the initial date for locally mined blockchains.
  - Added `SolidityTestRunnerConfigArgs.transactionGasCap` (defaults to the hardfork default).
  - BREAKING CHANGE: Renamed `SolidityTestRunnerConfigArgs.enableTxGasLimitCap` to `SolidityTestRunnerConfigArgs.disableTransactionGasCap` (still defaults to `false`, but the meaning is inverted; i.e. the transaction gas cap is enabled by default).

- 6ea800c: Removed deprecated JSON-RPC methods: `eth_mining`, `net_listening`, `net_peerCount`, `hardhat_addCompilationResult`, `hardhat_intervalMine`, and `hardhat_reset`.
- 829f920: - Added support for EIP-712 cheatcodes `eip712HashType`, `eip712HashStruct`, `eip712HashTypedData`.
  - Added new `eip712CanonicalTypes` solidity runner config option for name-based type resolution.
- d0a3a41: Added the ability to collect gas reports for mining blocks and `eth_call`
- 44e779c: Added function-level configuration overrides for Solidity tests
- 20b4311: - Added the `ContractDecoder` type
  - Added a function `Provider.contractDecoder` to retrieve the provider's `ContractDecoder` instance
  - Changed `EdrContext.createProvider` to receive a `ContractDecoder` instance instead of a `TracingConfigWithBuffers`
    - The `ContractDecoder` can be constructed from a `TracingConfigWithBuffers` using the static method `ContractDecoder.withContracts`
  - Changed `Provider.addCompilationResult` to no longer return a `boolean`. Failures are now signaled by throwing an exception.
- a5cc346: Added cheatcode error stack trace entry. This fixes stack traces for errors from expect revert cheatcodes and improves stack traces for other cheatcode errors.
- 8396d70: Changed the ChainConfig to include a chain name and allow timestamp-based hardfork activations
- dcf09de: Added full support for OP stack Isthmus hardfork
- b505164: Added structured errors for unsupported Solidity test cheatcodes
- 097b8c3: Changed ProviderConfig members to decouple from Hardhat 2 concepts
- edc20dc: Added code coverage to the provider. It can be configured through the ProviderConfig
- 5e209a1: Added support for asynchronous callbacks for collected code coverage
- ef49c8a: Removed runSolidityTests method and introduced EdrContext::registerSolidityTestRunnerFactory and EdrContext::runSolidityTests functions as multi-chain alternative
- c54a499: make all parameters of `eth_feeHistory` rpc call & provider method call required
- 9b4685d: - Added a `getCoverageLibrary()` helper at the `@nomicfoundation/edr/coverage` subpath that returns the library's source and expected filename.
  - Bundled the Solidity coverage library with EDR.
  - Changed `addStatementCoverageInstrumentation` to no longer accept a library path argument.
- 88a23dc: Fix prepublish step so we again publish the arch/os specific packages.
- 097b8c3: Removed unused type definitions from API
- 6f0f557: Added instrumenting of source code for statement code coverage measurement
- 28b7b04: Added proxy information to gas reports
- f4bdc36: Removed `getLatestSupportedSolcVersion` API

  BREAKING CHANGE: A new API `latestSupportedSolidityVersion` was previously introduced to replace the deprecated `getLatestSupportedSolcVersion`. The old API has now been removed. Users should update their code to use `latestSupportedSolidityVersion` instead.

- 3974769: Removed `traces()` API from the `Response` object
- 7c2886a: Added `Broadcast` and `RecurrentBroadcast` variants to the `CallerMode` enum. These variants are unsupported by EDR cheatcodes implementation but are needed to ensure ABI compatibility with forge-std.
- ffd2deb: Added value snapshots to Solidity test runner using gas & value cheatcodes
- ae38942: Added the ability to request execution traces for Solidity tests for either all tests or just failing tests
- 6640dda: Changed the file system permission config interface for Solidity tests, to mitigate EVM sandbox escape through cheatcodes.
- 289de8a: Changed the instrumentation API to require a coverage library path
- c21ec83: Replaced `Buffer` with `Uint8Array` in Solidity tests interface
- b5a7b75: Added an API that reports the latest supported Solidity version for source instrumentation
- 306a95e: Added an `ObservabilityConfig` to `SolidityTestRunnerConfigArgs` to allow code coverage measurement
- 1e755a3: Backported features and fixes from Foundry 1.3
- bde1b86: Fixed coverage instrumentation calls clearing the EVM's returndata buffer, breaking RETURNDATASIZE and RETURNDATACOPY opcodes in instrumented contracts.
- 07cad35: Added `isolate` and `evm_version` options to Solidity test function-level config overrides
- 7b5995f: New `ProviderConfig.baseFeeConfig` field available for configuring different values of eip-1559 `maxChangeDenominator` and `elasticityMultiplier` field.
- eb928c6: Fixed panic on stack trace generation for receive function with modifier that calls another method. https://github.com/NomicFoundation/edr/issues/894
- 9b8a931: Added runtime bytecode size information to contract deployment gas reports
- 097b8c3: Moved (and renamed) fork-specific configuration options from `ProviderConfig` to `ForkConfig`
- 097b8c3: Replaced all occurences of Buffer with Uint8Array or ArrayBuffer
- f4bdc36: Added support to the `debug_traceCall` & `debug_traceTransaction` JSON-RPC methods for different tracers (`4byteTracer`, `callTracer`, `flatCallTracer`, `prestateTracer`, `noopTracer`, and `muxTracer`).

  Our API is now aligned with Geth's tracing capabilities.

  BREAKING CHANGE: Memory capture used to be enabled by default on geth, but has since been flipped <https://github.com/ethereum/go-ethereum/pull/23558> and is now disabled by default. We have followed suit and disabled it by default as well. If you were relying on memory capture, you will need to explicitly enable it by setting the `enableMemory` option to `true` in your tracer configuration.

- d0a3a41: Added the ability to collect gas reports for Solidity tests
- 585fe0b: Changed test and test suite execution time from milliseconds to nanoseconds. Correspondingly, the `durationMs` property of `TestResult` and `SuiteResult` was renamed to `durationNs`.

### Patch Changes

- 6747f45: Fixed default gas limit of Solidity test runner when a custom transaction gas cap (EIP-7825) or block gas limit is specified
- bf9b55b: Improved parallelism in test suite execution for better error reporting and improved performance
- f606fc6: Fixed instrumentation for control flow statements
- 34e1ab4: Updated base mainnet eip1559 parameters after SystemConfig update on 2025-12-18
- 5d2d2db: Fixed OP stack Jovian base fee calculation to use `max(gasUsed, blobGasUsed)`
- ba6bfa0: Added support for Solidity v0.8.30
- a2d99ba: Fixed panic due to invalid GasPriceOracle bytecode for Isthmus OP hardfork
- 2c418b7: Added Osaka blob parameters for usage in eth_call, eth_sendTransaction, etc.
- 23e8ad8: Added docs for `runSolidityTests` arguments.
- 0e0619e: Added support for function-level gas-tracking in Solidity tests.
- f1cdbe2: Turned potential panics into JS errors to help with error reporting to Sentry.
- bcb772e: Print more detailed error descriptions for EVM, invariant fuzz, and cheatcode errors
- c498e40: Removed the EOF variants from `SuccessReason` and `ExceptionalHalt`: `EofReturnContract`, `EofAuxDataOverflow`, `EofAuxDataTooSmall`, `SubRoutineStackOverflow` and `InvalidEXTCALLTarget`.
- 0047135: Update list of unsupported cheatcodes with cheatcodes up to Foundry 1.3.6
- 33337ea: Added latest EIP-1559 base fee params to Base Mainnet chain config
- 8794449: Added validity check for the block RLP size cap
- e116ca0: Added support for instrumentation of Solidity 0.8.34
- 5e3968d: Changed latest OP stack hardfork to Isthmus
- a6864ff: Added support for local pre-deploys for Solidity tests.
- 1b6d123: Fixed a bug causing async functions to throw errors at the callsite
- 7f15dce: Added support for tracking multiple contract deployments in a gas report
- af5dc7f: Fixed a bug when using a test filter where the `setUp` function would be run for empty test suites
- ab4e20d: Added hardfork activations for Prague
- f42c07a: Removed validation checks for names provided in gas snapshot cheatcodes
- d4806e6: Added a `collectStackTraces` option to `SolidityTestRunnerConfigArgs`, specifying what strategy to use for collecting stack traces
- 3f822d8: Fixed panic when using the `pauseGasMetering` cheatcode
- ccab079: Fixed wrong stack trace for expectEmit cheatcode
- 74b1f05: Made the `contract` field in `CallTrace` optional, and added a separate `address` field that is always present. (Breaking change)
- 3f85d7d: Fixed `gasPriceOracle` predeploy for local blockchains when using Isthmus hardfork
- 25b2b2d: Added unsupported cheatcode errors for unsupported cheatcodes up to and including Foundry 1.5.0
- 3910948: Deprecated `deleteSnapshot`, `deleteSnapshots`, `revertTo`, `revertToAndDelete`, and `snapshot` cheatcodes in favor of `deleteStateSnapshot`, `deleteStateSnapshots`, `revertToState`, `revertToStateAndDelete`, and `snapshotState`
- abf7434: Fixed unexpected test failure when running in isolate/gas stats mode
- c033ed3: Added support for commas and non-consecutive dots in names provided in gas snapshot cheatcodes
- 12f70f3: Fixed error handling for mismatched names in gas snapshot cheatcodes
- 7cc0868: Added support for instrumenting Solidity 0.8.31 source code
- f67363e: Added latest dynamic base fee parameters to Base Mainnet chain config
- 2272bc0: Fixed `excess_blob_gas` calculation after Osaka
- 007800e: Fixed custom precompiles not being applied in `eth_sendTransaction`. This enables RIP-7212 support in transactions.
- 93a1484: Added Osaka hardfork activations so EDR can accurately infer the hardfork from the block timestamp
- 5e3968d: Changed latest L1 hardfork to Osaka
- b5ad15c: Added support for instrumentation of Solidity `0.8.32` and `0.8.33`
- 650fd0b: Fixed coverage instrumentation interfering with the single-call `vm.prank` cheatcode
- c52f1f6: Added basic support for Jovian hardfork (OP stack)
- 2ec6415: Added hardfork activations for Base Mainnet and Base Sepolia.
- adbba3d: Fixed mining of local blocks for OP
- 56f6c34: Fixed process deadlock/hang when dropping a provider with interval mining and logging enabled.
- c63ea3e: Added new `expectRevert` and `expectPartialRevert` cheatcodes.
- 5e209a1: Fixed bug preventing reporting of collected code coverage
- 16ba197: Added an option to `ProviderConfig` to set the transaction gas cap of the mem pool (EIP-7825)
- 5e3968d: Fixed default transaction gas limit for post-Osaka hardforks in OP stack and generic chains
- 8c1f798: Fixed gas calculation for EIP-7702 refunds
- 4bad80f: Fixed the `withdrawalsRoot` field in mined post-Isthmus block headers of local blockchains
- d903f35: Turned panics during stack trace generation due to invalid assumptions into errors.
- b355c15: Fixed panic when executing eth_call transaction with Isthmus OP hardfork
- 5c93934: Added support for instrumentation of Solidity 0.8.35
- 462ade3: Added `showLogs` field to global fuzz test configuration
- 196af17: Add `allowInternalExpectRevert` config option to customize the behavior of the `expectRevert` cheatcode
- d9b5dd8: Fixed error reporting when calling `stopSnapshotGas` without an active snapshot
- 538e9b0: Added validation checks for names provided in gas snapshot cheatcodes
- d483274: Fixed detection of function signature for calls to proxies.

  Previously, a call to a proxy contract was attributed to the proxy instead of the implementation. Now, it is correctly attributed to the implementation, allowing detection of the correct function signature.

- aff229f: Added support for Osaka hardfork
- 381643b: Removed reference to cli flag from ffi cheatcode error message.
- a88df6d: Removed unused `solidity-tests` export path and related files.
- faef065: Added support for EIP-7892 (Blob Parameter Only hardforks)

## 0.12.0-next.34

### Patch Changes

- 6747f45: Fixed default gas limit of Solidity test runner when a custom transaction gas cap (EIP-7825) or block gas limit is specified
- bcb772e: Print more detailed error descriptions for EVM, invariant fuzz, and cheatcode errors
- 56f6c34: Fixed process deadlock/hang when dropping a provider with interval mining and logging enabled.

## 0.12.0-next.33

### Minor Changes

- 8e32c14: - Added `LocalConfig` to specify configuration for locally mined blockchains.
  - Added `MiningConfig.blockGasLimit` to optionally specify a block gas limit. When omitted, block gas limit enforcement is disabled.
  - Added `ProviderConfig.defaultTransactionGasLimit` to specify a default transaction gas limit to use for RPC call and transaction requests when a `gas` value is not specified.
  - Added `ProviderConfig.network` to specify whether a fork or locally mined blockchain is used.
  - Changed type of `ProviderConfig.transactionGasCap` to also accept `false`. This allows disabling of the transaction gas cap.
  - BREAKING CHANGE: Removed `ProviderConfig.blockGasLimit`. Instead:
    - Use `MiningConfig.blockGasLimit` to set the block gas limit used for mining blocks.
    - Use `ProviderConfig.defaultTransactionGasLimit` to set the default transaction gas limit used for RPC call and transaction requests when a `gas` value is not specified.
    - Use `LocalConfig.genesisBlockGasLimit` to set the block gas limit of the genesis block for locally mined blockchains.

  - BREAKING CHANGE: Removed `ProviderConfig.fork`. Instead, use `ProviderConfig.network` with a `ForkConfig` object.
  - BREAKING CHANGE: Removed `ProviderConfig.initialBlobGas`. Instead, use `LocalConfig.genesisBlobGas` to set the initial blob gas for locally mined blockchains.
  - BREAKING CHANGE: Removed `ProviderConfig.initialDate`. Instead, use `LocalConfig.genesisDate` to set the initial date for locally mined blockchains.
  - Added `SolidityTestRunnerConfigArgs.transactionGasCap` (defaults to the hardfork default).
  - BREAKING CHANGE: Renamed `SolidityTestRunnerConfigArgs.enableTxGasLimitCap` to `SolidityTestRunnerConfigArgs.disableTransactionGasCap` (still defaults to `false`, but the meaning is inverted; i.e. the transaction gas cap is enabled by default).

### Patch Changes

- af5dc7f: Fixed a bug when using a test filter where the `setUp` function would be run for empty test suites
- f42c07a: Removed validation checks for names provided in gas snapshot cheatcodes
- 650fd0b: Fixed coverage instrumentation interfering with the single-call `vm.prank` cheatcode
- 5c93934: Added support for instrumentation of Solidity 0.8.35
- a88df6d: Removed unused `solidity-tests` export path and related files.

## 0.12.0-next.32

### Minor Changes

- 829f920: - Added support for EIP-712 cheatcodes `eip712HashType`, `eip712HashStruct`, `eip712HashTypedData`.
  - Added new `eip712CanonicalTypes` solidity runner config option for name-based type resolution.
- 9b4685d: - Added a `getCoverageLibrary()` helper at the `@nomicfoundation/edr/coverage` subpath that returns the library's source and expected filename.
  - Bundled the Solidity coverage library with EDR.
  - Changed `addStatementCoverageInstrumentation` to no longer accept a library path argument.

### Patch Changes

- 5d2d2db: Fixed OP stack Jovian base fee calculation to use `max(gasUsed, blobGasUsed)`

## 0.12.0-next.31

### Minor Changes

- 07cad35: Added `isolate` and `evm_version` options to Solidity test function-level config overrides

### Patch Changes

- c033ed3: Added support for commas and non-consecutive dots in names provided in gas snapshot cheatcodes

## 0.12.0-next.30

### Minor Changes

- bde1b86: Fixed coverage instrumentation calls clearing the EVM's returndata buffer, breaking RETURNDATASIZE and RETURNDATACOPY opcodes in instrumented contracts.

### Patch Changes

- 462ade3: Added `showLogs` field to global fuzz test configuration

## 0.12.0-next.29

### Minor Changes

- 9b8a931: Added runtime bytecode size information to contract deployment gas reports

### Patch Changes

- 7f15dce: Added support for tracking multiple contract deployments in a gas report
- 538e9b0: Added validation checks for names provided in gas snapshot cheatcodes
- d483274: Fixed detection of function signature for calls to proxies.

  Previously, a call to a proxy contract was attributed to the proxy instead of the implementation. Now, it is correctly attributed to the implementation, allowing detection of the correct function signature.

## 0.12.0-next.28

### Minor Changes

- 7c2886a: Added `Broadcast` and `RecurrentBroadcast` variants to the `CallerMode` enum. These variants are unsupported by EDR cheatcodes implementation but are needed to ensure ABI compatibility with forge-std.

## 0.12.0-next.27

### Patch Changes

- d9b5dd8: Fixed error reporting when calling `stopSnapshotGas` without an active snapshot

## 0.12.0-next.26

### Minor Changes

- 28b7b04: Added proxy information to gas reports

### Patch Changes

- e116ca0: Added support for instrumentation of Solidity 0.8.34
- 12f70f3: Fixed error handling for mismatched names in gas snapshot cheatcodes

## 0.12.0-next.25

### Minor Changes

- 3974769: Added `callTraces()` to `Response` object, inclusion of which is configurable through the `includeCallTraces` option on the `ObservabilityConfig`
- f4bdc36: Removed `getLatestSupportedSolcVersion` API

  BREAKING CHANGE: A new API `latestSupportedSolidityVersion` was previously introduced to replace the deprecated `getLatestSupportedSolcVersion`. The old API has now been removed. Users should update their code to use `latestSupportedSolidityVersion` instead.

- 3974769: Removed `traces()` API from the `Response` object
- f4bdc36: Added support to the `debug_traceCall` & `debug_traceTransaction` JSON-RPC methods for different tracers (`4byteTracer`, `callTracer`, `flatCallTracer`, `prestateTracer`, `noopTracer`, and `muxTracer`).

  Our API is now aligned with Geth's tracing capabilities.

  BREAKING CHANGE: Memory capture used to be enabled by default on geth, but has since been flipped <https://github.com/ethereum/go-ethereum/pull/23558> and is now disabled by default. We have followed suit and disabled it by default as well. If you were relying on memory capture, you will need to explicitly enable it by setting the `enableMemory` option to `true` in your tracer configuration.

## 0.12.0-next.24

### Minor Changes

- 7bf3576: Added the ability to specify the hardfork when running Solidity tests. Added support for the Osaka hardfork in Solidity tests.
- b505164: Added structured errors for unsupported Solidity test cheatcodes

## 0.12.0-next.23

### Minor Changes

- e4920d5: Added support for the `eth_getProof` JSON-RPC method. Support is currently limited to the local blockchain.
- 321af18: Added support for the `eth_getProof` JSON-RPC method on forked blockchains. Currently, only remote blocks are supported; requests for locally mined blocks will return an error.

## 0.12.0-next.22

### Minor Changes

- b5a7b75: Added an API that reports the latest supported Solidity version for source instrumentation

## 0.12.0-next.21

### Minor Changes

- 44e779c: Added function-level configuration overrides for Solidity tests

### Patch Changes

- b5ad15c: Added support for instrumentation of Solidity `0.8.32` and `0.8.33`

## 0.12.0-next.20

### Patch Changes

- 34e1ab4: Updated base mainnet eip1559 parameters after SystemConfig update on 2025-12-18
- 2272bc0: Fixed `excess_blob_gas` calculation after Osaka

## 0.12.0-next.19

### Patch Changes

- faef065: Added support for EIP-7892 (Blob Parameter Only hardforks)

## 0.12.0-next.18

### Patch Changes

- 25b2b2d: Added unsupported cheatcode errors for unsupported cheatcodes up to and including Foundry 1.5.0
- 7cc0868: Added support for instrumenting Solidity 0.8.31 source code
- 93a1484: Added Osaka hardfork activations so EDR can accurately infer the hardfork from the block timestamp
- c52f1f6: Added basic support for Jovian hardfork (OP stack)

## 0.12.0-next.17

### Patch Changes

- 5e3968d: Changed latest OP stack hardfork to Isthmus
- 5e3968d: Changed latest L1 hardfork to Osaka
- 5e3968d: Fixed default transaction gas limit for post-Osaka hardforks in OP stack and generic chains

## 0.12.0-next.16

### Minor Changes

- dcf09de: Added full support for OP stack Isthmus hardfork

### Patch Changes

- 2c418b7: Added Osaka blob parameters for usage in eth_call, eth_sendTransaction, etc.
- 8794449: Added validity check for the block RLP size cap
- 16ba197: Added an option to `ProviderConfig` to set the transaction gas cap of the mem pool (EIP-7825)

## 0.12.0-next.15

### Minor Changes

- 1e755a3: Backported features and fixes from Foundry 1.3

### Patch Changes

- 33337ea: Added latest EIP-1559 base fee params to Base Mainnet chain config
- aff229f: Added support for Osaka hardfork

## 0.12.0-next.14

### Patch Changes

- abf7434: Fixed unexpected test failure when running in isolate/gas stats mode
- f67363e: Added latest dynamic base fee parameters to Base Mainnet chain config

## 0.12.0-next.10

### Patch Changes

- 8c1f798: Fixed gas calculation for EIP-7702 refunds

## 0.12.0-next.9

### Minor Changes

- 88a23dc: Fix prepublish step so we again publish the arch/os specific packages.

## 0.12.0-next.8

### Minor Changes

- d0a3a41: Added the ability to collect gas reports for mining blocks and `eth_call`
- c54a499: make all parameters of `eth_feeHistory` rpc call & provider method call required
- d0a3a41: Added the ability to collect gas reports for Solidity tests

### Patch Changes

- a2d99ba: Fixed panic due to invalid GasPriceOracle bytecode for Isthmus OP hardfork
- 23e8ad8: Added docs for `runSolidityTests` arguments.
- 0047135: Update list of unsupported cheatcodes with cheatcodes up to Foundry 1.3.6
- b355c15: Fixed panic when executing eth_call transaction with Isthmus OP hardfork

## 0.12.0-next.7

### Minor Changes

- 20b4311:
  - Added the `ContractDecoder` type
  - Added a function `Provider.contractDecoder` to retrieve the provider's `ContractDecoder` instance
  - Changed `EdrContext.createProvider` to receive a `ContractDecoder` instance instead of a `TracingConfigWithBuffers`
    - The `ContractDecoder` can be constructed from a `TracingConfigWithBuffers` using the static method `ContractDecoder.withContracts`
  - Changed `Provider.addCompilationResult` to no longer return a `boolean`. Failures are now signaled by throwing an exception.

### Patch Changes

- ba6bfa0: Added support for Solidity v0.8.30
- d4806e6: Added a `collectStackTraces` option to `SolidityTestRunnerConfigArgs`, specifying what strategy to use for collecting stack traces

## 0.12.0-next.6

### Minor Changes

- 7b5995f: New `ProviderConfig.baseFeeConfig` field available for configuring different values of eip-1559 `maxChangeDenominator` and `elasticityMultiplier` field.

## 0.12.0-next.5

### Patch Changes

- c498e40: Removed the EOF variants from `SuccessReason` and `ExceptionalHalt`: `EofReturnContract`, `EofAuxDataOverflow`, `EofAuxDataTooSmall`, `SubRoutineStackOverflow` and `InvalidEXTCALLTarget`.
- ccab079: Fixed wrong stack trace for expectEmit cheatcode
- 381643b: Removed reference to cli flag from ffi cheatcode error message.

## 0.12.0-next.4

### Minor Changes

- 6640dda: Changed the file system permission config interface for Solidity tests, to mitigate EVM sandbox escape through cheatcodes.

## 0.12.0-next.3

### Minor Changes

- 6ea800c: Removed deprecated JSON-RPC methods: `eth_mining`, `net_listening`, `net_peerCount`, `hardhat_addCompilationResult`, `hardhat_intervalMine`, and `hardhat_reset`.
- a5cc346: Added cheatcode error stack trace entry. This fixes stack traces for errors from expect revert cheatcodes and improves stack traces for other cheatcode errors.

## 0.12.0-next.2

### Patch Changes

- bf9b55b: Improved parallelism in test suite execution for better error reporting and improved performance
- 0e0619e: Added support for function-level gas-tracking in Solidity tests.
- 3f822d8: Fixed panic when using the `pauseGasMetering` cheatcode
- 74b1f05: Made the `contract` field in `CallTrace` optional, and added a separate `address` field that is always present. (Breaking change)

## 0.12.0-next.1

### Minor Changes

- ffd2deb: Added value snapshots to Solidity test runner using gas & value cheatcodes

### Patch Changes

- adbba3d: Fixed mining of local blocks for OP

## 0.12.0-next.0

### Minor Changes

- 8396d70: Changed the ChainConfig to include a chain name and allow timestamp-based hardfork activations
- 097b8c3: Changed ProviderConfig members to decouple from Hardhat 2 concepts
- edc20dc: Added code coverage to the provider. It can be configured through the ProviderConfig
- 5e209a1: Added support for asynchronous callbacks for collected code coverage
- ef49c8a: Removed runSolidityTests method and introduced EdrContext::registerSolidityTestRunnerFactory and EdrContext::runSolidityTests functions as multi-chain alternative
- 097b8c3: Removed unused type definitions from API
- 6f0f557: Added instrumenting of source code for statement code coverage measurement
- ae38942: Added the ability to request execution traces for Solidity tests for either all tests or just failing tests
- 289de8a: Changed the instrumentation API to require a coverage library path
- c21ec83: Replaced `Buffer` with `Uint8Array` in Solidity tests interface
- 306a95e: Added an `ObservabilityConfig` to `SolidityTestRunnerConfigArgs` to allow code coverage measurement
- eb928c6: Fixed panic on stack trace generation for receive function with modifier that calls another method. https://github.com/NomicFoundation/edr/issues/894
- 097b8c3: Moved (and renamed) fork-specific configuration options from `ProviderConfig` to `ForkConfig`
- 097b8c3: Replaced all occurences of Buffer with Uint8Array or ArrayBuffer
- 585fe0b: Changed test and test suite execution time from milliseconds to nanoseconds. Correspondingly, the `durationMs` property of `TestResult` and `SuiteResult` was renamed to `durationNs`.

### Patch Changes

- f606fc6: Fixed instrumentation for control flow statements
- f1cdbe2: Turned potential panics into JS errors to help with error reporting to Sentry.
- a6864ff: Added support for local pre-deploys for Solidity tests.
- 1b6d123: Fixed a bug causing async functions to throw errors at the callsite
- ab4e20d: Added hardfork activations for Prague
- 3f85d7d: Fixed `gasPriceOracle` predeploy for local blockchains when using Isthmus hardfork
- 3910948: Deprecated `deleteSnapshot`, `deleteSnapshots`, `revertTo`, `revertToAndDelete`, and `snapshot` cheatcodes in favor of `deleteStateSnapshot`, `deleteStateSnapshots`, `revertToState`, `revertToStateAndDelete`, and `snapshotState`
- 007800e: Fixed custom precompiles not being applied in `eth_sendTransaction`. This enables RIP-7212 support in transactions.
- 2ec6415: Added hardfork activations for Base Mainnet and Base Sepolia.
- c63ea3e: Added new `expectRevert` and `expectPartialRevert` cheatcodes.
- 5e209a1: Fixed bug preventing reporting of collected code coverage
- 4bad80f: Fixed the `withdrawalsRoot` field in mined post-Isthmus block headers of local blockchains
- d903f35: Turned panics during stack trace generation due to invalid assumptions into errors.
- 196af17: Add `allowInternalExpectRevert` config option to customize the behavior of the `expectRevert` cheatcode

## 0.12.0-alpha.0

### Minor Changes

- c9cc954: Removed support for pre-Byzantium root field from RPC receipts
- 2a19726: Replaced the Provider constructor with an API for registering and creating chain-specific providers in the EdrContext

## 0.11.0

### Minor Changes

- 66c7052: Replace const enums with non-const enums in \*.d.ts files

## 0.10.0

### Minor Changes

- 1d377bb: Add Prague hardfork to the list of supported `SpecId`s

## 0.9.0

### Minor Changes

- 9353777: Adds the EIP-7685 requestsHash field to Block RPC response type and BlockOptions
- 314790c: Adds EIP-7702 transactions to eth_call, eth_estimateGas, eth_sendTransaction, eth_sendRawTransaction, and debug_traceCall

### Patch Changes

- 90e3b15: Added the InvalidEXTCALLTarget variant to the ExceptionalHalt enum

## 0.8.0

### Minor Changes

- af26624: Changed `Provider.withConfig` to take build infos as buffers, which avoids an FFI copy during provider initialization.

  BREAKING CHANGE: `tracingConfig` is now a `TracingConfigWithBuffers`. Its `buildInfos` accepts `Uint8Array` buffers, or `BuildInfoAndOutput` pairs for Hardhat v3 build infos, instead of parsed objects.

### Patch Changes

- 4ffb4f6: fix: ignore unknown opcodes in source maps
- 5c8c3dd: Fixed crash when loading EDR on Windows without a C Runtime library installed
- 2b9b805: Improved stack trace generation performance by eliminating one-way branching in the bytecode trie

## 0.7.0

### Minor Changes

- d419f36: Add a `stackTrace` getter to the provider's response and remove the old, lower-level `solidityTrace` getter.

## 0.6.5

### Patch Changes

- 9c062ad: fix: don't panic when a precompile errors

## 0.6.4

### Patch Changes

- 14620c9: Fix panic due to remote nodes not returning total difficulty by adding fallback value

## 0.6.3

### Patch Changes

- a1cee4f: fix(tracing): Make sure to correctly 0x-prefix hex encoded strings in custom error message
- 7047e6c: Fixed panic from unknown opcode in stack traces

## 0.6.2

### Patch Changes

- af56289: fix(tracing): Decode unmapped instructions only at the opcode boundary
- debac88: fix(tracing): Use correct subtrace when detecting error error propagation across delegatecall

## 0.6.1

### Patch Changes

- c8fbf3b: Allow forked block time offset to be negative
- bb3808b: Handle optional solc settings better in the tracing engine

## 0.6.0

### Minor Changes

- a417e19: Renamed `json` field in response to `data` and changed its type to `string | object` (specified as `string | any` due to an napi-rs limitation).

### Patch Changes

- 2f1c189:
  - Fixed a panic in `debug_traceTransaction` when an earlier transaction in the block has an unsupported type. The error now names that transaction and its type.
  - Added the `__EDR_UNSAFE_SKIP_UNSUPPORTED_TRANSACTION_TYPES` environment variable. Set it to `true` to skip such transactions instead of failing.

## 0.5.2

### Patch Changes

- 66ca796: fix: added `json` alias property in provider response to fix breaking change in v0.5.1

## 0.5.1

### Patch Changes

- 0bba027: Fixed a bug in fork mode where the locally overridden chain id was used instead of the remote chain id when simulating transactions in pre-fork blocks.
- e02eb22: Fixed a bug in the JSON-RPC where we previously allowed a null value for storage keys of an access list
- 8ae31b9: Fixed crash when returning large JSON responses

## 0.5.0

### Minor Changes

- 07c7667: Added support for RIP-7212 by enabling it in the provider configuration

## 0.4.2

### Patch Changes

- b056511: Fixes restriction to disallow remote blocks without a nonce

## 0.4.1

### Patch Changes

- 245fd07: Provide a more helpful message when passing a timestamp bigger than 2^64 via JSON-RPC
- d87a8c4: Fixed a problem that prevented forking chains without mix hash fields in their blocks
- 5984f11: Fixed missing remote contract code when setting storage

## 0.4.0

### Minor Changes

- 5b4acdd: Added verbose tracing for hardhat-tracer. Breaking change: The `stack_top` property of `edr_napi::trace::TracingStep` was removed and `stack` was added instead. Please see the documentation of the struct for details.

### Patch Changes

- af8053f: Fixed order of parameters for eth_sign (#455)
- 32b765d: Added basic support for `eth_maxPriorityFeePerGas`, with a hardcoded response of 1 gwei (#369)

## 0.3.8

### Patch Changes

- a4d5b62: Added support for blob transactions (EIP-4844) when auto-mining is enabled and the mempool is empty
- ad1a4e8: Added support for EIP-712 payloads with signed integers
- 3dfd1a5: Fixed `smock.fake` causing a panic
- 0db9db9: Added retry for sporadic "missing trie node" JSON-RPC errors
- c5da529: Fixed eth_call and eth_sendTransaction to allow passing input data with both `input` and `data` fields
- caa6f85: Added a workaround for an npm bug by using all builds as normal dependencies

## 0.3.7

_This version didn't include any changes, but it fixed a release issue that caused one of our supported architectures to not be published._

## 0.3.6

### Patch Changes

- e82246c: Removed usage of batch calls to prevent 429 errors
- 7745f35: Fixed mining of blocks when forking a chain that has non-Ethereum block headers
- 8928b77: Improved performance by avoiding call to ecrecover for known sender
- 1a83206: Improved performance - especially for large test suites - by changing internal data structures to achieve constant time checkpointing
- 7745f35: Fixed panic when re-setting global default subscriber
- 9be7023: Improved performance by avoiding clones of transaction traces

## 0.3.5

### Patch Changes

- e5f048e: Removed i686 & ARM builds of EDR
- 3d7f13e: Fixed a bug in `hardhat_metadata` where the local chain id was being used in the fork metadata
- bbc3a6d: Fixed missing KZG point evaluation precompile for Cancun hardfork
- 219f457: Fixed incorrect derivation of hardfork when executing a call in fork mode for the block immediately preceding the fork

## 0.3.4

### Patch Changes

- 71287a8: Removed API keys from RPC error messages
- bdf3971: Fixed 429 HTTP error by using smaller batches when querying genesis account info
- 7c23825: Fixed 429 HTTP error by increasing rate limiting retries
- 92693fb: Fixed calculation of used blob gas for post-Cancun blocks
- 62e28ad: Fixed eth_getLogs RPC request for pre-Merge hardforks

## 0.3.3

### Patch Changes

- 60b2a62: Fixed missing support for hex string as salt in `eth_signTypedData_v4`
- 3ac838b: Fixed detection of Cancun blocks on mainnet
- 7d0f981: Fixed node.js runtime freezing on shutdown

## 0.3.2

### Patch Changes

- b13f58a: Fixed failure when retrieving remote code during state modifications (#5000)
- 19eeeb9: Simplified internal set_account_storage_slot API (#5001)

## 0.3.1

### Patch Changes

- 591b7c5: Fixed failing RPC requests for certain providers due to missing content-type header (#4992)

## 0.3.0

### Minor Changes

- ac155d6: Bump Rust to v1.76

### Patch Changes

- 87da82b: Fixed a problem when forking networks with non-standard transaction types (#4963)
- 5fe1728: Fixed a bug in `hardhat_setStorageAt` that occured when the storage of a remote contract was modified during forking (#4970)
- 0ec305f: Fixed a bug in `hardhat_dropTransaction` where empty queues persisted and caused panics
- a5071e5: Fixed a bug in `eth_estimateGas` where a call would fail because the nonce was being checked
