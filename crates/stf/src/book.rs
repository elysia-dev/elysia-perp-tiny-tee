//! Orders: matching, settlement, cancels.
//!
//! The rules, all of them:
//!
//! - Placing an order locks its margin up front: `price × size × imf_bps / 10_000`.
//!   An account without that much `available` is refused.
//! - The order fills against the best price on the other side while prices cross, at the
//!   resting (maker) order's price. Earlier orders at a price fill first.
//! - An order never fills against its owner's own resting order: that resting order is
//!   cancelled instead (self-trade prevention).
//! - A fill moves the order's locked margin into the position. A fill that reduces a
//!   position releases that part of the position's margin and realizes PnL into
//!   `available`.
//! - Whatever is left rests (GTC) or is dropped and unlocked (IOC).
//!
//! An order is all-or-nothing: if any step refuses, nothing it did is written.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::state::{Account, Market, Position, RestingOrder, Side, TimeInForce};
use crate::tree::{StateStore, Unproven};

const BPS: u128 = 10_000;

/// A rule the order broke. The sequencer reports it as "refused"; the block is fine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    InsufficientMargin {
        required: u64,
        available: u64,
    },
    LossExceedsCollateral {
        user_id: u64,
        loss: u64,
        collateral: u64,
    },
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InsufficientMargin {
                required,
                available,
            } => write!(
                f,
                "insufficient margin: required {required}, available {available}"
            ),
            Self::LossExceedsCollateral {
                user_id,
                loss,
                collateral,
            } => write!(
                f,
                "user {user_id}'s loss {loss} exceeds its collateral {collateral}"
            ),
        }
    }
}

/// A tx the STF cannot apply at all. Any of these refuses the whole block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TxError {
    Unproven(Unproven),
    UnknownMarket(u32),
    UnknownAccount(u64),
    UnknownOrder(u64),
    DuplicateOrder(u64),
    NotOwner {
        order_id: u64,
        user_id: u64,
    },
    BadImf(u32),
    BadOrder(u64),
    Overflow,
    /// A resting order whose owner has no account, or locked more than its owner holds.
    BrokenBook,
    /// The sequencer's verdict on an order differs from the STF's.
    Verdict {
        order_id: u64,
        sequencer_rejected: bool,
        chain_refusal: Option<Refusal>,
    },
}

impl From<Unproven> for TxError {
    fn from(unproven: Unproven) -> Self {
        Self::Unproven(unproven)
    }
}

impl std::fmt::Display for TxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unproven(what) => write!(f, "{what}"),
            Self::UnknownMarket(id) => write!(f, "market {id} does not exist"),
            Self::UnknownAccount(id) => write!(f, "user {id} has no account"),
            Self::UnknownOrder(id) => write!(f, "order {id} is not on the book"),
            Self::DuplicateOrder(id) => write!(f, "order {id} is already on the book"),
            Self::NotOwner { order_id, user_id } => {
                write!(f, "order {order_id} does not belong to user {user_id}")
            }
            Self::BadImf(bps) => write!(f, "imf {bps} bps is outside 1..=10000"),
            Self::BadOrder(id) => write!(f, "order {id} has a zero price or size"),
            Self::Overflow => write!(f, "arithmetic overflow"),
            Self::BrokenBook => write!(f, "the order book disagrees with the accounts"),
            Self::Verdict {
                order_id,
                sequencer_rejected,
                chain_refusal,
            } => {
                let sequencer = if *sequencer_rejected {
                    "rejected"
                } else {
                    "accepted"
                };
                match chain_refusal {
                    Some(why) => write!(
                        f,
                        "order {order_id}: the sequencer {sequencer} it, the chain refused it ({why})"
                    ),
                    None => write!(
                        f,
                        "order {order_id}: the sequencer {sequencer} it, the chain accepted it"
                    ),
                }
            }
        }
    }
}

/// Why an order stopped.
pub enum Halt {
    Refused(Refusal),
    Error(TxError),
}

impl From<TxError> for Halt {
    fn from(error: TxError) -> Self {
        Self::Error(error)
    }
}

