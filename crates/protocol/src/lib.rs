#![warn(missing_docs)]

//! Protocol rules that EDR applies outside of transaction execution.

/// Blob gas pricing.
pub mod blob;
/// Rules a transaction must satisfy before execution.
pub mod transaction;
