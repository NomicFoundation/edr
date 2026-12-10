---
area: concepts
---

# Base fee of simulated calls

Methods that simulate a transaction in the context of a block, without mining it, run it as if the block had no base fee.

## call-base-fee.zero

`eth_call`, `eth_estimateGas` and `debug_traceCall` MUST execute the transaction with a block base fee of zero: the `BASEFEE` opcode returns zero and a gas price of zero passes the base fee check, whatever the target block's base fee. The other block fields MUST keep the target block's values.

- **Applies to:** all chains; from London on (before London, blocks have no base fee)
- **Rationale:** a call without a gas price doesn't fail for a fee below the block's base fee; this matches Geth for calls without a gas price
