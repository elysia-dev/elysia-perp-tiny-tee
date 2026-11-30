//! The state tree, the witness, and the one interface the STF reads and writes through.
//!
//! ```text
//! state_root = keccak( accounts_root ‖ markets_root )
//!   accounts: depth 32, leaf address = user_id
//!   markets:  depth 16, leaf address = market_id
//! ```
//!
//! Two stores implement [`StateStore`]:
//!
//! | store         | who holds it | knows                                        |
//! |---------------|--------------|----------------------------------------------|
//! | [`StateTree`] | host         | every leaf (the canonical state)             |
//! | [`PartialTree`] | enclave    | only the leaves a [`Witness`] proved, for one block |
//!
//! The STF cannot tell them apart -- except that a partial tree refuses to read or write
//! a leaf the witness did not prove. So a host that leaves an account out cannot make the
//! enclave treat it as empty.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::hash::{keccak, H256};
use crate::smt::{fold, Smt};
use crate::state::{account_hash, market_hash, Account, Market};

pub const ACCOUNT_DEPTH: u8 = 32;
pub const MARKET_DEPTH: u8 = 16;

pub fn state_root(accounts_root: H256, markets_root: H256) -> H256 {
    keccak(&[&accounts_root.0, &markets_root.0])
}

/// A leaf the store cannot see: the witness did not prove it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unproven {
    Account(u64),
    Market(u32),
}

impl std::fmt::Display for Unproven {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Account(user_id) => write!(f, "account {user_id} is not in the witness"),
            Self::Market(market_id) => write!(f, "market {market_id} is not in the witness"),
        }
    }
}

/// Where the STF reads and writes state. `Ok(None)` is an empty slot; `Err` is a slot
/// this store does not know.
pub trait StateStore {
    fn account(&mut self, user_id: u64) -> Result<Option<Account>, Unproven>;
    fn set_account(&mut self, user_id: u64, account: Account) -> Result<(), Unproven>;
    fn market(&mut self, market_id: u32) -> Result<Option<Market>, Unproven>;
    fn set_market(&mut self, market_id: u32, market: Market) -> Result<(), Unproven>;
    fn state_root(&self) -> H256;
}

/// Leaves and the two trees over them. Shared by both stores.
#[derive(Clone, Debug)]
struct Trees {
    accounts: Smt,
    markets: Smt,
    account_leaves: BTreeMap<u64, Account>,
    market_leaves: BTreeMap<u32, Market>,
}

impl Trees {
    fn new() -> Self {
        Self {
            accounts: Smt::new(ACCOUNT_DEPTH),
            markets: Smt::new(MARKET_DEPTH),
            account_leaves: BTreeMap::new(),
            market_leaves: BTreeMap::new(),
        }
    }

    fn root(&self) -> H256 {
        state_root(self.accounts.root(), self.markets.root())
    }

    fn write_account(&mut self, user_id: u64, account: Account) {
        self.accounts.set(user_id, account.leaf_hash());
        self.account_leaves.insert(user_id, account);
    }

    fn write_market(&mut self, market_id: u32, market: Market) {
        self.markets.set(u64::from(market_id), market.leaf_hash());
        self.market_leaves.insert(market_id, market);
    }
}

/// The host's canonical state: every leaf.
#[derive(Clone, Debug)]
pub struct StateTree {
    trees: Trees,
}

impl Default for StateTree {
    fn default() -> Self {
        Self::new()
    }
}

impl StateTree {
    pub fn new() -> Self {
        Self {
            trees: Trees::new(),
        }
    }

    pub fn accounts(&self) -> &BTreeMap<u64, Account> {
        &self.trees.account_leaves
    }

    pub fn markets(&self) -> &BTreeMap<u32, Market> {
        &self.trees.market_leaves
    }

    /// The leaves at `accounts` and `markets`, each with its Merkle proof under this
    /// tree's root.
    pub fn witness(&self, accounts: &BTreeSet<u64>, markets: &BTreeSet<u32>) -> Witness {
        Witness {
            accounts_root: self.trees.accounts.root(),
            markets_root: self.trees.markets.root(),
            accounts: accounts
                .iter()
                .map(|&user_id| AccountProof {
                    user_id,
                    leaf: self.trees.account_leaves.get(&user_id).cloned(),
                    proof: self.trees.accounts.proof(user_id),
                })
                .collect(),
            markets: markets
                .iter()
                .map(|&market_id| MarketProof {
                    market_id,
                    leaf: self.trees.market_leaves.get(&market_id).cloned(),
                    proof: self.trees.markets.proof(u64::from(market_id)),
                })
                .collect(),
        }
    }
}

