//! `execute_block`: the state transition function.
//!
//! Pure: no clock, no I/O, no randomness. Everything it reads is the store, the head,
//! the header and the txs, so anyone holding those reaches the same root.

use serde::{Deserialize, Serialize};

use crate::book::{self, Halt, OrderRequest, Placed, Refusal, TxError};
use crate::hash::H256;
use crate::state::Market;
use crate::tree::StateStore;
use crate::tx::{txs_commitment, BlockHeader, ChainHead, L2Tx};

/// What one tx did, for people to read. Not part of any commitment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TxEffect {
    MarketSet { market_id: u32, imf_bps: u32 },
    Deposited { user_id: u64, amount: u64 },
    Placed { order_id: u64, placed: Placed },
    Refused { order_id: u64, refusal: Refusal },
    Cancelled { order_id: u64, unlocked: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockOutcome {
    pub new_state_root: H256,
    pub txs_commitment: H256,
    pub effects: Vec<TxEffect>,
}

impl BlockOutcome {
    pub fn next_head(&self, header: &BlockHeader) -> ChainHead {
        ChainHead {
            block_number: header.block_number,
            state_root: self.new_state_root,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StfError {
    BlockNumber { expected: u64, got: u64 },
    PrevRoot { expected: H256, got: H256 },
    Tx { index: usize, error: TxError },
}

impl std::fmt::Display for StfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BlockNumber { expected, got } => {
                write!(f, "block number {got}, expected {expected}")
            }
            Self::PrevRoot { expected, got } => {
                write!(
                    f,
                    "header's prev root {got}, but the chain is at {expected}"
                )
            }
            Self::Tx { index, error } => write!(f, "tx {index}: {error}"),
        }
    }
}

/// Apply `txs` to `store` as block `header.block_number`. On `Err` the store may be part
/// way through the block: run it on a copy if you need the old state back.
pub fn execute_block<S: StateStore>(
    store: &mut S,
    head: &ChainHead,
    header: &BlockHeader,
    txs: &[L2Tx],
) -> Result<BlockOutcome, StfError> {
    verify_header(store, head, header)?;
    let effects = txs
        .iter()
        .enumerate()
        .map(|(index, tx)| apply_tx(store, tx).map_err(|error| StfError::Tx { index, error }))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(BlockOutcome {
        new_state_root: store.state_root(),
        txs_commitment: txs_commitment(txs),
        effects,
    })
}

fn verify_header<S: StateStore>(
    store: &S,
    head: &ChainHead,
    header: &BlockHeader,
) -> Result<(), StfError> {
    let expected = head.block_number.saturating_add(1);
    if header.block_number != expected {
        return Err(StfError::BlockNumber {
            expected,
            got: header.block_number,
        });
    }
    if header.prev_state_root != head.state_root || store.state_root() != head.state_root {
        return Err(StfError::PrevRoot {
            expected: head.state_root,
            got: header.prev_state_root,
        });
    }
    Ok(())
}

pub fn apply_tx<S: StateStore>(store: &mut S, tx: &L2Tx) -> Result<TxEffect, TxError> {
    match *tx {
        L2Tx::SetMarket { market_id, imf_bps } => set_market(store, market_id, imf_bps),
        L2Tx::Deposit { user_id, amount } => deposit(store, user_id, amount),
        L2Tx::PlaceOrder {
            order_id,
            user_id,
            market_id,
            side,
            price,
            size,
            tif,
            rejected,
        } => {
            let request = OrderRequest {
                order_id,
                user_id,
                market_id,
                side,
                price,
                size,
                tif,
            };
            match (book::place(store, &request), rejected) {
                (Ok(placed), false) => Ok(TxEffect::Placed { order_id, placed }),
                (Err(Halt::Refused(refusal)), true) => Ok(TxEffect::Refused { order_id, refusal }),
                (Ok(_), true) => Err(TxError::Verdict {
                    order_id,
                    sequencer_rejected: true,
                    chain_refusal: None,
                }),
                (Err(Halt::Refused(refusal)), false) => Err(TxError::Verdict {
                    order_id,
                    sequencer_rejected: false,
                    chain_refusal: Some(refusal),
                }),
                (Err(Halt::Error(error)), _) => Err(error),
            }
        }
        L2Tx::CancelOrder {
            order_id,
            user_id,
            market_id,
        } => book::cancel(store, order_id, user_id, market_id)
            .map(|unlocked| TxEffect::Cancelled { order_id, unlocked }),
    }
}

fn set_market<S: StateStore>(
    store: &mut S,
    market_id: u32,
    imf_bps: u32,
) -> Result<TxEffect, TxError> {
    if !(1..=10_000).contains(&imf_bps) {
        return Err(TxError::BadImf(imf_bps));
    }
    let market = store.market(market_id)?.map_or_else(
        || Market::new(imf_bps),
        |existing| Market {
            imf_bps,
            ..existing
        },
    );
    store.set_market(market_id, market)?;
    Ok(TxEffect::MarketSet { market_id, imf_bps })
}

fn deposit<S: StateStore>(store: &mut S, user_id: u64, amount: u64) -> Result<TxEffect, TxError> {
    let mut account = store.account(user_id)?.unwrap_or_default();
    account.available = account
        .available
        .checked_add(amount)
        .ok_or(TxError::Overflow)?;
    store.set_account(user_id, account)?;
    Ok(TxEffect::Deposited { user_id, amount })
}
