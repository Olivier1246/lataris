# The genesis ceremony

How the main network's genesis block, the launch block, gets its message and time ([GEN-1], SPEC §6.1,
`docs/LAUNCH.md`, "The launch block"), and how anyone can check it. The tool is `scripts/genesis_ceremony.sh`,
which wraps `crates/ltr-consensus/examples/mine_genesis.rs`.

**Status: final.** Main's genesis is the block SPEC §6.1 states, made by the ceremony below on 2026-12-14: hash
`75f5b57a0d93c2923dcaae0871db05f7d66de283978a38fb13a77ddd51df3278`, time 1797261270 (2026-12-14T15:14:30Z), message
`Lataris genesis 2026-12-14: Bitcoin block 980153 100d9058aeed6072aea824c0514ba8d`. Its result file is
`contrib/genesis/main-result.json`, and `MAIN_GENESIS_PROVISIONAL` is `false` in
`crates/ltr-consensus/src/params.rs`. Anyone can check it: `scripts/genesis_ceremony.sh --verify
contrib/genesis/main-result.json`. Before the ceremony the code carried a placeholder, and the website showed no
start time, message or hash for main. Devnet and regtest keep the test networks' genesis (2026-12-05, the
73-byte message `Lataris genesis 2026-12-06: post-quantum sound money, ML-DSA-65 + SHA-256`), so the testnet's
chain and every regtest fixture stay as they are.

## Why the ceremony runs on launch day
Block 1 must be later than genesis ([BLK-7]) and at most two hours ahead of a node's clock ([BLK-8]), so no node
accepts a main block more than two hours before the genesis time. Those rules bound when blocks can be published,
not when they are mined. Whoever knows the genesis block can hash blocks with future timestamps in advance: with the
launch's one-hour ASERT half-life, a few days of private hashing at timestamps a second apart carries far more work
than the honest launch chain, and those blocks can be published as their times come due, replacing the launch
chain or reorganising its first subsidy blocks. A message known in advance gives anyone that head start.

So the headline is made at the ceremony from something nobody could know earlier: the latest Bitcoin block.
Nobody could have hashed blocks after this genesis before that Bitcoin block existed. What is left is the time
between the ceremony and the genesis becoming public (the commit and its tag), when only the machine that ran it
knows the block: run it and publish without pausing. Anyone can see how long that was, from the Bitcoin block's
time to the commit's publication. A launch time more than two hours after publication would give everyone holding
the genesis a head start of the difference, so the launch is now, or within two hours.

**The headline:** `Lataris genesis <date>: Bitcoin block <height> <digits>`, with the launch's date (UTC), the
height of the latest Bitcoin block, and that block's hash without its leading zeros, as many digits as the 80
bytes of a data carrier leave ([LOCK-1]): 31 digits, 124 bits, at today's heights. For example
`Lataris genesis 2026-12-13: Bitcoin block 979892 6e166c33d4d3987f405a5d4fc3256a5`. Anyone can compare it with
the block at that height in any Bitcoin explorer.

## Running it
```sh
scripts/genesis_ceremony.sh --launch now --dry-run    # reads the sources and prints the headline; changes nothing
scripts/genesis_ceremony.sh --launch now              # the ceremony
```
- **The launch time** (`--launch`) is `now`, or a later time (Unix seconds, or `YYYY-MM-DDTHH:MM:SSZ`). A time
  before the run is refused.
