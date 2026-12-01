---
area: config
surface: observability.codeCoverage
---

# `observability.codeCoverage`

With the provider's `observability.codeCoverage.onCollectedCoverageCallback` configured, EDR passes the coverage hit markers of executed instrumented code to the callback.

## observability.codeCoverage.reported-for-executed-transaction

For `eth_call`, `eth_estimateGas`, `eth_sendTransaction` with auto-mining, `debug_traceCall` and `debug_traceTransaction`, the hits of every execution of the requested transaction MUST be passed to the callback. `debug_traceTransaction` MUST NOT report the earlier transactions of the block that it re-executes.

- **Applies to:** L1 chain

## observability.codeCoverage.hits-per-execution

Each call to the callback MUST receive the hits of exactly one transaction execution, each hit marker at most once however often it was hit.

- **Applies to:** the methods listed in `observability.codeCoverage.reported-for-executed-transaction`
