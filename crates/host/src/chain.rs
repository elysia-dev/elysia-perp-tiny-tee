//! The host's canonical state, and how it turns txs into a frame for the enclave.

use std::collections::BTreeSet;

use protocol::BlockFrame;
use stf::{
    apply_tx, execute_block, BlockHeader, BlockOutcome, ChainHead, L2Tx, Recorder, StateTree,
    StfError, TxError, H256,
};

const GENESIS_TIMESTAMP: u64 = 1_700_000_000;

/// The tree and head the host holds. The enclave holds neither.
pub struct HostChain {
    tree: StateTree,
    head: ChainHead,
}

/// A block ready to send, and the state it leads to once it is accepted.
pub struct Prepared {
    pub frame: BlockFrame,
    pub outcome: BlockOutcome,
    pub accounts: BTreeSet<u64>,
    pub markets: BTreeSet<u32>,
    next_tree: StateTree,
}

impl Default for HostChain {
    fn default() -> Self {
        Self::new()
    }
}

impl HostChain {
    pub fn new() -> Self {
        let tree = StateTree::new();
        let head = ChainHead {
            block_number: 0,
            state_root: stf::StateStore::state_root(&tree),
        };
        Self { tree, head }
    }

    pub fn head(&self) -> ChainHead {
        self.head
    }

    pub fn tree(&self) -> &StateTree {
        &self.tree
    }

    /// The sequencer's job, done here because this demo has no exchange: run each order
    /// once and write down the verdict. A refused order goes into the block as
    /// `rejected: true`, the way the exchange journals what it told the user.
    pub fn sequence(&self, txs: Vec<L2Tx>) -> Result<Vec<L2Tx>, String> {
        let mut scratch = self.tree.clone();
        txs.into_iter()
            .enumerate()
            .map(|(index, tx)| {
                stamp_verdict(&mut scratch, tx).map_err(|e| format!("tx {index}: {e}"))
            })
            .collect()
    }

    /// Run the block on a copy of the tree, recording which leaves it touches; the witness
    /// is those leaves with their proofs under the tree as it was BEFORE the block.
    pub fn prepare(&self, txs: Vec<L2Tx>) -> Result<Prepared, StfError> {
        let header = BlockHeader {
            block_number: self.head.block_number + 1,
            prev_state_root: self.head.state_root,
            timestamp: GENESIS_TIMESTAMP + self.head.block_number + 1,
        };
        let mut next_tree = self.tree.clone();
        let mut recorder = Recorder::new(&mut next_tree);
        let outcome = execute_block(&mut recorder, &self.head, &header, &txs)?;
        let (accounts, markets) = (recorder.accounts, recorder.markets);
        let witness = self.tree.witness(&accounts, &markets);
        Ok(Prepared {
            frame: BlockFrame {
                prev: self.head,
                header,
                txs,
                witness,
                claimed_root: outcome.new_state_root,
            },
            outcome,
            accounts,
            markets,
            next_tree,
        })
    }

    /// Move to the state `prepared` leads to. Only after the block was signed and accepted.
    pub fn advance(&mut self, prepared: Prepared) -> H256 {
        self.head = prepared.outcome.next_head(&prepared.frame.header);
        self.tree = prepared.next_tree;
        self.head.state_root
    }
}

fn stamp_verdict(scratch: &mut StateTree, tx: L2Tx) -> Result<L2Tx, TxError> {
    match apply_tx(scratch, &tx) {
        Ok(_) => Ok(tx),
        Err(TxError::Verdict {
            sequencer_rejected: false,
            chain_refusal: Some(_),
            ..
        }) => {
            let stamped = match tx {
                L2Tx::PlaceOrder { .. } => mark_rejected(tx),
                other => other,
            };
            apply_tx(scratch, &stamped)?;
            Ok(stamped)
        }
        Err(error) => Err(error),
    }
}

fn mark_rejected(tx: L2Tx) -> L2Tx {
    match tx {
        L2Tx::PlaceOrder {
            order_id,
            user_id,
            market_id,
            side,
            price,
            size,
            tif,
            ..
        } => L2Tx::PlaceOrder {
            order_id,
            user_id,
            market_id,
            side,
            price,
            size,
            tif,
            rejected: true,
        },
        other => other,
    }
}
