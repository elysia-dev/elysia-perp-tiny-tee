//! Transactions, block headers, and the bytes they commit to.

use serde::{Deserialize, Serialize};

use crate::hash::{keccak, H256};
use crate::state::{Side, TimeInForce};

/// One L2 transaction. The sequencer (the exchange) decides which ones go into a block
/// and in what order; the STF decides what they do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum L2Tx {
    /// Open a market, or change its margin rule.
    SetMarket { market_id: u32, imf_bps: u32 },
    /// Credit a deposit that arrived on L1.
    Deposit { user_id: u64, amount: u64 },
    /// Match against the opposite side of the order book, then rest (GTC) or drop (IOC)
    /// what is left.
    ///
    /// `rejected` is the sequencer's verdict. A refused order still goes into the block
    /// (the exchange told the user "refused"), and the STF must reach the same verdict
    /// when it re-runs the order -- otherwise the block is refused. A tx carries no fill:
    /// fills are something the STF works out, never something it is told.
    PlaceOrder {
        order_id: u64,
        user_id: u64,
        market_id: u32,
        side: Side,
        price: u64,
        size: u64,
        tif: TimeInForce,
        #[serde(default)]
        rejected: bool,
    },
    /// Take the owner's resting order off the book and unlock its margin.
    CancelOrder {
        order_id: u64,
        user_id: u64,
        market_id: u32,
    },
}

impl L2Tx {
    /// The bytes this tx commits to. Fixed layout, no serde: a contract on L1 has to be
    /// able to rebuild them.
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::SetMarket { market_id, imf_bps } => [
                vec![0u8],
                market_id.to_be_bytes().to_vec(),
                imf_bps.to_be_bytes().to_vec(),
            ]
            .concat(),
            Self::Deposit { user_id, amount } => [
                vec![1u8],
                user_id.to_be_bytes().to_vec(),
                amount.to_be_bytes().to_vec(),
            ]
            .concat(),
            Self::PlaceOrder {
                order_id,
                user_id,
                market_id,
                side,
                price,
                size,
                tif,
                rejected,
            } => [
                vec![2u8],
                order_id.to_be_bytes().to_vec(),
                user_id.to_be_bytes().to_vec(),
                market_id.to_be_bytes().to_vec(),
                vec![
                    u8::from(*side == Side::Sell),
                    u8::from(*tif == TimeInForce::Ioc),
                    u8::from(*rejected),
                ],
                price.to_be_bytes().to_vec(),
                size.to_be_bytes().to_vec(),
            ]
            .concat(),
            Self::CancelOrder {
                order_id,
                user_id,
                market_id,
            } => [
                vec![3u8],
                order_id.to_be_bytes().to_vec(),
                user_id.to_be_bytes().to_vec(),
                market_id.to_be_bytes().to_vec(),
            ]
            .concat(),
        }
    }
}

/// keccak of every tx's bytes, length-prefixed, in block order.
pub fn txs_commitment(txs: &[L2Tx]) -> H256 {
    let body: Vec<u8> = txs
        .iter()
        .flat_map(|tx| {
            let bytes = tx.encode();
            let length = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
            [length.to_be_bytes().to_vec(), bytes].concat()
        })
        .collect();
    keccak(&[b"txs", &body])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockHeader {
    pub block_number: u64,
    pub prev_state_root: H256,
    pub timestamp: u64,
}

/// Where the chain stands after its last block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainHead {
    pub block_number: u64,
    pub state_root: H256,
}
