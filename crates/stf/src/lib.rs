//! The code both sides run.
//!
//! The host runs it on its canonical [`StateTree`] to know what to send; the enclave runs
//! it on a [`PartialTree`] built from that witness to check what it was sent. Same code,
//! so an honest host and the enclave always reach the same root.
//!
//! Reading order: [`smt`] → [`state`] → [`tree`] → [`tx`] → [`book`] → [`exec`] → [`journal`].

pub mod book;
pub mod exec;
pub mod hash;
pub mod journal;
pub mod smt;
pub mod state;
pub mod tree;
pub mod tx;

pub use book::{Refusal, TxError};
pub use exec::{apply_tx, execute_block, BlockOutcome, StfError, TxEffect};
pub use hash::{keccak, Address, H256};
pub use journal::{block_journal, Domain};
pub use state::{Account, Market, Position, RestingOrder, Side, TimeInForce};
pub use tree::{PartialTree, Recorder, StateStore, StateTree, Witness, WitnessError};
pub use tx::{txs_commitment, BlockHeader, ChainHead, L2Tx};
