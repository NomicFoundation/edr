---
"@nomicfoundation/edr": patch
---

Changed a Solidity test run with `testSourcePaths` set to skip a test suite compiled with a solc version older than 0.8.0 instead of rejecting the run. Such a suite needs no entry in the map. It runs without inline test configuration and without EIP-712 type names, and its `SuiteResult` carries a warning saying so. This is a deprecated stop-gap, and such a suite will be rejected again in a future release.
