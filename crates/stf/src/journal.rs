//! The 32 bytes the enclave signs for a block.
//!
//! ```text
//! journal = keccak( "tiny-tee-block-v1"
//!                 ‖ be64 chain_id ‖ contract20 ‖ genesis_hash32
//!                 ‖ prev_root32 ‖ new_root32
//!                 ‖ be64 block_number ‖ be64 timestamp
//!                 ‖ txs_commitment32 )
//! ```
//!
//! Every input the STF ran on is in it, so a signature says: "in this domain, from this
//! root, these txs lead to that root". Anyone holding the public values can rebuild it --
//! that is how the verifier (the L1 contract in production) checks a signature without
//! trusting whoever handed it over.

use serde::{Deserialize, Serialize};

use crate::hash::{keccak, Address, H256};
use crate::tx::BlockHeader;

/// Which chain a signature is for. Fixed once per enclave lifetime, so a signature made
/// for one contract cannot be replayed on another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Domain {
    pub chain_id: u64,
    pub contract: Address,
    pub genesis_hash: H256,
}

pub fn block_journal(
    domain: &Domain,
    header: &BlockHeader,
    new_state_root: H256,
    txs_commitment: H256,
) -> H256 {
    keccak(&[
        b"tiny-tee-block-v1",
        &domain.chain_id.to_be_bytes(),
        &domain.contract.0,
        &domain.genesis_hash.0,
        &header.prev_state_root.0,
        &new_state_root.0,
        &header.block_number.to_be_bytes(),
        &header.timestamp.to_be_bytes(),
        &txs_commitment.0,
    ])
}
