---
"@nomicfoundation/edr": patch
---

Fixed `eth_call`, `eth_estimateGas` and `debug_traceCall` to read the `blobVersionedHashes` field of a call request. The field was read from the non-standard name `blobHashes`, so a request that set `blobVersionedHashes` without `blobs` was not rejected as an EIP-4844 call request.
