//! The leaves of the state tree and the bytes each one hashes from.
//!
//! Amounts are whole quote units (think "USD"), sizes whole contracts. No floats anywhere:
//! a leaf has to hash to the same bytes on every machine that replays the chain.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::hash::{keccak, H256};

/// One user's leaf in the account tree.
///
/// `available + locked + Σ position.margin` is everything the account owns. `locked`
/// backs its resting orders, `margin` backs its open positions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub available: u64,
    pub locked: u64,
    pub positions: BTreeMap<u32, Position>,
}

/// A perpetual position. `size > 0` is long, `size < 0` short.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub size: i64,
    /// Σ price × size over the contracts still open: the average entry is this / |size|.
    pub entry_notional: u64,
    pub margin: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Buy,
    Sell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeInForce {
    /// Whatever does not fill rests on the order book.
    Gtc,
    /// Whatever does not fill is dropped.
    Ioc,
}

/// An order resting on a market's order book, with the margin it locked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestingOrder {
    pub order_id: u64,
    pub user_id: u64,
    pub price: u64,
    pub size: u64,
    pub locked: u64,
}

/// One market's leaf: its margin rule and its whole order book.
///
/// Bids are best (highest) price first, asks best (lowest) first; equal prices keep
/// arrival order. Keeping the book in the leaf is what lets an enclave with no state
/// match an order: the witness hands it the book, proven against the previous root.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Market {
    /// Initial margin in basis points of notional: 1000 = 10%, i.e. up to 10× leverage.
    pub imf_bps: u32,
    pub bids: Vec<RestingOrder>,
    pub asks: Vec<RestingOrder>,
}

impl Account {
    pub fn leaf_hash(&self) -> H256 {
        let header = [self.available.to_be_bytes(), self.locked.to_be_bytes()].concat();
        let positions: Vec<u8> = self
            .positions
            .iter()
            .flat_map(|(market_id, position)| {
                [
                    market_id.to_be_bytes().to_vec(),
                    position.size.to_be_bytes().to_vec(),
                    position.entry_notional.to_be_bytes().to_vec(),
                    position.margin.to_be_bytes().to_vec(),
                ]
                .concat()
            })
            .collect();
        keccak(&[b"account", &header, &positions])
    }
}

impl Market {
    pub fn new(imf_bps: u32) -> Self {
        Self {
            imf_bps,
            bids: Vec::new(),
            asks: Vec::new(),
        }
    }

    pub fn leaf_hash(&self) -> H256 {
        let encode = |orders: &[RestingOrder]| -> Vec<u8> {
            let count = u32::try_from(orders.len()).unwrap_or(u32::MAX);
            let body: Vec<u8> = orders
                .iter()
                .flat_map(|order| {
                    [
                        order.order_id,
                        order.user_id,
                        order.price,
                        order.size,
                        order.locked,
                    ]
                    .into_iter()
                    .flat_map(u64::to_be_bytes)
                })
                .collect();
            [count.to_be_bytes().to_vec(), body].concat()
        };
        keccak(&[
            b"market",
            &self.imf_bps.to_be_bytes(),
            &encode(&self.bids),
            &encode(&self.asks),
        ])
    }

    pub fn book(&self, side: Side) -> &[RestingOrder] {
        match side {
            Side::Buy => &self.bids,
            Side::Sell => &self.asks,
        }
    }

    pub fn book_mut(&mut self, side: Side) -> &mut Vec<RestingOrder> {
        match side {
            Side::Buy => &mut self.bids,
            Side::Sell => &mut self.asks,
        }
    }

    pub fn has_order(&self, order_id: u64) -> bool {
        self.bids
            .iter()
            .chain(&self.asks)
            .any(|order| order.order_id == order_id)
    }

    /// Rest `order` on `side`, behind every order at an equal or better price.
    pub fn rest(&mut self, side: Side, order: RestingOrder) {
        let book = self.book_mut(side);
        let ahead = |resting: &RestingOrder| match side {
            Side::Buy => resting.price >= order.price,
            Side::Sell => resting.price <= order.price,
        };
        let at = book.iter().take_while(|resting| ahead(resting)).count();
        book.insert(at, order);
    }
}

/// An empty slot hashes to zero, so a user who never deposited costs nothing.
pub fn account_hash(account: Option<&Account>) -> H256 {
    account.map_or(H256::ZERO, Account::leaf_hash)
}

pub fn market_hash(market: Option<&Market>) -> H256 {
    market.map_or(H256::ZERO, Market::leaf_hash)
}
