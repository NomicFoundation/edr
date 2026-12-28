---
area: config
surface: observability.codeCoverage
---

# `observability.codeCoverage`

With the provider's `observability.codeCoverage.onCollectedCoverageCallback` configured, EDR passes the coverage hit markers of executed instrumented code to the callback.

## observability.codeCoverage.reported-for-executed-transaction

The hits of every execution MUST be passed to the callback for:

- the requested transaction of `eth_call`, `eth_estimateGas`, `debug_traceCall` and `debug_traceTransaction`;
- each transaction of a block mined by auto-mining (`eth_sendTransaction`, `eth_sendRawTransaction`), `evm_mine`, `hardhat_mine` or interval mining.

`debug_traceTransaction` MUST NOT report the earlier transactions of the block that it re-executes.

- **Applies to:** all chains

## observability.codeCoverage.hits-per-execution

Each call to the callback MUST receive the hits of exactly one transaction execution, each hit marker at most once however often it was hit.

- **Applies to:** the methods and mining modes listed in `observability.codeCoverage.reported-for-executed-transaction`
