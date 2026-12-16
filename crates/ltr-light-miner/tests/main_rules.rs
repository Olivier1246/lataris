//! Main's own rules, which the regtest and testnet tests never reach: the launch half-life and
//! ASERT's re-anchor at block 43,200 ([DIFF-1]), the first RandomX key change (the children 4,224
//! and 4,225, and the next-key window before it, [POW-2]), the end of the free launch blocks (4,320
//! and 4,321) and the first halving ([SUBSIDY-1]). The light client's work is compared with an
//! in-process `ltr-node` on main's parameters: its template, and the block it assembles and takes,
//! at every height to 4,400; then the node's and the light client's header checks to past the
//! re-anchor, with a third reading of [DIFF-1] written here. Everything stays in this process and
//! a temporary directory: no network, and nothing is mined. A stand-in engine (this test binary
//! alone) accepts every header, as main's limit asks about 2^16 hashes a block.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::collections::HashSet;
use std::sync::Arc;

use ltr_consensus::asert::{Anchor, next_bits};
use ltr_consensus::pow::{PowError, PowHasher};
use ltr_consensus::testkit::TestKey;
use ltr_consensus::validation::{HeaderContext, check_block, check_block_contextual};
use ltr_crypto::Hash256;
use ltr_light::headers::{Branch, Connected, HeaderChain, NextBlock};
use ltr_light_miner::{COINBASE_TAG, job};
use ltr_node::{Node, NodeConfig, mining};
use ltr_primitives::{Amount, BlockHash, BlockHeader, COIN, HEADER_SIZE, Network};

/// Every header meets its target.
struct NoWork;

impl PowHasher for NoWork {
    fn name(&self) -> &'static str {
        "no work (main_rules test only)"
    }

    fn hash(&self, _seed: &BlockHash, _header: &[u8; HEADER_SIZE]) -> Result<Hash256, PowError> {
        Ok(Hash256::ZERO)
    }
}

/// Full blocks up to here (past the key change and the free blocks), headers after.
const FULL: u32 = 4_400;
/// The last header: 120 past the re-anchor.
const END: u32 = 43_320;

/// The seconds between a block and its parent: 60 on average, but 30 over two stretches, so
/// ASERT moves the difficulty under the launch half-life and again after the re-anchor.
fn gap(height: u32) -> u64 {
    const CYCLE: [u64; 12] = [10, 90, 31, 7, 200, 45, 30, 1, 120, 60, 26, 100];
    if (500..1_100).contains(&height) || (43_201..=43_300).contains(&height) {
        30
    } else {
        CYCLE[usize::try_from(height).unwrap() % CYCLE.len()]
    }
}

/// [DIFF-1] as SPEC words it: ASERT measures from block 1 (with the genesis bits), and from the
/// block at the end of the launch period once the parent is at or past it.
fn spec_bits(height: u32, chain: &[BlockHeader]) -> u32 {
    let p = ltr_consensus::params(Network::Main);
    let parent = height - 1;
    let anchor = if parent == 0 {
        Anchor { time: 0, bits: 0 }
    } else if parent >= p.launch_until {
        let a = chain[usize::try_from(p.launch_until).unwrap()];
        Anchor {
            time: a.time,
            bits: a.bits,
        }
    } else {
        Anchor {
            time: chain[1].time,
            bits: p.genesis.header.bits,
        }
    };
    next_bits(
        p,
        parent,
        chain[usize::try_from(parent).unwrap()].time,
        anchor,
    )
}

fn extra() -> Vec<u8> {
    let mut extra = COINBASE_TAG.to_vec();
    extra.extend_from_slice(&[0x5a; 18]);
    extra
}

/// A node and a light client on main's parameters, and the chain both are given.
struct Both {
    node: Node,
    light: HeaderChain,
    branch: Branch,
    /// The chain's headers by height.
    chain: Vec<BlockHeader>,
    /// The last header's time.
    time: u64,
    /// Every `bits` seen.
    bits: HashSet<u32>,
}

