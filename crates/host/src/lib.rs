//! The untrusted side.
//!
//! - [`chain`]: the canonical tree and head; turns txs into a [`protocol::BlockFrame`].
//! - [`client`]: one TCP connection to the enclave.
//! - [`verifier`]: the L1 contract's checks, in-process.
//! - [`scenario`]: the JSON input, including the evil tries.
//! - [`run`]: plays a scenario and prints what each party saw.
//!
//! This crate does not depend on the `enclave` crate. Everything it knows about the
//! enclave crosses the wire.

pub mod chain;
pub mod client;
pub mod run;
pub mod scenario;
pub mod verifier;
