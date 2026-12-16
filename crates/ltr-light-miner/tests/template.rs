//! The work equals a real `latarisd`'s `getblocktemplate` for an empty block: at every height from
//! genesis to past the first RandomX key change (regtest: a key every 64 blocks, 8 behind), the
//! light client's header chain gives the same height, parent, version, `bits`, earliest time, key,
//! next key and coinbase value, with the real RandomX-LTR engine checking the headers.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

mod support;

use std::collections::HashSet;

use ltr_consensus::testkit::TestKey;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ltr_light::{Light, LightConfig};
use ltr_light_miner::{COINBASE_TAG, Config, job};
use ltr_miner::work::Job;
use serde_json::json;
use support::{NET, address, deadline, height, mine_to, node};

#[test]
fn the_work_is_the_node_s_template_at_every_height_across_a_key_change() {
    // The node's blocks carry RandomX-LTR: the light client checks them with the same engine.
    ltr_randomx::RandomxEngine::install(2).expect("the RandomX engine first");
    deadline(900, |dir| {
        let n = node(dir, "node");
        let mut cfg = LightConfig::new(NET, dir.join("light"));
        cfg.headers_only = true;
        cfg.connect = vec![n.p2p_addr()];
        cfg.dns_seeds.clear();
        cfg.fixed_seeds.clear();
        let light = Light::start(cfg).unwrap();
        let p = ltr_consensus::params(NET);
        let lock = TestKey::new(9).lock();
        let (mut keys, mut next_keys) = (HashSet::new(), 0);
        for h in 0..=80u32 {
            if h > 0 {
                mine_to(&n, 1, &lock);
            }
            ltr_functional_tests::wait_until("the header tip", 60, || {
                light.status().tip.map(|t| t.height) == Some(h)
            });
            let next = light.next_block().unwrap();
            let mine = job::job(&next, p, 1).unwrap();
            let node = Job::from_template(&n.call("getblocktemplate", json!([])), 1).unwrap();
            assert_eq!(mine.height, node.height);
            assert_eq!(mine.prev_hash, node.prev_hash, "height {}", node.height);
            assert_eq!(mine.version, node.version);
            assert_eq!(mine.bits, node.bits);
            assert_eq!(mine.target, node.target);
            assert_eq!(mine.min_time, node.min_time, "height {}", node.height);
            assert_eq!(mine.seed_hash, node.seed_hash, "height {}", node.height);
            assert_eq!(
                mine.next_seed_hash, node.next_seed_hash,
                "height {}",
                node.height
            );
            assert_eq!(mine.coinbase_value, node.coinbase_value);
            assert!(node.txs.is_empty() && node.fees.units() == 0);
            keys.insert(mine.seed_hash);
            next_keys += usize::from(mine.next_seed_hash.is_some());
        }
        assert!(keys.len() >= 2, "a key change was crossed");
        assert!(next_keys > 0, "the next key was announced");
        light.shutdown();
    });
}

/// Whether a thread of a miner (`ltr-light-miner`, `ltr-light-miner-N`: 15 bytes in `comm`) runs in
/// this process.
fn miner_thread_running() -> bool {
    std::fs::read_dir("/proc/self/task").is_ok_and(|tasks| {
        tasks.flatten().any(|t| {
            std::fs::read_to_string(t.path().join("comm"))
                .is_ok_and(|c| c.starts_with("ltr-light-mine"))
        })
    })
}

#[test]
fn the_printed_work_is_the_node_s_template_and_nothing_is_hashed() {
    ltr_randomx::RandomxEngine::install(2).expect("the RandomX engine first");
    deadline(300, |dir| {
        let n = node(dir, "node");
        let lock = TestKey::new(9).lock();
        mine_to(&n, 75, &lock);
        let payout = TestKey::new(4).lock();
        let mut config = Config::new(NET, address(&payout), dir.join("work"));
        config.peers_override = Some(vec![n.p2p_addr()]);
        // Watch the threads for as long as the work is being made.
        let done = Arc::new(AtomicBool::new(false));
        let seen = {
            let done = Arc::clone(&done);
            std::thread::spawn(move || {
                let mut seen = false;
                while !done.load(Ordering::Relaxed) {
                    seen |= miner_thread_running();
                    std::thread::sleep(Duration::from_millis(5));
                }
                seen
            })
        };
        let w = ltr_light_miner::work(&config, Duration::from_secs(120)).unwrap();
        done.store(true, Ordering::Relaxed);
        assert!(!seen.join().unwrap(), "a miner thread started");

        let node_job = Job::from_template(&n.call("getblocktemplate", json!([])), 1).unwrap();
        assert_eq!(w.height, 76);
        assert_eq!(w.height, node_job.height);
        assert_eq!(w.prev_hash, node_job.prev_hash);
        assert_eq!(w.version, node_job.version);
        assert_eq!(w.bits, node_job.bits);
        assert_eq!(w.target, node_job.target);
        assert_eq!(w.min_time, node_job.min_time);
        assert!(w.time >= w.min_time);
        assert_eq!(w.seed_hash, node_job.seed_hash);
        assert_eq!(w.next_seed_hash, node_job.next_seed_hash);
        assert_eq!(w.coinbase_value, node_job.coinbase_value);
        // The block thread 0 searches first: the node's own shape for an empty block.
        assert_eq!(w.block, node_job.block(&payout, &w.coinbase_extra, w.time));
        assert_eq!(w.block.header.nonce, 0);
        assert_eq!(w.coinbase_extra.len(), COINBASE_TAG.len() + 8 + 2 + 8);
        assert!(w.coinbase_extra.starts_with(COINBASE_TAG));
        // Nothing was sent or kept.
        assert_eq!(height(&n), 75);
        assert!(!dir.join("work").join("regtest").join("found.json").exists());
    });
}
