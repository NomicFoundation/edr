---
"@nomicfoundation/edr": patch
---

Fixed an `unknown EVM version` error when Solidity tests use a lowercase hardfork name such as `cancun` in an inline `evmVersion` setting.