impl From<Unproven> for Halt {
    fn from(unproven: Unproven) -> Self {
        Self::Error(TxError::Unproven(unproven))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrderRequest {
    pub order_id: u64,
    pub user_id: u64,
    pub market_id: u32,
    pub side: Side,
    pub price: u64,
    pub size: u64,
    pub tif: TimeInForce,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fill {
    pub maker_order_id: u64,
    pub maker_user_id: u64,
    pub price: u64,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placed {
    pub fills: Vec<Fill>,
    pub rested: u64,
    pub dropped: u64,
    /// The owner's own resting orders this order would have crossed.
    pub self_trade_cancelled: Vec<u64>,
}

pub fn margin_for(price: u64, size: u64, imf_bps: u32) -> Result<u64, TxError> {
    let notional = u128::from(price) * u128::from(size);
    let margin = (notional * u128::from(imf_bps)).div_ceil(BPS);
    u64::try_from(margin).map_err(|_| TxError::Overflow)
}

fn mul_div(value: u64, numerator: u64, denominator: u64) -> Result<u64, TxError> {
    if denominator == 0 {
        return Err(TxError::Overflow);
    }
    let scaled = u128::from(value) * u128::from(numerator) / u128::from(denominator);
    u64::try_from(scaled).map_err(|_| TxError::Overflow)
}

fn opposite(side: Side) -> Side {
    match side {
        Side::Buy => Side::Sell,
        Side::Sell => Side::Buy,
    }
}

fn crosses(side: Side, limit: u64, resting: u64) -> bool {
    match side {
        Side::Buy => resting <= limit,
        Side::Sell => resting >= limit,
    }
}

/// The accounts an order touches, loaded once and written back together at the end.
struct Touched<'s, S> {
    store: &'s mut S,
    accounts: BTreeMap<u64, Account>,
}

impl<S: StateStore> Touched<'_, S> {
    fn get(&mut self, user_id: u64) -> Result<&mut Account, Halt> {
        if !self.accounts.contains_key(&user_id) {
            let account = self.store.account(user_id)?.ok_or(TxError::BrokenBook)?;
            self.accounts.insert(user_id, account);
        }
        self.accounts
            .get_mut(&user_id)
            .ok_or(Halt::Error(TxError::BrokenBook))
    }
}

fn verify_order(market: &Market, request: &OrderRequest) -> Result<(), TxError> {
    if request.price == 0 || request.size == 0 {
        return Err(TxError::BadOrder(request.order_id));
    }
    if market.has_order(request.order_id) {
        return Err(TxError::DuplicateOrder(request.order_id));
    }
    Ok(())
}

pub fn place<S: StateStore>(store: &mut S, request: &OrderRequest) -> Result<Placed, Halt> {
    let mut market = store
        .market(request.market_id)?
        .ok_or(TxError::UnknownMarket(request.market_id))?;
    let taker = store
        .account(request.user_id)?
        .ok_or(TxError::UnknownAccount(request.user_id))?;
    verify_order(&market, request)?;

    let required = margin_for(request.price, request.size, market.imf_bps)?;
    if taker.available < required {
        return Err(Halt::Refused(Refusal::InsufficientMargin {
            required,
            available: taker.available,
        }));
    }

    let mut touched = Touched {
        store,
        accounts: BTreeMap::from([(request.user_id, taker)]),
    };
    lock(touched.get(request.user_id)?, required)?;
    let mut taker_order = RestingOrder {
        order_id: request.order_id,
        user_id: request.user_id,
        price: request.price,
        size: request.size,
        locked: required,
    };
    let (fills, self_trade_cancelled) =
        match_order(&mut touched, &mut market, request, &mut taker_order)?;

    let left = taker_order.size;
    let (rested, dropped) = match (left, request.tif) {
        (0, _) => (0, 0),
        (_, TimeInForce::Gtc) => {
            market.rest(request.side, taker_order);
            (left, 0)
        }
        (_, TimeInForce::Ioc) => {
            unlock(touched.get(request.user_id)?, taker_order.locked)?;
            (0, left)
        }
    };

    let Touched { store, accounts } = touched;
    accounts
        .into_iter()
        .try_for_each(|(user_id, account)| store.set_account(user_id, account))?;
    store.set_market(request.market_id, market)?;
    Ok(Placed {
        fills,
        rested,
        dropped,
        self_trade_cancelled,
    })
}

fn match_order<S: StateStore>(
    touched: &mut Touched<'_, S>,
    market: &mut Market,
    request: &OrderRequest,
    taker_order: &mut RestingOrder,
) -> Result<(Vec<Fill>, Vec<u64>), Halt> {
    let maker_side = opposite(request.side);
    let mut fills = Vec::new();
    let mut self_trade_cancelled = Vec::new();
    while taker_order.size > 0 {
        let Some(&maker) = market.book(maker_side).first() else {
            break;
        };
        if !crosses(request.side, request.price, maker.price) {
            break;
        }
        market.book_mut(maker_side).remove(0);
        if maker.user_id == request.user_id {
            unlock(touched.get(maker.user_id)?, maker.locked)?;
            self_trade_cancelled.push(maker.order_id);
            continue;
        }
        let size = taker_order.size.min(maker.size);
        let mut maker_left = maker;
        let taker_release = take(taker_order, size)?;
        let maker_release = take(&mut maker_left, size)?;
        let (market_id, price) = (request.market_id, maker.price);
        settle(
            touched.get(request.user_id)?,
            request.user_id,
            market_id,
            request.side,
            size,
            price,
            taker_release,
        )?;
        settle(
            touched.get(maker.user_id)?,
            maker.user_id,
            market_id,
            maker_side,
            size,
            price,
            maker_release,
        )?;
        fills.push(Fill {
            maker_order_id: maker.order_id,
            maker_user_id: maker.user_id,
            price,
            size,
        });
        if maker_left.size > 0 {
            market.book_mut(maker_side).insert(0, maker_left);
        }
    }
    Ok((fills, self_trade_cancelled))
}

fn lock(account: &mut Account, amount: u64) -> Result<(), TxError> {
    account.available = account
        .available
        .checked_sub(amount)
        .ok_or(TxError::Overflow)?;
    account.locked = account
        .locked
        .checked_add(amount)
        .ok_or(TxError::Overflow)?;
    Ok(())
}

fn unlock(account: &mut Account, amount: u64) -> Result<(), TxError> {
    account.locked = account
        .locked
        .checked_sub(amount)
        .ok_or(TxError::BrokenBook)?;
    account.available = account
        .available
        .checked_add(amount)
        .ok_or(TxError::Overflow)?;
    Ok(())
}

/// Fill `size` of `order`, returning the share of its locked margin that fill releases.
/// The last fill releases everything left, so rounding never strands margin.
fn take(order: &mut RestingOrder, size: u64) -> Result<u64, TxError> {
    let release = if size == order.size {
        order.locked
    } else {
        mul_div(order.locked, size, order.size)?
    };
    order.locked -= release;
    order.size -= size;
    Ok(release)
}

/// Apply one fill to one side's account. `released` is the order margin this fill frees.
fn settle(
    account: &mut Account,
    user_id: u64,
    market_id: u32,
    side: Side,
    size: u64,
    price: u64,
    released: u64,
) -> Result<(), Halt> {
    account.locked = account
        .locked
        .checked_sub(released)
        .ok_or(TxError::BrokenBook)?;
    let position = account
        .positions
        .get(&market_id)
        .copied()
        .unwrap_or_default();
    let direction: i64 = match side {
        Side::Buy => 1,
        Side::Sell => -1,
    };
    let open_size = position.size.unsigned_abs();
    let closing = if position.size.signum() == -direction {
        open_size.min(size)
    } else {
        0
    };
    let opening = size - closing;

    // The part of this fill that closes the position: its margin comes back, with PnL.
    let release_close = mul_div(released, closing, size)?;
    let release_open = released - release_close;
    let (entry_part, margin_part) = if closing == 0 {
        (0, 0)
    } else if closing == open_size {
        (position.entry_notional, position.margin)
    } else {
        (
            mul_div(position.entry_notional, closing, open_size)?,
            mul_div(position.margin, closing, open_size)?,
        )
    };
    let exit_notional = i128::from(price) * i128::from(closing);
    let pnl = if position.size > 0 {
        exit_notional - i128::from(entry_part)
    } else {
        i128::from(entry_part) - exit_notional
    };
    let collateral =
        i128::from(account.available) + i128::from(margin_part) + i128::from(release_close);
    let credited = collateral + pnl;
    if credited < 0 {
        return Err(Halt::Refused(Refusal::LossExceedsCollateral {
            user_id,
            loss: u64::try_from(-pnl).map_err(|_| TxError::Overflow)?,
            collateral: u64::try_from(collateral).map_err(|_| TxError::Overflow)?,
        }));
    }
    account.available = u64::try_from(credited).map_err(|_| TxError::Overflow)?;

    // The part that opens (or flips) it: the order's margin becomes position margin.
    let signed_size = i64::try_from(size).map_err(|_| TxError::Overflow)?;
    let opening_notional = price.checked_mul(opening).ok_or(TxError::Overflow)?;
    let next = Position {
        size: position
            .size
            .checked_add(direction * signed_size)
            .ok_or(TxError::Overflow)?,
        entry_notional: (position.entry_notional - entry_part)
            .checked_add(opening_notional)
            .ok_or(TxError::Overflow)?,
        margin: (position.margin - margin_part)
            .checked_add(release_open)
            .ok_or(TxError::Overflow)?,
    };
    if next == Position::default() {
        account.positions.remove(&market_id);
    } else {
        account.positions.insert(market_id, next);
    }
    Ok(())
}

pub fn cancel<S: StateStore>(
    store: &mut S,
    order_id: u64,
    user_id: u64,
    market_id: u32,
) -> Result<u64, TxError> {
    let mut market = store
        .market(market_id)?
        .ok_or(TxError::UnknownMarket(market_id))?;
    let side = [Side::Buy, Side::Sell]
        .into_iter()
        .find(|side| market.book(*side).iter().any(|o| o.order_id == order_id))
        .ok_or(TxError::UnknownOrder(order_id))?;
    let book = market.book_mut(side);
    let at = book
        .iter()
        .position(|o| o.order_id == order_id)
        .ok_or(TxError::UnknownOrder(order_id))?;
    if book[at].user_id != user_id {
        return Err(TxError::NotOwner { order_id, user_id });
    }
    let order = book.remove(at);
    let mut account = store.account(user_id)?.ok_or(TxError::BrokenBook)?;
    unlock(&mut account, order.locked)?;
    store.set_account(user_id, account)?;
    store.set_market(market_id, market)?;
    Ok(order.locked)
}
