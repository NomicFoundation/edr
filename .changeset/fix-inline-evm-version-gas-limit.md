---
"@nomicfoundation/edr": patch
---

Fixed Solidity tests that lower the hardfork below Amsterdam with an inline `evm_version` failing with a transaction gas cap error when the global hardfork is Amsterdam. The default gas limit of such a test is now lowered to the transaction gas cap. A configured `gasLimit` or `blockGasLimit` is still used as is.
