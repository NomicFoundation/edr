---
"@nomicfoundation/edr": patch
---

Changed how a Solidity test run with `testSourcePaths` set handles a test suite compiled with a solc version older than 0.8.0. The run no longer fails. The suite is skipped instead and needs no entry in the map. It runs without inline test configuration and EIP-712 type names, and its `SuiteResult` carries a warning saying so. This is a deprecated stop-gap, and a future release will reject such a suite again.