impl StateStore for StateTree {
    fn account(&mut self, user_id: u64) -> Result<Option<Account>, Unproven> {
        Ok(self.trees.account_leaves.get(&user_id).cloned())
    }

    fn set_account(&mut self, user_id: u64, account: Account) -> Result<(), Unproven> {
        self.trees.write_account(user_id, account);
        Ok(())
    }

    fn market(&mut self, market_id: u32) -> Result<Option<Market>, Unproven> {
        Ok(self.trees.market_leaves.get(&market_id).cloned())
    }

    fn set_market(&mut self, market_id: u32, market: Market) -> Result<(), Unproven> {
        self.trees.write_market(market_id, market);
        Ok(())
    }

    fn state_root(&self) -> H256 {
        self.trees.root()
    }
}

/// What the host sends with a block: the leaves the block touches, each proven under
/// the previous state root. An empty slot (`leaf: None`) is proven too.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Witness {
    pub accounts_root: H256,
    pub markets_root: H256,
    pub accounts: Vec<AccountProof>,
    pub markets: Vec<MarketProof>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountProof {
    pub user_id: u64,
    pub leaf: Option<Account>,
    pub proof: Vec<H256>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketProof {
    pub market_id: u32,
    pub leaf: Option<Market>,
    pub proof: Vec<H256>,
}

/// Why a witness was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WitnessError {
    /// `keccak(accounts_root ‖ markets_root)` is not the previous state root.
    Subroots {
        folded: H256,
        prev_root: H256,
    },
    /// This account's leaf and proof do not fold to `accounts_root`.
    Account {
        user_id: u64,
    },
    Market {
        market_id: u32,
    },
    /// A proof with the wrong number of siblings, or a key outside the tree.
    Shape {
        what: String,
    },
}

impl std::fmt::Display for WitnessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Subroots { folded, prev_root } => write!(
                f,
                "subroots fold to {folded}, not the previous state root {prev_root}"
            ),
            Self::Account { user_id } => write!(
                f,
                "account {user_id}'s leaf does not fold to the previous accounts root"
            ),
            Self::Market { market_id } => write!(
                f,
                "market {market_id}'s leaf does not fold to the previous markets root"
            ),
            Self::Shape { what } => write!(f, "malformed witness: {what}"),
        }
    }
}

/// The enclave's state for one block: the proven leaves, nothing else.
#[derive(Clone, Debug)]
pub struct PartialTree {
    trees: Trees,
    proven_accounts: BTreeSet<u64>,
    proven_markets: BTreeSet<u32>,
}

impl PartialTree {
    /// Check every proof in `witness` against `prev_root`, then build a partial tree from
    /// them. Nothing the host claims is taken on trust: a leaf is usable only once its
    /// proof folds to the root the chain already committed.
    pub fn from_witness(witness: &Witness, prev_root: H256) -> Result<Self, WitnessError> {
        verify_witness(witness, prev_root)?;
        Ok(plant_witness(witness))
    }
}

fn verify_witness(witness: &Witness, prev_root: H256) -> Result<(), WitnessError> {
    let folded = state_root(witness.accounts_root, witness.markets_root);
    if folded != prev_root {
        return Err(WitnessError::Subroots { folded, prev_root });
    }
    witness.accounts.iter().try_for_each(|entry| {
        verify_shape(entry.user_id, &entry.proof, ACCOUNT_DEPTH)?;
        let leaf_hash = account_hash(entry.leaf.as_ref());
        if fold(entry.user_id, leaf_hash, &entry.proof) != witness.accounts_root {
            return Err(WitnessError::Account {
                user_id: entry.user_id,
            });
        }
        Ok(())
    })?;
    witness.markets.iter().try_for_each(|entry| {
        let key = u64::from(entry.market_id);
        verify_shape(key, &entry.proof, MARKET_DEPTH)?;
        let leaf_hash = market_hash(entry.leaf.as_ref());
        if fold(key, leaf_hash, &entry.proof) != witness.markets_root {
            return Err(WitnessError::Market {
                market_id: entry.market_id,
            });
        }
        Ok(())
    })
}