#[test]
fn main_s_work_is_the_node_s_across_the_key_change_the_free_blocks_and_the_re_anchor() {
    ltr_consensus::pow::set_engine(Arc::new(NoWork)).unwrap();
    let net = Network::Main;
    let p = ltr_consensus::params(net);
    assert_eq!(
        (
            p.launch_until,
            p.launch_free_blocks,
            p.randomx_epoch,
            p.randomx_lag
        ),
        (43_200, 4_320, 4_096, 128),
        "main's parameters this test is about"
    );
    // The chain runs 30 days from main's genesis: the node's clock is moved ahead with it (this
    // process only; the light client is given its clock).
    ltr_node::ops::set_clock_offset(60 * 86_400);
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("light")).unwrap();
    let mut both = Both {
        node: Node::open(NodeConfig::new(dir.path().join("node"), net)).unwrap(),
        light: HeaderChain::open(&dir.path().join("light"), net).unwrap(),
        branch: Branch::default(),
        chain: vec![p.genesis.header],
        time: p.genesis.header.time,
        bits: HashSet::new(),
    };
    blocks_to(&mut both, FULL);
    headers_to(&mut both, END);
    let Both { chain, bits, .. } = both;
    // The re-anchor changes the answer: measured from block 1, the bits past 43,200 would differ.
    let tip = chain[usize::try_from(END).unwrap()];
    let from_block_1 = next_bits(
        p,
        END,
        tip.time,
        Anchor {
            time: chain[1].time,
            bits: p.genesis.header.bits,
        },
    );
    assert_ne!(
        spec_bits(END + 1, &chain),
        from_block_1,
        "the re-anchor is tested"
    );
    assert!(
        bits.len() >= 20,
        "ASERT moved the difficulty: {} values",
        bits.len()
    );
}

/// Full blocks to `last`: at every height the light client's work is the node's template, and the
/// miner's block is the node's, which the node takes.
fn blocks_to(both: &mut Both, last: u32) {
    let p = ltr_consensus::params(Network::Main);
    let payee = TestKey::new(5).lock();
    let extra = extra();
    let Both {
        node,
        light,
        branch,
        chain,
        time,
        bits,
    } = both;
    for height in 1..=last {
        *time += gap(height);
        let time = *time;
        let next = light.next_block().unwrap();
        let mine = job::job(&next, p, u64::from(height)).unwrap();
        let tpl = mining::template(&node.state(), time);
        assert_eq!(mine.height, tpl.height);
        assert_eq!(mine.prev_hash, tpl.prev_hash);
        assert_eq!(mine.version, mining::BLOCK_VERSION);
        assert_eq!(mine.bits, tpl.bits, "bits at {height}");
        assert_eq!(mine.bits, spec_bits(height, chain), "bits at {height}");
        assert_eq!(mine.min_time, tpl.min_time, "earliest time at {height}");
        assert_eq!(mine.seed_hash, tpl.seed_hash, "key at {height}");
        assert_eq!(
            mine.next_seed_hash, tpl.next_seed_hash,
            "next key at {height}"
        );
        assert_eq!(
            mine.coinbase_value, tpl.coinbase_value,
            "reward at {height}"
        );
        assert_eq!(job::block_time(&mine, time), Some(tpl.time));
        bits.insert(mine.bits);
        // [POW-2] on main: genesis keys every block to 4,224; block 4,096's id from 4,225, and
        // it is announced as the next key from the child of 4,096 on.
        let key_block = chain[4_096.min(chain.len() - 1)].hash();
        let (key, next_key) = match height {
            ..=4_096 => (p.genesis_hash, None),
            4_097..=4_224 => (p.genesis_hash, Some(key_block)),
            _ => (key_block, None),
        };
        assert_eq!(
            (mine.seed_hash, mine.next_seed_hash),
            (key, next_key),
            "keys at {height}"
        );
        // ADR 0013: nothing to 4,320, then 5 LTR a block.
        let reward = if height <= 4_320 { 0 } else { 5 * COIN };
        assert_eq!(mine.coinbase_value.units(), reward, "reward at {height}");
        // The same block, byte for byte, which the miner's check and the node both take.
        let block = mine.block(&payee, &extra, tpl.time);
        assert_eq!(
            block,
            mining::assemble(&tpl, &payee, &extra),
            "block at {height}"
        );
        job::check_found(
            &block,
            &next,
            p,
            time,
            ltr_consensus::pow::engine().unwrap().as_ref(),
        )
        .unwrap();
        node.submit_block(&block).unwrap();
        assert_eq!(
            node.state().chain.tip().hash,
            block.hash(),
            "the node takes {height}"
        );
        assert_eq!(
            light.connect(&[block.header], branch, &[], time).unwrap(),
            Connected::Extended {
                from: height,
                to: height
            }
        );
        chain.push(block.header);
    }
}

