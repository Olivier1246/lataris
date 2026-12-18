# XtraPool's copy of Lataris

This repository is a copy of [lataris-network/lataris](https://github.com/lataris-network/lataris)
kept by the XtraPool mining pool. The branch `xtrapool` starts at the release tag `v0.1.1` and
carries one change, in `ltr-pool` only. The node, the wallet and every other program are
unchanged: XtraPool runs the official, signed releases of those.

## What differs from upstream

**`ltr-pool --payouts-only --payout-miners-pay-fees`** (`bins/ltr-pool/src/payout.rs`,
`payout_wallet.rs`, `main.rs`; described in `docs/POOL.md` §8.4).

Upstream, the pool's wallet pays the fee of each payout transaction on top of what it sends. With
this flag the fee is taken from what the batch sends, split between its addresses in proportion to
what each is paid. Off by default: without the flag the program behaves as upstream does, and its
journal has the upstream format.

Nothing else is changed: shares, the ledger, the PPLNS split, the miners' protocol, `/stats`.

## Why

A pool whose fee is 0 holds exactly what it owes its miners. Upstream it then cannot pay anything:
the wallet has nothing to pay the transaction fee with (`insufficient funds`).

## Build

The Rust version is pinned by `rust-toolchain.toml`. `cmake` and a C++ compiler are needed.

```sh
cargo build --release -p ltr-pool
# target/release/ltr-pool
```

## Tried (2026-12-18, regtest, node and wallet service of the official 0.1.1 release)

- Pool fee 0, wallet holding exactly what it owed (4,000 LTR, 80 blocks, two miners).
- Without the flag: `createpslt: RPC error -6: insufficient funds`, nothing journaled.
- With the flag: two batches of 2,000 LTR, fees 54,378 and 54,420 units as the wallet reports them
  (`gettransaction`), split 46,938 / 7,482 on the second for 1,725 and 275 LTR paid; both confirmed;
  the wallet ended at 0; a further round found nothing to pay.
- One batch of 4,000 LTR (80 coins spent) was refused by the node (`[POL-2] weight 434632 above
  400000`), with or without this change: it was journaled `abandoned` and charged nothing.
- Unit tests of `payout.rs`: 21, of which 7 are new (57 in the program in all, all passing as an unprivileged user). Integration tests (`tests/pool.rs`): 13 passed. `a_kill_file_that_cannot_be_looked_for_stops_payouts`
  (upstream, unchanged) fails when the tests run as root, which reads any directory.

Not tried: Mainnet; a fee that changes between the quote and the signed transaction against a
real wallet (unit-tested against a stand-in); more than two addresses in a batch against a real
wallet.

## Keeping up with upstream

At each upstream release: rebase `xtrapool` on the new tag, run `cargo test -p ltr-pool`, and try a
payout on regtest before using the new build.
