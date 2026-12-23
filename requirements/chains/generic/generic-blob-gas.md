---
area: chains/generic
---

# Blob gas on the generic chain

Forks of chains that activated Cancun without supporting blobs have blocks whose headers lack the blob gas fields. When tracing a transaction in such a block, the generic chain executes it instead of rejecting the block header.

## generic-blob-gas.missing-excess-blob-gas-defaults-to-zero

`debug_traceTransaction` for a transaction in a remote block whose hardfork (per `hardfork-at-block.resolution`) is Cancun or later, and whose header lacks the excess blob gas or the blob gas used field, MUST execute the transaction as if the block's excess blob gas were zero.

- **Applies to:** generic chain, forks; blocks whose transactions are all of types the generic chain supports
- **Rationale:** without a default, tracing transactions of such chains fails because the header lacks a field the hardfork requires.
