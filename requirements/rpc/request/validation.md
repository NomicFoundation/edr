---
area: rpc
surface: request validation
---

# Request validation

Checks that ensure that an RPC transaction request meets the minimum EVM-requirements to start execution. A request that fails the checks returns an error, avoiding the transaction from passing through the rest of the pipeline (e.g. mining). Method files don't repeat these requirements.

## request-validation.intrinsic-gas

A request MUST fail with an error when the transaction's gas limit is lower than its intrinsic gas under the hardfork the transaction runs under (`hardfork-at-block.resolution`).

- **Applies to:** `eth_call`, `eth_estimateGas`, `debug_traceCall`, `eth_sendTransaction`, `eth_sendRawTransaction`; all chains

## request-validation.calldata-floor

From Prague (EIP-7623), a request MUST fail with an error when the transaction's gas limit is lower than its calldata floor under the hardfork the transaction runs under (`hardfork-at-block.resolution`).

- **Applies to:** `eth_call`, `eth_estimateGas`, `debug_traceCall`, `eth_sendTransaction`, `eth_sendRawTransaction`; all chains

## request-validation.contract-creation-without-data

A request MUST fail with an error when the transaction is a contract creation without data. This is an additional requirement added on top of the Ethereum protocol to match [geth's behavior](https://github.com/ethereum/go-ethereum/blob/e75934e8178cf0f1d16b3713b59b6b324eb2e728/internal/ethapi/transaction_args.go#L138-L140).

- **Applies to:** `eth_call`, `eth_estimateGas`, `debug_traceCall`, `eth_sendTransaction`, `eth_sendRawTransaction`; all chains

## request-validation.eip4844-call-request

A call request that sets `blobs` or `blobVersionedHashes` MUST fail with an error.

- **Applies to:** `eth_call`, `eth_estimateGas`, `debug_traceCall`; all chains
- **Rationale:** EDR doesn't simulate EIP-4844 transactions, as they serve rollups that post blobs and not contract or dapp development. Running the call without its blobs would return a wrong result.
