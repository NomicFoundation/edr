---
area: solidity-tests
surface: evmVersion
---

# Inline `evmVersion`

Solidity tests can override the configured EVM version with an inline `evmVersion` directive.

## evmVersion.lowercase-names

For each supported hardfork, its lowercase and capitalized names MUST select the same EVM version. If the name is unknown, the test MUST fail with an error that includes the name as written.

- **Applies to:** Solidity tests on Ethereum and OP
