//! A slightly more flexible chain specification for Ethereum Layer 1 chain.

mod eip2718;
mod evm;
mod receipt;
mod rpc;
mod spec;
mod transaction;

/// Generic chain type
pub const CHAIN_TYPE: &str = "generic";

/// The chain specification for Ethereum Layer 1 that is a bit more lenient
/// and allows for more flexibility in contrast to
/// [`L1ChainSpec`](edr_chain_l1::L1ChainSpec).
///
/// Specifically:
/// - it allows unknown transaction types (treats them as legacy
///   [`Eip155`](edr_transaction::signed::Eip155) transactions)
/// - it allows remote blocks with missing `nonce` and `mix_hash` fields
/// - it allows missing `blob_gas` fields in Cancun or above
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, alloy_rlp::RlpEncodable)]
pub struct GenericChainSpec;
