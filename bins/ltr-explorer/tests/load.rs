//! A load test of the explorer's reads from the node (finding E-1): many heavy blocks on regtest
//! (in-process node), each asked for at the same moment, with the process's peak memory
//! recorded, and the time of ordinary requests. Run by hand, alone (Linux):
//!
//! ```text
//! cargo test -p ltr-explorer --test load -- --ignored --nocapture
//! ```

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_precision_loss
)]

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use ltr_consensus::testkit::TestKey;
use ltr_explorer::index::Index;
use ltr_explorer::node::NodeClient;
use ltr_explorer::sync::sync_once;
use ltr_explorer::{Explorer, api};
use ltr_node::{Node, NodeConfig, mining};
use ltr_primitives::{Amount, BlockHash, Network, OutputLock, TxOut, Txid};
use ltr_rpc::Auth;
use ltr_rpc::client::Client;
use tokio::sync::Notify;

/// Heavy blocks, each asked for at once.
const HEAVY: usize = 70;
/// Data outputs of 80 bytes in each heavy block's coinbase: about 1.5 MB a block.
const OUTPUTS: usize = 16_600;
/// Ordinary blocks, for the timing of ordinary requests.
const LIGHT: u32 = 30;

/// A field of `/proc/self/status`, in kB.
fn status_kb(field: &str) -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    s.lines()
        .find_map(|l| l.strip_prefix(field))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .unwrap()
}

/// Mine a block whose coinbase pays `payee` and carries `OUTPUTS` data outputs.
fn heavy_block(node: &Node, payee: &OutputLock, n: usize) -> BlockHash {
    let t = mining::template(&node.state(), ltr_node::now());
    let mut extra = t.height.to_le_bytes().to_vec();
    extra.extend_from_slice(&u32::try_from(n).unwrap().to_le_bytes());
    let mut block = mining::assemble(&t, payee, &extra);
    let data = OutputLock::data(&[0x5a; 80]).unwrap();
    block.txs[0].outputs.extend((0..OUTPUTS).map(|_| TxOut {
        value: Amount::ZERO,
        lock: data.clone(),
    }));
    mining::update_roots(&mut block);
    assert!(mining::solve(&mut block.header, &t.seed_hash, 1_000_000));
    node.submit_block(&block).expect("heavy block accepted");
    block.hash()
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_idle_connections(0)
        .timeout_global(Some(Duration::from_secs(120)))
        .build()
        .into()
}

fn get(url: &str) -> u16 {
    get_as(0, url)
}

/// A GET from the visitor `n` (`X-Forwarded-For`).
fn get_as(n: usize, url: &str) -> u16 {
    let mut r = agent()
        .get(url)
        .header(
            "x-forwarded-for",
            format!("10.0.{}.{}", n / 250, n % 250 + 1),
        )
        .call()
        .expect("http");
    let _ = r.body_mut().read_to_vec();
    r.status().as_u16()
}

/// Every URL asked for at the same moment; the statuses, counted.
fn at_once(urls: Vec<String>) -> Vec<(u16, usize)> {
    let start = Arc::new(Barrier::new(urls.len()));
    let threads: Vec<_> = urls
        .into_iter()
        .enumerate()
        .map(|(n, url)| {
            let start = Arc::clone(&start);
            std::thread::spawn(move || {
                start.wait();
                get_as(n, &url)
            })
        })
        .collect();
    let mut counts: Vec<(u16, usize)> = Vec::new();
    for t in threads {
        let s = t.join().unwrap();
        match counts.iter_mut().find(|(k, _)| *k == s) {
            Some(c) => c.1 += 1,
            None => counts.push((s, 1)),
        }
    }
    counts.sort_unstable();
    counts
}

