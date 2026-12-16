//! The work on the testnet, where the difficulty follows ASERT from block 1 ([DIFF-1]): at every
//! height the light client's header chain gives the job an in-process `ltr-node` gives for an empty
//! block on the same tip (`mining::template`), and the block the miner builds from it is the block
//! the node assembles, which the node takes. With the testkit's SHA256d stand-in for RandomX-LTR in
//! this test binary alone (the regtest tests run the real one against a real node).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::collections::HashSet;

use ltr_consensus::testkit::TestKey;
use ltr_light::headers::{Branch, Connected, HeaderChain};
use ltr_light_miner::job;
use ltr_node::{Node, NodeConfig, mining};
use ltr_primitives::Network;

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[test]
fn the_testnet_work_is_the_node_s_template_before_and_after_the_asert_anchor() {
    let net = Network::Devnet;
    let p = ltr_consensus::params(net);
    let dir = tempfile::tempdir().unwrap();
    let node = Node::open(NodeConfig::new(dir.path().join("node"), net)).unwrap();
    std::fs::create_dir_all(dir.path().join("light")).unwrap();
    let mut chain = HeaderChain::open(&dir.path().join("light"), net).unwrap();
    let mut branch = Branch::default();
    let payee = TestKey::new(5).lock();
    let gaps = [10u64, 90, 31, 7, 200, 45, 30, 1, 120, 60, 2, 3];
    let mut time = ltr_consensus::params::TEST_GENESIS_TIME + 1_000;
    let mut bits = HashSet::new();
    for i in 0..40u64 {
        let next = chain.next_block().unwrap();
        let mine = job::job(&next, p, i).unwrap();
        // The node's template at the time this block will carry: its "now".
        let tpl = mining::template(&node.state(), time);
        assert_eq!(mine.height, tpl.height);
        assert_eq!(mine.prev_hash, tpl.prev_hash);
        assert_eq!(mine.version, mining::BLOCK_VERSION);
        assert_eq!(mine.bits, tpl.bits, "bits at height {}", tpl.height);
        assert_eq!(mine.min_time, tpl.min_time);
        assert_eq!(mine.seed_hash, tpl.seed_hash);
        assert_eq!(mine.next_seed_hash, tpl.next_seed_hash);
        assert_eq!(mine.coinbase_value, tpl.coinbase_value);
        assert_eq!(job::block_time(&mine, time), Some(tpl.time));
        bits.insert(mine.bits);
        // The same block, byte for byte, but for the nonce.
        let extra = b"/lataris-miner-android/";
        let mut block = mine.block(&payee, extra, tpl.time);
        assert_eq!(block, mining::assemble(&tpl, &payee, extra));
        assert!(mining::solve(&mut block.header, &next.seed, u64::MAX));
        job::check_found(
            &block,
            &next,
            p,
            now(),
            ltr_consensus::pow::engine().unwrap().as_ref(),
        )
        .unwrap();
        node.submit_block(&block).unwrap();
        assert_eq!(
            node.state().chain.tip().hash,
            block.hash(),
            "the node takes it"
        );
        assert_eq!(
            chain
                .connect(&[block.header], &mut branch, &[], now())
                .unwrap(),
            Connected::Extended {
                from: tpl.height,
                to: tpl.height
            }
        );
        time = tpl.time + gaps[usize::try_from(i).unwrap() % gaps.len()];
    }
    assert!(bits.len() >= 3, "ASERT moved the difficulty: {bits:x?}");
}
