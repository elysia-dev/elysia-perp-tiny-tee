//! The input file: a domain, blocks of txs, and at most one evil try.

use serde::Deserialize;
use stf::{Domain, L2Tx};

#[derive(Debug, Deserialize)]
pub struct Scenario {
    pub domain: Domain,
    pub blocks: Vec<BlockSpec>,
    #[serde(default)]
    pub evil: Option<Evil>,
}

#[derive(Debug, Deserialize)]
pub struct BlockSpec {
    #[serde(default)]
    pub note: Option<String>,
    pub txs: Vec<L2Tx>,
}

/// What a malicious host does at one block. Each one attacks a different step.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "try", rename_all = "snake_case")]
pub enum Evil {
    /// Lie about the state BEFORE the block: hand the enclave a richer account.
    InflateWitnessBalance {
        block: u64,
        user_id: u64,
        available: u64,
    },
    /// Lie about what a tx DOES: say a refused order was accepted.
    ClaimRefusedOrderAccepted { block: u64, order_id: u64 },
    /// Lie AFTER signing: submit the signed block with another state root.
    TamperSignedRoot { block: u64 },
}

impl Evil {
    pub fn block(&self) -> u64 {
        match self {
            Self::InflateWitnessBalance { block, .. }
            | Self::ClaimRefusedOrderAccepted { block, .. }
            | Self::TamperSignedRoot { block } => *block,
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::InflateWitnessBalance {
                user_id, available, ..
            } => format!("the host rewrites user {user_id}'s leaf in the witness to available = {available}"),
            Self::ClaimRefusedOrderAccepted { order_id, .. } => format!(
                "order {order_id} was refused for lack of margin; the host flips it to rejected = false"
            ),
            Self::TamperSignedRoot { .. } => {
                "the host gets the block signed, then submits it with a different new_state_root".into()
            }
        }
    }
}
