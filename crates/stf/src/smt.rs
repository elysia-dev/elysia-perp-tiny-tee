//! A keccak sparse Merkle tree with a fixed depth.
//!
//! Level 0 holds leaf hashes, level `depth` holds the root. A node nobody wrote is the
//! hash of an empty subtree of its height, so a tree of depth 32 costs only what was
//! written into it.
//!
//! The same type serves both sides:
//! - the host writes every leaf it has ever seen (the canonical tree);
//! - the enclave [`Smt::plant`]s only the proofs a witness carries (a partial tree).
//!   Every node on a proven path and every sibling of one is then known, so writing a
//!   proven leaf recomputes the root exactly as the full tree would.

use std::collections::HashMap;

use crate::hash::{keccak, H256};

#[derive(Clone, Debug)]
pub struct Smt {
    depth: u8,
    nodes: HashMap<(u8, u64), H256>,
    empty: Vec<H256>,
}

impl Smt {
    pub fn new(depth: u8) -> Self {
        let empty = (0..depth).fold(vec![H256::ZERO], |mut levels, level| {
            let below = levels[usize::from(level)];
            levels.push(keccak(&[&below.0, &below.0]));
            levels
        });
        Self {
            depth,
            nodes: HashMap::new(),
            empty,
        }
    }

    /// A tree that knows only its root. Planting proofs into it fills in their paths; a
    /// subtree no proof touches keeps the root the witness named.
    pub fn with_root(depth: u8, root: H256) -> Self {
        let mut tree = Self::new(depth);
        tree.nodes.insert((depth, 0), root);
        tree
    }

    pub fn depth(&self) -> u8 {
        self.depth
    }

    /// Whether `key` addresses a leaf of this tree.
    pub fn holds(&self, key: u64) -> bool {
        u32::from(self.depth) >= u64::BITS || key >> self.depth == 0
    }

    pub fn root(&self) -> H256 {
        self.node(self.depth, 0)
    }

    fn node(&self, level: u8, index: u64) -> H256 {
        self.nodes
            .get(&(level, index))
            .copied()
            .unwrap_or(self.empty[usize::from(level)])
    }

    /// Write a leaf hash and recompute its path to the root.
    pub fn set(&mut self, key: u64, leaf_hash: H256) {
        let root = (0..self.depth).fold(leaf_hash, |node, level| {
            self.nodes.insert((level, key >> level), node);
            let sibling = self.node(level, (key >> level) ^ 1);
            parent(key >> level, node, sibling)
        });
        self.nodes.insert((self.depth, 0), root);
    }

    /// The siblings of `key`'s path, from the leaf level up.
    pub fn proof(&self, key: u64) -> Vec<H256> {
        (0..self.depth)
            .map(|level| self.node(level, (key >> level) ^ 1))
            .collect()
    }

    /// Plant a proof checked with [`fold`]: its siblings, then the leaf and its path.
    pub fn plant(&mut self, key: u64, leaf_hash: H256, proof: &[H256]) {
        (0..self.depth).zip(proof).for_each(|(level, sibling)| {
            self.nodes.insert((level, (key >> level) ^ 1), *sibling);
        });
        self.set(key, leaf_hash);
    }
}

/// The root a leaf at `key` and its proof fold to.
pub fn fold(key: u64, leaf_hash: H256, proof: &[H256]) -> H256 {
    (0u8..)
        .zip(proof)
        .fold(leaf_hash, |node, (level, sibling)| {
            parent(key >> level, node, *sibling)
        })
}

fn parent(index: u64, node: H256, sibling: H256) -> H256 {
    if index & 1 == 0 {
        keccak(&[&node.0, &sibling.0])
    } else {
        keccak(&[&sibling.0, &node.0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_planted_proof_recomputes_the_full_trees_root() {
        let mut full = Smt::new(8);
        full.set(3, H256::repeat_byte(1));
        full.set(200, H256::repeat_byte(2));
        let proof = full.proof(3);
        assert_eq!(fold(3, H256::repeat_byte(1), &proof), full.root());

        let mut partial = Smt::new(8);
        partial.plant(3, H256::repeat_byte(1), &proof);
        assert_eq!(partial.root(), full.root());

        full.set(3, H256::repeat_byte(9));
        partial.set(3, H256::repeat_byte(9));
        assert_eq!(partial.root(), full.root());
    }
}