fn verify_shape(key: u64, proof: &[H256], depth: u8) -> Result<(), WitnessError> {
    if proof.len() != usize::from(depth) {
        return Err(WitnessError::Shape {
            what: format!(
                "proof of {} siblings for a tree of depth {depth}",
                proof.len()
            ),
        });
    }
    if !Smt::new(depth).holds(key) {
        return Err(WitnessError::Shape {
            what: format!("key {key} is outside a tree of depth {depth}"),
        });
    }
    Ok(())
}

fn plant_witness(witness: &Witness) -> PartialTree {
    let mut trees = Trees {
        accounts: Smt::with_root(ACCOUNT_DEPTH, witness.accounts_root),
        markets: Smt::with_root(MARKET_DEPTH, witness.markets_root),
        account_leaves: BTreeMap::new(),
        market_leaves: BTreeMap::new(),
    };
    witness.accounts.iter().for_each(|entry| {
        let leaf_hash = account_hash(entry.leaf.as_ref());
        trees.accounts.plant(entry.user_id, leaf_hash, &entry.proof);
        if let Some(leaf) = &entry.leaf {
            trees.account_leaves.insert(entry.user_id, leaf.clone());
        }
    });
    witness.markets.iter().for_each(|entry| {
        let leaf_hash = market_hash(entry.leaf.as_ref());
        trees
            .markets
            .plant(u64::from(entry.market_id), leaf_hash, &entry.proof);
        if let Some(leaf) = &entry.leaf {
            trees.market_leaves.insert(entry.market_id, leaf.clone());
        }
    });
    PartialTree {
        trees,
        proven_accounts: witness.accounts.iter().map(|entry| entry.user_id).collect(),
        proven_markets: witness
            .markets
            .iter()
            .map(|entry| entry.market_id)
            .collect(),
    }
}

impl StateStore for PartialTree {
    fn account(&mut self, user_id: u64) -> Result<Option<Account>, Unproven> {
        if !self.proven_accounts.contains(&user_id) {
            return Err(Unproven::Account(user_id));
        }
        Ok(self.trees.account_leaves.get(&user_id).cloned())
    }

    fn set_account(&mut self, user_id: u64, account: Account) -> Result<(), Unproven> {
        if !self.proven_accounts.contains(&user_id) {
            return Err(Unproven::Account(user_id));
        }
        self.trees.write_account(user_id, account);
        Ok(())
    }

    fn market(&mut self, market_id: u32) -> Result<Option<Market>, Unproven> {
        if !self.proven_markets.contains(&market_id) {
            return Err(Unproven::Market(market_id));
        }
        Ok(self.trees.market_leaves.get(&market_id).cloned())
    }

    fn set_market(&mut self, market_id: u32, market: Market) -> Result<(), Unproven> {
        if !self.proven_markets.contains(&market_id) {
            return Err(Unproven::Market(market_id));
        }
        self.trees.write_market(market_id, market);
        Ok(())
    }

    fn state_root(&self) -> H256 {
        self.trees.root()
    }
}

/// A store that records which leaves the STF touched. The host runs a block through it
/// to learn what the witness must contain.
pub struct Recorder<'a, S> {
    pub inner: &'a mut S,
    pub accounts: BTreeSet<u64>,
    pub markets: BTreeSet<u32>,
}

impl<'a, S: StateStore> Recorder<'a, S> {
    pub fn new(inner: &'a mut S) -> Self {
        Self {
            inner,
            accounts: BTreeSet::new(),
            markets: BTreeSet::new(),
        }
    }
}

impl<S: StateStore> StateStore for Recorder<'_, S> {
    fn account(&mut self, user_id: u64) -> Result<Option<Account>, Unproven> {
        self.accounts.insert(user_id);
        self.inner.account(user_id)
    }

    fn set_account(&mut self, user_id: u64, account: Account) -> Result<(), Unproven> {
        self.accounts.insert(user_id);
        self.inner.set_account(user_id, account)
    }

    fn market(&mut self, market_id: u32) -> Result<Option<Market>, Unproven> {
        self.markets.insert(market_id);
        self.inner.market(market_id)
    }

    fn set_market(&mut self, market_id: u32, market: Market) -> Result<(), Unproven> {
        self.markets.insert(market_id);
        self.inner.set_market(market_id, market)
    }

    fn state_root(&self) -> H256 {
        self.inner.state_root()
    }
}
