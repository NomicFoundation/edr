---
"@nomicfoundation/edr": patch
---

Fixed `eth_feeHistory` in fork mode returning values of the wrong blocks, and one base fee too many, when the requested range includes the fork block or earlier blocks.
