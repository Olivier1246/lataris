# Launch principles

Money can be trusted when nobody owns it: its rules are open, nobody holds coins that were not mined, and it
keeps running without anyone's permission. Lataris writes its principles down before launch, so they are
decided rather than drifted into. Each principle names how anyone can check it.

| Principle | What it means | How to check it |
|---|---|---|
| **Fair launch** | No premine, no founder reward, no token sale, no allocation of any kind. Every coin is mined | The genesis output is a data carrier of value 0 and cannot be spent ([GEN-1]). The coinbase rule allows only `subsidy + fees` ([BLK-11]). Both have test vectors |
| **No launch windfall** | Nobody mines cheap coins while the difficulty is still finding the real hash rate | The first 4,320 blocks (about 3 days) paid no subsidy, and for the first 43,200 blocks (about 30 days) the difficulty half-life is one hour, not two days ([SUBSIDY-1], [DIFF-1], ADR 0013). `scripts/launch_sim.py` measures what a large miner gains: about 0.03–0.06 % of the supply, against 1–3 % without these rules |
| **A genesis made at launch** | Main's genesis block carries the launch time and a headline quoting the latest Bitcoin block when the launch ceremony ran, so nobody could know it, or mine after it, before then. Block 1 must be later than genesis and at most two hours ahead of a node's clock, so no node accepts a main block more than two hours before the genesis time | SPEC §6.1 states the block ([GEN-1], [BLK-7], [BLK-8]); `docs/GENESIS.md` has the ceremony; "The launch block" below shows how to rebuild it |
| **Mining open to ordinary hardware** | Proof of work is RandomX-LTR, designed for general-purpose processors: random programs over a 2 GiB dataset. Fast mining needs about 2 GB of memory; with less, a computer mines in the slower light mode. Rented and borrowed processors can mine too, so confirmations are counted in work (ADR 0014) | [POW-1]–[POW-4], ADR 0022 |
| **If ML-DSA is ever broken, lost-seed coins are frozen** | A rescue rule (dormant, ADR 0015) would let holders prove ownership with a hash preimage from their seed after a one-day wait (1,440 blocks). Coins whose holder cannot do that, because the seed is lost, stay where they are: nobody, attacker included, can move them, and nothing is confiscated or reassigned. Decided now so that it is never decided under pressure | ADR 0015, `docs/lips/draft-rescue.md` |
| **Fixed supply** | 21 million LTR, issued on a schedule known in advance | [SUBSIDY-1] and the supply test, which sums every era exactly (ADR 0011) |
| **Open rules** | The SPEC is normative, and every rule has valid and invalid vectors and an independent Python check | `testdata/consensus/`, `scripts/vectors/` |
| **No admin key** | No alert key, no kill switch, no checkpoints that can be changed remotely, no upgrade the software applies by itself. The desktop app checks a signed version file once a day (it can be switched off) and never installs anything: no key can push text, links or code to it, only a version number | The code has no such paths. The desktop app accepts the version file only with signatures by two release keys, and its notice shows the version with a fixed text and a fixed link to the download page (`apps/desktop/src-tauri/src/update.rs`, docs/DESKTOP.md "Updates"). |
| **Rules change only by proposal and adoption** | A change is a numbered Lataris Improvement Proposal (LIP). It activates only when node operators run software that enforces it | `docs/LIP.md` |
| **Reproducible releases** | Anyone can rebuild a release and get the same bytes. Releases are signed by several maintainers, once there are several | `docs/TESTING.md` ("Reproducible builds"), `docs/RELEASE.md` |
| **The foundation funds; it does not rule** | A future Lataris Foundation can fund grants and events. It holds no special power in the protocol | No code path treats any key or party specially |

## The launch block
Main's genesis block is fixed in code (`crates/ltr-consensus/src/params.rs`) and in SPEC §6.1 ([GEN-1]) by the
genesis ceremony (`docs/GENESIS.md`), on launch day: its time is the launch, and its message, the headline
`Lataris genesis <date>: Bitcoin block <height> <digits>`, quotes the latest Bitcoin block at that moment. The
ceremony was held on 2026-12-14 (Bitcoin block 980153; `contrib/genesis/main-result.json`), so
`MAIN_GENESIS_PROVISIONAL` is false. Its other parts are fixed:

| | |
|---|---|
| hash, time, message | `contrib/genesis/main-result.json` and SPEC §6.1, written by the ceremony |
| bits, nonce | `0x1f00ffff`, 0: genesis is exempt from proof of work and is not mined (ADR 0022); its id keys RandomX for blocks 1 to 4,224 ([POW-2]) |
| its one transaction | a coinbase whose witness is the bytes `main` and whose only output is a data carrier of value 0 holding the message. The output cannot be spent: there is no premine |

**Checking it.** Three ways, each independent of the others:
```sh
scripts/genesis_ceremony.sh --verify contrib/genesis/main-result.json   # Python from SPEC §1-§3 and §6, no build
python3 -I scripts/vectors/consensus_ref.py                             # the independent reference: rewrites
git diff --exit-code testdata/consensus/consensus.json                  # consensus.json, which must not change
lataris-cli getblockhash 0                                              # a running node on main (the default)
```
Each must give the hash in `contrib/genesis/main-result.json`; `crates/ltr-consensus/src/params.rs`
(`genesis_hashes_are_pinned`) pins it in the node.

