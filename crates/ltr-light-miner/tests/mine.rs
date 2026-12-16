//! The miner end to end against a real regtest `latarisd`: it follows the node's headers, mines a
//! block paying the address it was given, sends it over P2P, the node takes it and the block shows
//! as in the chain; a longer chain from elsewhere then replaces it and it shows as lost. And the
//! controls: pause, resume, threads, stop in time.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

mod support;

use std::net::TcpListener;
use std::time::{Duration, Instant};

use ltr_consensus::testkit::TestKey;
use ltr_functional_tests::wait_until;
use ltr_light_miner::{
    COINBASE_TAG, Config, Error, FoundState, Miner, STOP_WITHIN, State, max_threads,
};
use ltr_primitives::{Address, Block, Network};
use serde_json::json;
use support::{NET, address, deadline, height, latarisd, mine_to, node};

/// An address nothing listens on.
fn closed() -> std::net::SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
}

#[test]
fn a_found_block_is_taken_by_the_node_then_lost_to_a_longer_chain() {
    deadline(900, |dir| {
        let a = node(dir, "a");
        let b = node(dir, "b");
        let other = TestKey::new(1).lock();
        mine_to(&a, 10, &other);
        let payout = TestKey::new(2).lock();
        let mut c = Config::new(NET, address(&payout), dir.join("miner"));
        c.peers_override = Some(vec![a.p2p_addr()]);
        let miner = Miner::start(c.clone()).unwrap();
        wait_until("a found block in the node's chain", 300, || {
            miner
                .status()
                .found
                .iter()
                .any(|f| f.state == FoundState::InChain)
        });
        // Regtest's difficulty is nothing: stop at the first blocks and let them settle.
        miner.pause();
        wait_until("the miner and the node agree", 60, || {
            let s = miner.status();
            s.state == State::Paused
                && s.height == Some(height(&a))
                && s.found.iter().all(|f| f.state == FoundState::InChain)
        });
        std::thread::sleep(Duration::from_secs(2));
        let found = miner.status().found;
        assert_eq!(height(&a), 10 + u32::try_from(found.len()).unwrap());
        for f in &found {
            assert_eq!(a.call("getblockhash", json!([f.height])), json!(f.hash));
            let raw = a.call("getblock", json!([f.hash, 0]));
            let block: Block =
                ltr_primitives::decode(&hex::decode(raw.as_str().unwrap()).unwrap()).unwrap();
            assert_eq!(block.txs.len(), 1, "an empty block");
            let cb = &block.txs[0];
            assert_eq!(cb.lock_time, u64::from(f.height));
            assert_eq!(cb.outputs.len(), 1);
            assert_eq!(cb.outputs[0].lock, payout, "it pays the address given");
            assert_eq!(
                cb.outputs[0].value,
                ltr_consensus::params(NET).subsidy(f.height)
            );
            assert!(cb.inputs[0].witness.0[0].starts_with(COINBASE_TAG));
        }

        // A longer chain mined elsewhere: the node moves to it, and every found block is lost.
        let tip = height(&a);
        mine_to(&b, tip + 3, &other);
        a.connect(&b);
        wait_until("the node follows the longer chain", 120, || {
            a.tip() == b.tip()
        });
        wait_until("every found block lost", 120, || {
            let s = miner.status();
            s.height == Some(tip + 3) && s.found.iter().all(|f| f.state == FoundState::Lost)
        });
        let t = Instant::now();
        miner.stop();
        assert!(t.elapsed() <= STOP_WITHIN, "{:?}", t.elapsed());
        assert_eq!(miner.status().state, State::Error("stopped".into()));
        let lost = miner.status().found;
        drop(miner);

        // The record stays with the data directory.
        c.peers_override = Some(vec![closed()]);
        let again = Miner::start(c).unwrap();
        assert_eq!(again.status().found, lost);
        again.stop();
    });
}

#[test]
fn a_miner_without_peers_pauses_resumes_takes_threads_and_stops_in_time() {
    let dir = tempfile::tempdir().unwrap();
    let lock = TestKey::new(3).lock();
    let mut config = Config::new(NET, address(&lock), dir.path().to_path_buf());
    config.threads = 2;
    config.peers_override = Some(vec![closed()]);

    // An address of another network is refused before anything starts.
    let mut wrong = config.clone();
    wrong.payout_address = Address::from_lock(&lock, Network::Main)
        .unwrap()
        .to_string();
    let Err(Error::Address(err)) = Miner::start(wrong) else {
        panic!("a main address taken on regtest");
    };
    assert!(err.contains("rlt1"), "{err}");
    assert!(!dir.path().join("regtest").exists());

    let miner = Miner::start(config).unwrap();
    let status = miner.status();
    assert_eq!(status.state, State::Starting);
    assert_eq!(status.threads, 2.min(max_threads()));
    assert!(status.hashrate_hs.abs() < f64::EPSILON);
    assert_eq!(status.maturity_blocks, 100);
    assert_eq!(status.launch, None, "regtest has no launch period");
    assert!(dir.path().join("regtest").join("light").is_dir());

    miner.set_threads(0);
    assert_eq!(miner.status().threads, 1);
    miner.set_threads(usize::MAX);
    assert_eq!(miner.status().threads, max_threads());
    miner.pause();
    assert_eq!(miner.status().state, State::Paused);
    miner.resume();
    assert_eq!(miner.status().state, State::Starting);

    let started = Instant::now();
    miner.stop();
    assert!(started.elapsed() <= STOP_WITHIN, "{:?}", started.elapsed());
    assert_eq!(miner.status().state, State::Error("stopped".into()));
    let started = Instant::now();
    miner.stop();
    miner.set_threads(1);
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "a second stop does nothing"
    );
    assert_eq!(miner.status().threads, max_threads());
    // Paused after a stop is still stopped.
    miner.pause();
    assert_eq!(miner.status().state, State::Error("stopped".into()));
}

#[test]
fn a_clock_hours_off_the_network_s_says_so_and_mines_nothing() {
    deadline(300, |dir| {
        // The node's clock runs three hours ahead: to the miner, its own clock is three hours
        // behind the network's, and the node's newest headers are too new for it.
        let n = ltr_functional_tests::Daemon::start(
            &latarisd(),
            &dir.join("ahead"),
            &["--mocktime-offset", "10800"],
        );
        mine_to(&n, 5, &TestKey::new(1).lock());
        let mut c = Config::new(NET, address(&TestKey::new(2).lock()), dir.join("miner"));
        c.peers_override = Some(vec![n.p2p_addr()]);
        let miner = Miner::start(c).unwrap();
        wait_until("the clock reported wrong", 60, || {
            matches!(
                miner.status().state,
                State::ClockWrong { offset_secs } if (offset_secs + 10_800).abs() < 120
            )
        });
        miner.pause();
        assert!(
            matches!(miner.status().state, State::ClockWrong { .. }),
            "a pause does not hide it"
        );
        assert!(miner.status().hashrate_hs.abs() < f64::EPSILON);
        assert_eq!(miner.status().found, Vec::new(), "nothing found");
        assert_eq!(height(&n), 5, "nothing was sent");
        miner.stop();
    });
}
