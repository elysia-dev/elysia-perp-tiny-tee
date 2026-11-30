//! Play a scenario: sequence → prepare → (evil?) → enclave → (evil?) → verifier → advance.

use protocol::{Reply, Request, SealedReply};
use stf::{Account, Market, StateTree, TxEffect, H256};

use crate::chain::{HostChain, Prepared};
use crate::client::EnclaveClient;
use crate::scenario::{Evil, Scenario};
use crate::verifier::Verifier;

/// The root evil_try_3 swaps in after signing: any value other than the signed one.
pub const TAMPERED_ROOT: &str =
    "0x1234567890123456789012345678901234567890123456789012345678967890";

/// How a run ended.
pub enum Ending {
    /// Every block was signed and accepted.
    Completed { blocks: u64, root: H256 },
    /// The evil try was stopped.
    Blocked { by: &'static str, reason: String },
    /// The evil try got through. This would be a bug.
    NotBlocked,
}

pub fn run(scenario: &Scenario, client: &mut EnclaveClient) -> Result<Ending, String> {
    let enclave = match call(client, &Request::Address)? {
        Ok(Reply::Address(address)) => address,
        other => return Err(format!("unexpected reply to Address: {other:?}")),
    };
    let mut chain = HostChain::new();
    let mut verifier = Verifier::new(scenario.domain, enclave, chain.head());
    println!("[setup] enclave key {enclave} registered with the verifier (L1 `setEnclave`)");
    match call(client, &Request::Genesis(scenario.domain))? {
        Ok(_) => println!(
            "[setup] domain fixed in the enclave: chain {} contract {}",
            scenario.domain.chain_id, scenario.domain.contract
        ),
        Err(message) => println!("[setup] enclave kept its domain: {message}"),
    }
    println!("[setup] genesis root {}", chain.head().state_root);

    for spec in &scenario.blocks {
        let number = chain.head().block_number + 1;
        let evil = scenario.evil.as_ref().filter(|evil| evil.block() == number);
        println!();
        println!(
            "── block {number} {}",
            spec.note
                .as_deref()
                .map(|note| format!("· {note} "))
                .unwrap_or_default()
        );
        let txs = chain.sequence(spec.txs.clone())?;
        let mut prepared = chain.prepare(txs).map_err(|e| format!("host STF: {e}"))?;
        print_effects(&prepared);
        println!(
            "  host     witness: {} account(s), {} market(s) · claimed root {}",
            prepared.frame.witness.accounts.len(),
            prepared.frame.witness.markets.len(),
            prepared.frame.claimed_root.short()
        );

        if let Some(evil) = evil {
            println!("  [evil]   {}", evil.describe());
            tamper_frame(evil, &mut prepared)?;
        }

        let mut sealed = match call(client, &Request::Block(prepared.frame.clone()))? {
            Ok(Reply::Sealed(sealed)) => sealed,
            Ok(other) => return Err(format!("unexpected reply to Block: {other:?}")),
            Err(reason) => {
                println!("  enclave  REFUSED: {reason}");
                return Ok(match evil {
                    Some(_) => Ending::Blocked {
                        by: "enclave",
                        reason,
                    },
                    None => return Err(format!("the enclave refused an honest block: {reason}")),
                });
            }
        };
        println!(
            "  enclave  re-executed on the witness → root {} ✓ · signed journal {} as {}",
            sealed.new_state_root.short(),
            sealed.journal.short(),
            sealed.signer
        );

        if let Some(Evil::TamperSignedRoot { .. }) = evil {
            sealed.new_state_root = TAMPERED_ROOT.parse().expect("a 32-byte hex literal");
            println!(
                "  [evil]   submitting with new_state_root {}",
                sealed.new_state_root.short()
            );
        }

        if let Err(reason) = verifier.submit(&prepared.frame.header, &prepared.frame.txs, &sealed) {
            println!("  verifier REFUSED: {reason}");
            return Ok(match evil {
                Some(_) => Ending::Blocked {
                    by: "verifier",
                    reason,
                },
                None => return Err(format!("the verifier refused an honest block: {reason}")),
            });
        }
        print_verified(&sealed);
        if evil.is_some() {
            return Ok(Ending::NotBlocked);
        }

        let (accounts, markets) = (prepared.accounts.clone(), prepared.markets.clone());
        chain.advance(prepared);
        print_state(chain.tree(), &accounts, &markets);
    }
    Ok(Ending::Completed {
        blocks: chain.head().block_number,
        root: chain.head().state_root,
    })
}

fn call(client: &mut EnclaveClient, request: &Request) -> Result<Result<Reply, String>, String> {
    client.call(request)
}

fn tamper_frame(evil: &Evil, prepared: &mut Prepared) -> Result<(), String> {
    match evil {
        Evil::InflateWitnessBalance {
            user_id, available, ..
        } => {
            let entry = prepared
                .frame
                .witness
                .accounts
                .iter_mut()
                .find(|entry| entry.user_id == *user_id)
                .ok_or_else(|| {
                    format!("evil try: user {user_id} is not in this block's witness")
                })?;
            let leaf = entry.leaf.get_or_insert_with(Account::default);
            leaf.available = *available;
            Ok(())
        }
        Evil::ClaimRefusedOrderAccepted { order_id, .. } => {
            let flipped = prepared.frame.txs.iter_mut().find_map(|tx| match tx {
                stf::L2Tx::PlaceOrder {
                    order_id: id,
                    rejected,
                    ..
                } if id == order_id => Some(rejected),
                _ => None,
            });
            match flipped {
                Some(rejected) if *rejected => {
                    *rejected = false;
                    Ok(())
                }
                Some(_) => Err(format!(
                    "evil try: order {order_id} was not refused to begin with"
                )),
                None => Err(format!("evil try: order {order_id} is not in this block")),
            }
        }
        Evil::TamperSignedRoot { .. } => Ok(()),
    }
}

fn print_effects(prepared: &Prepared) {
    prepared.outcome.effects.iter().for_each(|effect| match effect {
        TxEffect::MarketSet { market_id, imf_bps } => println!(
            "  tx       SetMarket {market_id}: initial margin {}.{:02}% (max {}x)",
            imf_bps / 100,
            imf_bps % 100,
            10_000 / imf_bps
        ),
        TxEffect::Deposited { user_id, amount } => {
            println!("  tx       Deposit user {user_id} +{amount}")
        }
        TxEffect::Placed { order_id, placed } => {
            let fills: Vec<String> = placed
                .fills
                .iter()
                .map(|fill| {
                    format!(
                        "{} @ {} vs #{} (user {})",
                        fill.size, fill.price, fill.maker_order_id, fill.maker_user_id
                    )
                })
                .collect();
            let fills = if fills.is_empty() {
                "no fill".to_string()
            } else {
                format!("filled {}", fills.join(", "))
            };
            let rest = match (placed.rested, placed.dropped) {
                (0, 0) => String::new(),
                (rested, 0) => format!(", {rested} resting"),
                (_, dropped) => format!(", {dropped} dropped (IOC)"),
            };
            println!("  tx       PlaceOrder #{order_id}: {fills}{rest}");
        }
        TxEffect::Refused { order_id, refusal } => {
            println!("  tx       PlaceOrder #{order_id}: refused ({refusal}) — journaled as rejected")
        }
        TxEffect::Cancelled { order_id, unlocked } => {
            println!("  tx       CancelOrder #{order_id}: unlocked {unlocked}")
        }
    });
}

fn print_verified(sealed: &SealedReply) {
    println!(
        "  verifier journal rebuilt from public values · ecrecover = registered enclave · prev root links ✓ block {} accepted",
        sealed.block_number
    );
}

fn print_state(
    tree: &StateTree,
    accounts: &std::collections::BTreeSet<u64>,
    markets: &std::collections::BTreeSet<u32>,
) {
    accounts.iter().for_each(|user_id| {
        if let Some(account) = tree.accounts().get(user_id) {
            println!("  state    user {user_id}: {}", describe_account(account));
        }
    });
    markets.iter().for_each(|market_id| {
        if let Some(market) = tree.markets().get(market_id) {
            println!(
                "  state    market {market_id} book: {}",
                describe_book(market)
            );
        }
    });
}

fn describe_account(account: &Account) -> String {
    let positions: Vec<String> = account
        .positions
        .iter()
        .map(|(market_id, position)| {
            let side = if position.size > 0 { "long" } else { "short" };
            let size = position.size.unsigned_abs();
            format!(
                "{side} {size} @ {} on market {market_id} (margin {})",
                position.entry_notional / size.max(1),
                position.margin
            )
        })
        .collect();
    let positions = if positions.is_empty() {
        String::new()
    } else {
        format!(" · {}", positions.join(", "))
    };
    format!(
        "available {} · locked {}{positions}",
        account.available, account.locked
    )
}

fn describe_book(market: &Market) -> String {
    let side = |orders: &[stf::RestingOrder]| -> String {
        if orders.is_empty() {
            return "—".into();
        }
        orders
            .iter()
            .map(|order| {
                format!(
                    "#{} {}@{} (user {})",
                    order.order_id, order.size, order.price, order.user_id
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "bids [{}] asks [{}]",
        side(&market.bids),
        side(&market.asks)
    )
}
