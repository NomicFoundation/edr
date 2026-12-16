---
area: rpc
surface: eth_feeHistory
---

# eth_feeHistory

Returns the base fees, gas used ratios and, optionally, reward percentiles of a range of blocks that ends at `newestBlock`.

## eth_feeHistory.forked-range-covers-requested-blocks

On a fork, when the requested range includes the fork block or earlier blocks, the result MUST cover exactly the requested blocks: `oldestBlock` is the first block of the range, `gasUsedRatio` has one entry per block, and `baseFeePerGas` has one entry per block plus one for the block after `newestBlock`, all in block order.

- **Applies to:** forked L1 chains, with `newestBlock` set to `latest`, `pending` or a block number
- **Rationale:** values taken from the remote's chain tip, or shifted by one block, are attributed to the wrong blocks
