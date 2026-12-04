---
area: rpc
surface: request validation
---

# Request validation

Checks EDR applies to a request before running its transaction, shared by several methods. A request that fails them returns an error, and EDR doesn't run or mine the transaction. Method files don't repeat these requirements.

## request-validation.intrinsic-gas

A request MUST fail with an error when the transaction's gas limit is lower than its intrinsic gas or, from Prague, its calldata floor (EIP-7623), under the hardfork the transaction runs under (`hardfork-at-block.resolution`).

- **Applies to:** `eth_call`, `eth_estimateGas`, `debug_traceCall`, `eth_sendTransaction`, `eth_sendRawTransaction`; all chains

## request-validation.contract-creation-without-data

A request MUST fail with an error when the transaction is a contract creation without data, even though Ethereum accepts such a transaction.

- **Applies to:** `eth_call`, `eth_estimateGas`, `debug_traceCall`, `eth_sendTransaction`, `eth_sendRawTransaction`; all chains