/// Headers only from here to `last`, in batches; over its last 140, one at a time, each tip's work
/// compared with the node's answers. Both the node and the light client refuse a header whose bits
/// are not theirs ([DIFF-1]), so taking them all means both agree with `spec_bits` at every height.
fn headers_to(both: &mut Both, last: u32) {
    let p = ltr_consensus::params(Network::Main);
    let Both {
        node,
        light,
        branch,
        chain,
        time,
        bits,
    } = both;
    let near = (last - 140)..=last;
    let mut batch = Vec::new();
    let first = u32::try_from(chain.len()).unwrap();
    for height in first..=last {
        *time += gap(height);
        let time = *time;
        let header = BlockHeader {
            version: mining::BLOCK_VERSION,
            prev_hash: chain[chain.len() - 1].hash(),
            merkle_root: Hash256::ZERO,
            witness_root: Hash256::ZERO,
            time,
            bits: spec_bits(height, chain),
            nonce: 0,
        };
        bits.insert(header.bits);
        chain.push(header);
        batch.push(header);
        if batch.len() < 2_000 && !near.contains(&height) && height != last {
            continue;
        }
        node.submit_headers(&batch).unwrap();
        let from = height + 1 - u32::try_from(batch.len()).unwrap();
        assert_eq!(
            light.connect(&batch, branch, &[], time).unwrap(),
            Connected::Extended { from, to: height }
        );
        batch.clear();
        if !near.contains(&height) {
            continue;
        }
        // The work on this tip, against the node's own answers for a child of it.
        let next = light.next_block().unwrap();
        let tip = header.hash();
        let st = node.state();
        let entry = st.chain.entry(&tip).unwrap();
        assert_eq!(next.height, height + 1);
        assert_eq!(next.prev_hash, tip);
        assert_eq!(next.bits, st.chain.bits_after(entry), "bits after {height}");
        assert_eq!(
            next.bits,
            spec_bits(height + 1, chain),
            "bits after {height}"
        );
        assert_eq!(
            next.parent_mtp,
            st.chain.median_time_past(&tip),
            "MTP at {height}"
        );
        assert_eq!(
            Some(next.seed),
            st.chain.seed_for_child(entry),
            "key after {height}"
        );
        let next_key = p
            .next_seed_height(height)
            .map(|h| chain[usize::try_from(h).unwrap()].hash());
        assert_eq!(next.next_seed, next_key, "next key after {height}");
    }
    assert_eq!(light.next_block().unwrap().height, last + 1);
    assert_eq!(node.state().chain.best_header().height, last);
}

#[test]
fn main_s_coinbase_is_the_node_s_at_the_end_of_the_free_blocks_and_the_first_halving() {
    let p = ltr_consensus::params(Network::Main);
    let payee = TestKey::new(6).lock();
    let extra = extra();
    for (height, units) in [
        (4_320, 0),
        (4_321, 5 * COIN),
        (2_099_999, 5 * COIN),
        (2_100_000, 5 * COIN / 2),
        (4_199_999, 5 * COIN / 2),
        (4_200_000, 5 * COIN / 4),
    ] {
        let parent_mtp = p.genesis.header.time + 60 * u64::from(height);
        let next = NextBlock {
            height,
            prev_hash: BlockHash(Hash256::from_bytes([7; 32])),
            bits: p.pow_limit_bits,
            parent_mtp,
            seed: BlockHash(Hash256::from_bytes([8; 32])),
            next_seed: None,
        };
        let mine = job::job(&next, p, 1).unwrap();
        assert_eq!(mine.coinbase_value.units(), units, "reward at {height}");
        // What the node's template holds for an empty block at this height.
        let tpl = mining::BlockTemplate {
            height,
            prev_hash: next.prev_hash,
            bits: next.bits,
            time: parent_mtp + 30,
            min_time: parent_mtp + 1,
            txs: Vec::new(),
            fees: Amount::ZERO,
            coinbase_value: p.subsidy(height),
            max_weight: p.max_block_weight,
            seed_hash: next.seed,
            next_seed_hash: None,
        };
        let block = mine.block(&payee, &extra, tpl.time);
        assert_eq!(
            block,
            mining::assemble(&tpl, &payee, &extra),
            "block at {height}"
        );
        check_block(&block, p).unwrap();
        let ctx = HeaderContext {
            height,
            expected_bits: next.bits,
            parent_mtp,
        };
        check_block_contextual(&block, &ctx).unwrap();
        assert_eq!(block.txs[0].lock_time, u64::from(height));
        assert_eq!(block.txs[0].outputs[0].value.units(), units);
    }
}
