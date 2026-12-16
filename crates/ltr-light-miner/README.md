# Light miner (`crates/ltr-light-miner`)

Solo mining without a node: the core of the Lataris Miner app for Android. It follows the chain's
headers through the light client ([docs/LIGHT.md](../../docs/LIGHT.md)) in header-only mode,
builds the block a full node's `getblocktemplate` gives for an empty block on the same tip, hashes
it with RandomX-LTR (`bins/ltr-miner`'s search), and sends a block it finds to every connected
node over P2P. It holds no keys and no wallet: the coinbase pays an address the user gives.

```rust
use ltr_light_miner::{Config, Miner, Mode};
use ltr_primitives::Network;

let mut config = Config::new(Network::Devnet, "tlt1…".into(), files_dir.join("miner"));
config.threads = 2; // 1 ..= max_threads()
config.mode = Mode::Light; // or Mode::Fast: a 2 GiB dataset, several times the hash rate
let miner = Miner::start(config)?; // checks the address, returns at once
let status = miner.status(); // never waits: state, hash rates, height, peers, found blocks
miner.pause(); // the threads wait; the RandomX cache and the header chain are kept
miner.resume();
miner.set_threads(4);
miner.stop(); // within 5 s; dropping the miner stops it too
```

`Status` serialises to the JSON the app reads: `state` is `{"kind": "starting"}`,
`{"kind": "syncing_headers", "detail": {"height", "target"}}`, `{"kind": "mining"}`,
`{"kind": "paused"}`, `{"kind": "clock_wrong", "detail": {"offset_secs"}}` (this device's clock
minus the network's) or `{"kind": "error", "detail": "…"}` (after `stop`: `"stopped"`);
`hashrate_hs` (this device, over the last 10 s, 0 unless mining), `network_hashrate_hs` (the
explorer's estimate: chain work over the last 120 blocks divided by their time), `height` (the
header tip), `peers`, `threads`, `found`, `launch` and `maturity_blocks`.

The payout address must be of the network mined: `lt1…` on main, `tlt1…` on the testnet,
`rlt1…` on regtest, of any kind `generatetoaddress` takes. Anything else is refused by
`Miner::start` (`Error::Address`, whose message names the expected prefix) before anything starts.
Files go under `data_dir/<network>/`: `light/` (the header chain) and `found.json`.

## The work

Each job is exactly what `ltr-node`'s `mining::template` gives on the same tip when the mempool is
empty, and every value comes from the header chain the light client has checked
(`ltr_light::NextBlock`, the same walk that checks each incoming header):

| Field | Value |
| --- | --- |
| parent, height | the header tip, its height + 1 |
| `bits` | what the chain demands of the tip's child: `ltr_consensus::asert::next_bits` from the ASERT anchor (block 1; on main, block 43,200 once the chain passes it, where the launch half-life ends), the network's fixed `bits` on regtest ([DIFF-1]) |
| time | the device's clock, but never at or below the median time past of the last 11 blocks ([BLK-7]); no work at all while the chain is more than 2 hours ahead of the clock, since such a block would be refused ([BLK-8]) |
| RandomX key | the hash of the block at `seed_height(height)` ([POW-2]); the next key is known once its block exists |
| coinbase | `lock_time` = height ([TX-7]), one output paying the address `Params::subsidy(height)` ([SUBSIDY-1]: nothing for blocks 1 to 4,320 on main), the witness carrying `/lataris-miner-android/`, 8 random bytes of this run, the thread and an extra nonce (41 bytes of the 100 allowed) |
| transactions | none: the coinbase is the only transaction, and the merkle and witness roots are its own |
| version | 1, as `ltr-node` (no rule reads it) |

Work is given only once the header chain has caught up with its peers (the highest height a peer
has announced or shown), holds the light client's checkpoint on main, and has the network's
minimum chain work. A new header tip gives new work within 100 ms, and every thread moves to it
within one batch of nonces (8 in light mode, 64 in fast mode).

## Hashing

In light mode the threads hash with the light client's own RandomX cache of the key (256 MiB, one
for both); fast mode builds its own dataset. A pause, a resume or a new thread count keeps the
cache or dataset; it is rebuilt only when the key changes (every 4,096 blocks on main, 2,048 on
the testnet). A thread above the thread count, or any thread while paused, waits and gives back its
RandomX machine. A stopped miner lets go of its cache or dataset; a thread still inside a build at
the stop (a fast-mode dataset takes from seconds to minutes) ends when the build does, and a new
miner's threads wait for it before building their own, so two datasets are never held at once
(`wait_for_stopped_runs` lets an app wait for it too).

## A found block

Before it is sent, a found block passes the checks a node makes of it: `check_block`,
`check_header_contextual` and `check_block_contextual` against the header chain's context, a
coinbase worth no more than the subsidy, and its proof of work again on RandomX's reference path.
A block is sent only while it still builds on the light client's tip, checked again by the light
client at the moment it sends, and only to the peers that have shown that tip, each followed by
`getheaders` (a node does not announce a block back to the peer that sent it).
After sending, no work is given on the same parent for up to 30 s unless the tip moves, so two
blocks of the same height are never sent.

`found` lists the last 100 blocks found, oldest first, each with its height, hash, time and
state: `sent`, then `in_chain` once the header chain holds it at its height, or `lost` once another
block holds that height (a reorganisation can turn it back). The list is kept in `found.json`.

## Limits

- **Empty blocks only.** A light client has no mempool, so the miner earns the subsidy and no
  fees, and no transaction is confirmed by its blocks.
- **Headers are trusted, blocks are not seen.** The header chain's proof of work is checked as
  [docs/LIGHT.md](../../docs/LIGHT.md) describes (the latest window, the last day, random samples),
  but the light client never sees the blocks' transactions. If a peer serves a tip whose block a
  full node would reject, the miner mines on it all the same and that work is wasted until the
  network moves on. A peer that announces a height above the real tip makes the miner wait
  (`syncing_headers`) rather than mine on an old tip.
- **Check found blocks on the explorer.** `in_chain` means the light client's header chain holds
  the block; it is not a node's verdict. A coinbase can be spent after `maturity_blocks`
  confirmations (1,000 on main, 100 on the testnet).
- **Solo mining.** A block is found on average once every network hash rate ÷ this device's hash
  rate blocks; a phone on main may wait a long time.
- **Peers' patience.** A node adds misbehaviour points to a connection for each unrequested block
  that adds no work. The points belong to that connection and start again from zero on a new one,
  but a connection that reaches 100 has its address discouraged for 24 hours: the whole IPv4
  address, or the IPv6 /64, so every miner behind one carrier NAT is turned away with it. A block
  is sent only while it builds on the light client's tip at that moment, and only to peers that
  have shown that tip, which keeps this to blocks that lose a race.
- **The clock.** A block may carry a time at most 2 hours ahead of a node's clock, and the light
  client refuses headers more than 2 hours ahead of the device's. A device clock over 2 hours
  ahead would have every block refused; one over 2 hours behind would leave the header chain
  behind the network for good. So the miner compares the device's clock with the median of its
  peers' clocks (from their `version` messages): more than 100 minutes off either way
  (`CLOCK_TOLERANCE`), nothing is hashed and the status is `clock_wrong` with the difference, also
  while paused, until the clock is set.

## Testing

`cargo build -p latarisd && cargo test -p ltr-light-miner` (set `TMPDIR` to a disk with room; the
regtest tests start real nodes):

- `src/job.rs`: the subsidy at the launch boundary on main (4,320 and 4,321) and on the testnet, the
  launch period shown, the time rule, and `a_found_block_is_sent_only_if_a_node_would_take_it`.
- `tests/template.rs`: the work equals a real regtest node's `getblocktemplate` at every height from
  genesis to past the first key change (height 73), with the real RandomX-LTR engine; and
  `ltr_light_miner::work` (`--print-work`) gives the node's template and block shape without a
  hashing thread ever running or anything being sent.
- `tests/testnet_template.rs`: on the testnet's parameters, where ASERT moves the difficulty from
  block 1, the work equals an in-process `ltr-node`'s template at 40 heights, the block built from it
  is the block the node assembles, and the node takes it.
- `tests/main_rules.rs`: on main's parameters, against an in-process `ltr-node` (no network, a
  stand-in engine that accepts every header, nothing mined): at every height to 4,400 the work is
  the node's template and the miner's block is the node's, which it takes, across the launch
  half-life, the first key change (children 4,224 and 4,225, and the next-key window from 4,097)
  and the end of the free blocks (4,320 and 4,321); then headers to 43,320, which the node and the
  light client both take only if their bits agree, with the work over the last 140 (the re-anchor
  at 43,200) checked against the node's answers; and the coinbase at the first two halvings.
- `tests/mine.rs`: against a real regtest node, the miner mines blocks paying the address given,
  sends them over P2P and the node takes them (`in_chain`); a longer chain from another node then
  replaces them (`lost`); the record outlives a restart. And pause, resume, threads, a refused
  address, a stop within 5 s, and a node three hours ahead (`clock_wrong`, nothing hashed).

`examples/light-mine.rs` mines from the command line and prints the status every 30 s:

```text
cargo run -p ltr-light-miner --example light-mine -- \
    --network testnet --address tlt1… --threads 1 --datadir DIR --minutes 10
```

With `--print-work` it mines nothing: it syncs the headers, prints the work the miner would hash
first as one JSON line (`ltr_light_miner::work`: the fields as `getblocktemplate` names them, the
roots, the coinbase extra, the header with nonce 0 and the block) and exits, so the work can be
compared with a node's `getblocktemplate` at the same tip on any network, main included:

```text
cargo run -p ltr-light-miner --example light-mine -- \
    --print-work --network main --address lt1… --datadir DIR
```
