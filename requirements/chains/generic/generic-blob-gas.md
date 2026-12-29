---
area: chains/generic
---

# Blob gas on the generic chain

Forks of chains that activated Cancun without supporting blobs have blocks whose headers lack the blob gas fields. When executing a transaction or call at such a block, the generic chain runs it instead of rejecting the block header.

## generic-blob-gas.missing-excess-blob-gas-defaults-to-zero

For a remote block whose hardfork (per `hardfork-at-block.resolution`) is Cancun or later, and whose header lacks the excess blob gas or the blob gas used field, `debug_traceTransaction` for a transaction in the block, and `eth_call`, `eth_estimateGas` and `debug_traceCall` at the block, MUST execute as if the block's excess blob gas were zero.

- **Applies to:** generic chain, forks; for `debug_traceTransaction`, blocks whose transactions are all of types the generic chain supports
- **Rationale:** without a default, executing at such blocks fails because the header lacks a field the hardfork requires.