- **The Bitcoin block** is read with GET requests over HTTPS from two Esplora APIs of independent operators:
  by default Blockstream's (`https://blockstream.info/api`) and mempool.space's (`https://mempool.space/api`);
  `--btc-source URL`, given twice or more, names others (Emzy's `https://mempool.emzy.de/api`, for one). Each must
  show the same block, height and hash, read three times 20 s apart at most. The script refuses when they
  disagree, when one cannot be read, or when that block is more than three hours old; it follows no redirect.
- **The block** is built by `mine_genesis` (through `scripts/heavy.sh`, a release build: minutes), which first
  checks that its block builder reproduces the genesis blocks of `params.rs`. The Python checks below rebuild it
  independently.
- **What it writes:** `crates/ltr-consensus/src/params.rs` (main's time, message and hash, their tests, and
  `MAIN_GENESIS_PROVISIONAL = false`), SPEC §6.1, `scripts/vectors/consensus_ref.py` (then it regenerates
  `testdata/consensus/consensus.json`, the only vector file that embeds main's genesis), `contrib/genesis/main-result.json`
  (with the Bitcoin block and the sources that showed it) and the website's facts (`apps/website/src/facts.ts`,
  `networks.ts`). Before writing, it reads the new SPEC, Python reference and facts back the way `--verify` will,
  and writes nothing if they would not give the new values. It refuses to start when those files hold
  uncommitted changes, and once main's genesis is no longer provisional: after the launch a new genesis is a new
  network.
- **What it prints:** any other file that still names the old genesis (none is expected), the new hash, and the
  checklist: check and commit, then the release build on GitHub, the signatures, and the deployment
  (`docs/LAUNCH.md`, "Launch checklist").

`scripts/genesis_ceremony.sh --self-test` writes every file for awkward but allowed messages and reads them back,
in a second; `python3 -I scripts/genesis_ceremony_test.py` checks the launch-day refusals (a launch time in the
past; sources that disagree, cannot be read, or show an old block) against local fake servers. Both run in CI.

## Checking the launch block
Anyone can check the launch block with Python 3 and the repository, without a Rust build:
```sh
scripts/genesis_ceremony.sh --verify contrib/genesis/main-result.json   # the published result
scripts/genesis_ceremony.sh --verify-current                            # the three blocks SPEC §6.1 states
```
Both rebuild each block from SPEC §1–§3 and §6 and print its hash, which must be the one in
`contrib/genesis/main-result.json`; `--verify` also names the Bitcoin block its headline quotes. A running node
gives the same answer: `lataris-cli getblockhash 0` on main (the default network). Two more implementations
reproduce it: `crates/ltr-consensus/src/params.rs` (`genesis_hashes_are_pinned`) and the independent
`scripts/vectors/consensus_ref.py` (`testdata/consensus/consensus.json`, checked by
`crates/ltr-consensus/tests/consensus_vectors.rs`).

## What changes, and what does not
A genesis block is SPEC §6.1's fixed layout: version 1, a zero parent, one coinbase whose witness is the
network's name and whose only output is a data carrier ([LOCK-1]) holding the message, the network's genesis
`bits`, the time, and nonce 0. The ceremony changes main's:
- **message** and **time**;
- so main's **genesis hash**.

It does not change the `bits`, `pow_limit`, ports, magic, subsidy or any other parameter, nor the test networks'
genesis. Main gets a new genesis hash, and with it a new sighash domain (§5): signatures and PSLTs ([WAL-4]) made
for the placeholder are not valid for the launch block.

## What `--verify` checks
The checks are Python inside the script, written from SPEC §1–§3 and §6, sharing no code with the node. For
each block it checks (main's in a result file; all three for `--verify-current`) it:
- rebuilds the genesis block from the message, time, bits and nonce (the coinbase's base and wire
  encodings, its txid and wtxid with the tagged hashes of [HASH-1] and [TX-1], the 120-byte header), and
  takes its id with SHA256d ([HASH-3]);
- checks that the bits are SPEC §6.1's genesis bits for that network and that their target is not above
  the network's `pow_limit`;
- checks that the nonce is 0 and that the id equals the one in the file.

Genesis is exempt from proof of work ([GEN-1]) and is **not mined** (ADR 0022): mining it under its own id would
be circular, since its id is the RandomX key of the blocks after it ([POW-2]). Each network's genesis block
has nonce 0, and the ceremony only builds the blocks and checks them.

## What the ceremony does not give
- A block whose message quotes a Bitcoin block was made after that block; how soon it was published after the
  ceremony is shown by the publication, not by the block. It says nothing about who mines after the launch: the
  launch rules handle that (`docs/LAUNCH.md`, ADR 0013).
- It does not check the code that builds the block: the block builder and the Python checks are in the
  repository, and anyone can read and rerun them.