**What main starts with.** From block 1:
- the launch period: blocks 1 to 4,320 paid no subsidy (block 4,321, mined on 2026-12-17, was the first to pay
  5 LTR), and for 43,200 blocks the difficulty half-life is one hour, which is still running ([SUBSIDY-1],
  [DIFF-1], ADR 0013);
- the policy tree (version 0x05: swaps, inheritance, vault delays) active from genesis ([PT-TREE], LIP-2); the
  SLH-DSA and hybrid outputs (0x03, 0x04) stay reserved ([LOCK-5], ADR 0016);
- DNS seeds `seed1.lataris.com`, `seed2.lataris.com` and `seed3.lataris.com`, the same servers as the
  testnet's, on main's port 47333 ([P2P-23]), and fixed seeds, those servers' own addresses, filled with
  `contrib/deploy/fixed-seeds.sh --network main` before the release is built (checklist below), so that
  finding the network does not depend on DNS alone;
- a minimum chain work of 0 ([P2P-19]), raised by the first release after launch to the work of a recent block
  (checklist below); no checkpoints, no light checkpoint and no trusted UTXO snapshot ([CHAIN-6]).

**Which network each program runs.** `latarisd`, `lataris-cli`, `ltr-walletd`, `ltr-wallet-cli`,
`ltr-explorer`, `ltr-miner` and `ltr-pool` run main unless given `--network testnet` or `--network regtest`
(or `LTR_NETWORK`). `ltr-faucet` runs the testnet and refuses main. The desktop, Android and browser wallets
choose their network in their own settings (docs/DESKTOP.md).

## Launch checklist
What the owner does to put the main network live. Each step names the document that has the details. The
preparation can take days; launch day, from the ceremony on, goes without pausing.

**Preparation**
1. **Release keys.** The public keys of two maintainers (`lataris-release-1`, `lataris-release-2`) are in
   `contrib/release-signers` (`docs/RELEASE.md`, "Keys"). Still to add: the Android release key's certificate, in
   `contrib/android-release-cert.sha256` (`docs/ANDROID.md`, "Release signing").
2. **The ADR 0011 measurement.** Measure the stale rate on a three-continent testnet with
   `contrib/deploy/adr0011/`; the exit criterion is below 2 % (`docs/adr/0011-one-minute-blocks.md`).
3. **Servers and DNS.** The machines and every DNS record of both networks (`contrib/deploy/README.md`, the
   runbook's steps 1 to 3).
4. **Fixed seeds, before the release.** Once the seed servers have addresses they keep and the DNS names point at
   them, `contrib/deploy/fixed-seeds.sh --network main` (and `--network testnet`) prints the arms to paste into
   `fixed_seed_entries` in `crates/ltr-p2p/src/seeds.rs` (done 2026-12-14 for the one server); commit them, so the release ships them and a fresh node finds the
   network even when DNS fails or is blocked (runbook step 4).

**Launch day**
5. **The genesis ceremony, first.** `scripts/genesis_ceremony.sh --launch now` reads the latest Bitcoin block from
   two independent sources, builds main's genesis for that headline and the launch time, writes it into the code,
   the specification, the vectors and the website, and prints its hash and the steps below (`docs/GENESIS.md`;
   runbook step 5). Check and commit it, and push the commit with the release's `v<version>` tag at once.
6. **Build the release** on GitHub (the tag runs `release-desktop.yml` and `release-android.yml`) and in the pinned
   image with `scripts/release.sh --in-image`; sign `SHA256SUMS`, `SHA256SUMS.macos`, `SHA256SUMS.android`,
   `SHA256SUMS.wallet`, `SHA256SUMS.wallet-testnet` and `latest.json`, and check them with
   `scripts/release.sh --verify dist` (`docs/RELEASE.md`, "Making one", "Signing").
7. **Publish.** Run `scripts/publish_release.sh --create`, read the draft release on GitHub and publish it
   (`docs/RELEASE.md`, "Publishing"), with the genesis hash and `contrib/genesis/main-result.json`; anyone can then
   run `scripts/genesis_ceremony.sh --verify` on it.
8. **Deploy.** Follow the owner's runbook, `contrib/deploy/README.md` ("The owner's runbook") from step 7: render
   and provision in order (a main node on each of the three seed servers, P2P 47333, beside the testnet's 47433,
   at the addresses compiled in as fixed seeds), SwapLock, and the first blocks on main. The kit deploys main and
   the testnet, on shared servers or separate ones; main has no faucet and no demo maker. `contrib/deploy/check.sh`
   and the two staging rehearsals (`staging.sh up`, `staging.sh --main up`) come first.
9. **Check it live.** Load the website, the explorer and the faucet in a browser; confirm the nodes reach the
   same tip, that the genesis hash is the published one, and that the website shows main's start time.

**After launch**
10. **The first release after launch** raises main's `minimum_chain_work` ([P2P-19], `crates/ltr-consensus/src/params.rs`,
    0 at launch) to the `chainwork` of a block a day or more below the tip, read the same on two nodes the project runs
    (`lataris-cli getblockheader <hash>`), so a fresh node cannot be fed a low-work chain above its own tip
    (docs/KNOWN_ISSUES.md; runbook step 8). Done: the work of block 2,500
    (`6b7edfa4a94a5c73cfcb1abdb362d57932fe793c2bae0f2b29088812454522e1`), 818,247,582, summed from every header's
    `bits` and equal to the explorer's figure, 1,656 blocks below the tip when it was set.
