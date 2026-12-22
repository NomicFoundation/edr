---
"@nomicfoundation/edr": patch
---

Fixed Solidity tests on Amsterdam failing when they create state, e.g. deploy a contract, after calling a cheatcode, unless `disableTransactionGasCap` is set.
