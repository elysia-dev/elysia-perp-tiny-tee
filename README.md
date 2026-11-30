# tiny-tee

English · [한국어](README.ko.md)

**tiny-tee is a tiny version of the TEE enclave that runs in [Elysia Perps](#the-production-system-tee-testnet-on-giwa-sepolia-91342).**
Elysia Perps re-executes every block inside an AWS Nitro Enclave and lets its L1 contract
accept only blocks that enclave signed. tiny-tee keeps that logic small enough to read and run:

- an **enclave** that holds a key but no state,
- a **host** that holds the state but is not trusted,
- a **verifier** (the L1 contract's role) that trusts neither.

The protocol shape, the witness check, the re-execution and the signing follow Elysia Perps;
the state tree and the exchange rules are cut down to what the demo needs, and the enclave
runs as a plain process instead of inside Nitro.

```text
examples/*.json ──▶ host ──── frame (witness + txs + claimed root) ───▶ enclave
 (the sequencer)     │  ◀──── signature over the journal of ITS root ──┘
                     ▼
                  verifier   rebuilds the journal from public values, ecrecovers the signer,
                             checks the block links to the last accepted root
```

## Visual walkthrough

**[README.html](README.html)** steps through `examples/happy_path.json` one block at a time:
why the TEE design can be trusted, the state tree it commits to, how each tx changes the
tree, what the enclave sees and signs, what L1 checks, and where each `evil_try_*` is stopped.
Every value on the page comes from running this code. 

```bash
open README.html
```

## Run it

```bash
# terminal 1
cargo run -p enclave -- --tcp 127.0.0.1:5005

# terminal 2
cargo run -p host -- --tcp 127.0.0.1:5005 run examples/happy_path.json
cargo run -p host -- --tcp 127.0.0.1:5005 run examples/evil_try_1.json
cargo run -p host -- --tcp 127.0.0.1:5005 run examples/evil_try_2.json
cargo run -p host -- --tcp 127.0.0.1:5005 run examples/evil_try_3.json
```

## What you should see

### 1. Deposits and orders are processed

`happy_path.json` opens a market, credits three deposits, fills an order, refuses one an
account cannot afford, cancels a resting order, and closes both positions at a new price
(user 2 gains exactly what user 1 loses). Each block prints the accounts and the order book
it changed.

### 2. A malicious host cannot get a wrong state signed or accepted

| file | the host… | stopped by | because |
|---|---|---|---|
| `evil_try_1.json` | rewrites an account's leaf in the witness (1,000 → 1,000,000) | enclave | the leaf no longer folds to the previous root |
| `evil_try_2.json` | flips a refused order to "accepted" | enclave | re-running the order reaches a different verdict |
| `evil_try_3.json` | changes the state root after the block was signed | verifier | the signature recovers to a different key |

## The production system: tee-testnet on GIWA Sepolia (91342)

The system tiny-tee models runs as **tee-testnet**: `ElysiaPerpV2`, which accepts only
enclave-signed blocks, deployed on GIWA Sepolia (chain id 91342, OP-Stack testnet, ~1 s blocks,
native currency ETH). Explorer: https://sepolia-explorer.giwa.io

Deployed at block 42,172,959 (2026-11-24) and upgraded in place on 2026-11-27 (key schedule,
extension contract, emergency payout split, one-shot state-root migration).

| Contract | Address |
|---|---|
| ElysiaPerpV2 (proxy) | [0xb796D4CAaEb6cbfCFa3470EE201079e846c2F652](https://sepolia-explorer.giwa.io/address/0xb796D4CAaEb6cbfCFa3470EE201079e846c2F652) |
| ElysiaPerpV2_Impl | [0x7e7a37495Cac9498893409dA15d469b651E9174b](https://sepolia-explorer.giwa.io/address/0x7e7a37495Cac9498893409dA15d469b651E9174b) |
| ElysiaPerpV2_Extension | [0x6943D0591F6Baf4b27D21ea08413610Ffed715a8](https://sepolia-explorer.giwa.io/address/0x6943D0591F6Baf4b27D21ea08413610Ffed715a8) |
| MockUSDC (asset 3408) | [0xB2bACB93a5046Fa2A9b5709CB06d41dAb0De6D37](https://sepolia-explorer.giwa.io/address/0xB2bACB93a5046Fa2A9b5709CB06d41dAb0De6D37) |
| MockEL (asset 5382) | [0x15E07efF4Aae45cd7c5BdF093670102243A25661](https://sepolia-explorer.giwa.io/address/0x15E07efF4Aae45cd7c5BdF093670102243A25661) |

| Role | Address |
|---|---|
| owner | 0x2042c7E7A36CAB186189946ad751EAAe6769E661 |
| enclave (signs blocks from 1,342,808 on) | 0x98bD73eB31553388a4CE01259a63c98D4DAcb30e |
| payer (sends `executeWithdrawals`) | 0x39bd2e77CD7fE5197aD649a0BC9c79771Ee9eC01 |
| withdrawer (`payStuckWithdrawal`, `refundDeposit`) | 0xD0499A18980f1f650D1d5DdB03cCA9e3363f53cB |
| committer (sends `commitBlocks`) | 0x9F39d92D6ee5Bf839982C0Fdb0A762Bac5055820 |

The `enclave` address is what tiny-tee's verifier calls the registered enclave key: every
committed block's journal must `ecrecover` to it. The values above are as of 2026-11-30;
the enclave key changes whenever the enclave restarts.

## License

MIT