#[test]
#[ignore = "a load test: run by hand, alone (see the file's header)"]
#[allow(clippy::too_many_lines)] // one scenario, read top to bottom
fn many_heavy_blocks_asked_for_at_once() {
    let dir = tempfile::tempdir().expect("tmp");
    let node = Arc::new(
        Node::open(NodeConfig::new(dir.path().join("node"), Network::Regtest)).expect("node"),
    );
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let auth = Arc::new(Auth::user_password("u", "p"));
    let app = ltr_rpc::router(Arc::clone(&node), None, auth, Arc::new(Notify::new()));
    let listener = rt
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    rt.spawn(async move { axum::serve(listener, app).await });

    let payee = TestKey::new(1).lock();
    node.generate(LIGHT, &payee, 1_000_000).unwrap();
    let heavy: Vec<BlockHash> = (0..HEAVY).map(|n| heavy_block(&node, &payee, n)).collect();
    let coinbase = |hash: &BlockHash| -> Txid {
        node.state().chain.read_block(hash).unwrap().unwrap().txs[0].txid()
    };
    let light_coinbases: Vec<Txid> = (1..=LIGHT)
        .map(|h| {
            let hash = node.state().chain.block_hash(h).unwrap();
            coinbase(&hash)
        })
        .collect();
    let heavy_coinbases: Vec<Txid> = heavy.iter().map(coinbase).collect();

    let params = ltr_consensus::params(Network::Regtest);
    let ex = Arc::new(Explorer::new(
        params,
        Index::open(&dir.path().join("index.redb"), params).unwrap(),
        NodeClient::new(Client::with_user(&url, "u", "p", Duration::from_secs(60))),
    ));
    sync_once(&ex, &AtomicBool::new(false)).unwrap();
    let app = api::router_with(
        Arc::clone(&ex),
        None,
        None,
        api::SiteOrigins::default(),
        api::ClientIp {
            header: Some("x-forwarded-for".into()),
            trusted: vec![std::net::Ipv4Addr::LOCALHOST.into()],
        },
        api::VisitorCaps::default(),
    );
    let listener = rt
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    rt.spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
    });

    // Ordinary requests, one after another: each block and its coinbase once (read from the
    // node), then five more times (from the caches), and the summary.
    let t = Instant::now();
    for h in 1..=LIGHT {
        assert_eq!(get(&format!("{base}/api/block/{h}")), 200);
        assert_eq!(
            get(&format!(
                "{base}/api/tx/{}",
                light_coinbases[h as usize - 1]
            )),
            200
        );
    }
    let cold = t.elapsed();
    let t = Instant::now();
    for _ in 0..5 {
        for h in 1..=LIGHT {
            assert_eq!(get(&format!("{base}/api/block/{h}")), 200);
            assert_eq!(
                get(&format!(
                    "{base}/api/tx/{}",
                    light_coinbases[h as usize - 1]
                )),
                200
            );
        }
    }
    let warm = t.elapsed();
    let t = Instant::now();
    for _ in 0..100 {
        assert_eq!(get(&format!("{base}/api/summary")), 200);
    }
    let summary = t.elapsed();

    let rss_before = status_kb("VmRSS:");
    std::fs::write("/proc/self/clear_refs", "5").expect("reset the peak");
    let t = Instant::now();
    let blocks = at_once(
        heavy
            .iter()
            .map(|h| format!("{base}/api/block/{h}"))
            .collect(),
    );
    let blocks_time = t.elapsed();
    let peak_blocks = status_kb("VmHWM:");
    let t = Instant::now();
    let txs = at_once(
        heavy_coinbases
            .iter()
            .map(|t| format!("{base}/api/tx/{t}"))
            .collect(),
    );
    let txs_time = t.elapsed();
    let peak = status_kb("VmHWM:");
    let rss_after = status_kb("VmRSS:");
    let mb = |kb: u64| kb as f64 / 1024.0;
    println!(
        "LOAD {HEAVY} heavy blocks of about {:.1} MB, all asked for at once",
        (OUTPUTS * 90) as f64 / 1e6
    );
    println!("LOAD resident before: {:.0} MB", mb(rss_before));
    println!(
        "LOAD blocks: statuses {blocks:?} in {:.1} s; peak {:.0} MB (+{:.0} MB)",
        blocks_time.as_secs_f64(),
        mb(peak_blocks),
        mb(peak_blocks.saturating_sub(rss_before))
    );
    println!(
        "LOAD transactions: statuses {txs:?} in {:.1} s; peak so far {:.0} MB (+{:.0} MB)",
        txs_time.as_secs_f64(),
        mb(peak),
        mb(peak.saturating_sub(rss_before))
    );
    println!(
        "LOAD resident after: {:.0} MB (+{:.0} MB kept)",
        mb(rss_after),
        mb(rss_after.saturating_sub(rss_before))
    );
    println!(
        "LOAD ordinary requests: {} cold in {:.0} ms ({:.2} ms each), {} warm in {:.0} ms ({:.2} ms each), 100 summaries in {:.0} ms",
        LIGHT * 2,
        cold.as_secs_f64() * 1e3,
        cold.as_secs_f64() * 1e3 / f64::from(LIGHT * 2),
        LIGHT * 10,
        warm.as_secs_f64() * 1e3,
        warm.as_secs_f64() * 1e3 / f64::from(LIGHT * 10),
        summary.as_secs_f64() * 1e3,
    );
}
