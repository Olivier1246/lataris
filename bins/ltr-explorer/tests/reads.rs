//! The explorer's reads of blocks and transactions from the node, against a real node (regtest,
//! in-process) behind a counting stand-in: the stand-in counts `getblock` and
//! `getrawtransaction`, can slow them down so requests overlap, and can fail them.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use ltr_consensus::testkit::TestKey;
use ltr_explorer::index::Index;
use ltr_explorer::node::NodeClient;
use ltr_explorer::sync::sync_once;
use ltr_explorer::wallet::{WalletConfig, WalletService};
use ltr_explorer::{Explorer, api};
use ltr_node::{Node, NodeConfig};
use ltr_primitives::{BlockHash, Network, Txid};
use ltr_rpc::Auth;
use ltr_rpc::client::Client;
use serde_json::{Value, json};
use tokio::sync::Notify;

/// What the stand-in counts and does to the reads it passes on.
#[derive(Default)]
struct Reads {
    blocks: AtomicU64,
    txs: AtomicU64,
    /// Each read waits this long (milliseconds) before the node answers.
    delay_ms: AtomicU64,
    /// Reads still to fail (HTTP 503).
    fail: Mutex<u64>,
}

impl Reads {
    fn reset(&self) {
        self.blocks.store(0, Ordering::SeqCst);
        self.txs.store(0, Ordering::SeqCst);
    }
}

async fn count(State(reads): State<Arc<Reads>>, req: Request, next: Next) -> Response {
    let (parts, body) = req.into_parts();
    let bytes = axum::body::to_bytes(body, 1 << 20).await.unwrap();
    let method = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|v| v.get("method").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    let counter = match method.as_str() {
        "getblock" => Some(&reads.blocks),
        "getrawtransaction" => Some(&reads.txs),
        _ => None,
    };
    if let Some(c) = counter {
        c.fetch_add(1, Ordering::SeqCst);
        let delay = reads.delay_ms.load(Ordering::SeqCst);
        if delay > 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        let fail = {
            let mut left = reads.fail.lock().unwrap();
            let fail = *left > 0;
            *left = left.saturating_sub(1);
            fail
        };
        if fail {
            return (StatusCode::SERVICE_UNAVAILABLE, "failing on purpose").into_response();
        }
    }
    next.run(Request::from_parts(parts, Body::from(bytes)))
        .await
}

struct Server {
    rt: tokio::runtime::Runtime,
    url: String,
    node: Arc<Node>,
    reads: Arc<Reads>,
    dir: tempfile::TempDir,
}

impl Server {
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("tmp");
        let node = Arc::new(
            Node::open(NodeConfig::new(dir.path().join("node"), Network::Regtest)).expect("node"),
        );
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("runtime");
        let reads = Arc::new(Reads::default());
        let auth = Arc::new(Auth::user_password("u", "p"));
        let app = ltr_rpc::router(Arc::clone(&node), None, auth, Arc::new(Notify::new())).layer(
            axum::middleware::from_fn_with_state(Arc::clone(&reads), count),
        );
        let listener = rt
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .expect("bind");
        let url = format!("http://{}/", listener.local_addr().expect("addr"));
        rt.spawn(async move { axum::serve(listener, app).await });
        Self {
            rt,
            url,
            node,
            reads,
            dir,
        }
    }

    fn explorer(&self, name: &str, wallet: Option<WalletConfig>) -> Arc<Explorer> {
        let index = Index::open(
            &self.dir.path().join(format!("{name}.redb")),
            ltr_consensus::params(Network::Regtest),
        )
        .expect("index");
        let mut ex = Explorer::new(
            ltr_consensus::params(Network::Regtest),
            index,
            NodeClient::new(Client::with_user(
                &self.url,
                "u",
                "p",
                Duration::from_secs(30),
            )),
        );
        if let Some(cfg) = wallet {
            ex = ex.with_wallet_api(WalletService::new(cfg, None));
        }
        let ex = Arc::new(ex);
        sync_once(&ex, &AtomicBool::new(false)).expect("sync");
        self.reads.reset();
        ex
    }

    fn serve(&self, ex: &Arc<Explorer>) -> String {
        // Each request names its visitor (`X-Forwarded-For`), as many visitors would.
        let app = api::router_with(
            Arc::clone(ex),
            None,
            None,
            api::SiteOrigins::default(),
            api::ClientIp {
                header: Some("x-forwarded-for".into()),
                trusted: vec![std::net::Ipv4Addr::LOCALHOST.into()],
            },
            api::VisitorCaps::default(),
        );
        let listener = self
            .rt
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        self.rt.spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
        });
        base
    }

    fn hash(&self, height: u32) -> BlockHash {
        self.node.state().chain.block_hash(height).expect("height")
    }

    fn coinbase(&self, height: u32) -> Txid {
        let st = self.node.state();
        let hash = st.chain.block_hash(height).expect("height");
        st.chain.read_block(&hash).unwrap().unwrap().txs[0].txid()
    }
}

type Reply = (u16, Option<String>, Value);

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_idle_connections(0)
        .build()
        .into()
}

fn finish(r: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Reply {
    let mut r = r.expect("http");
    let retry = r
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let status = r.status().as_u16();
    let text = r.body_mut().read_to_string().unwrap_or_default();
    (
        status,
        retry,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

fn get(url: &str) -> Reply {
    finish(agent().get(url).call())
}

/// A GET from the visitor `n`.
fn get_as(n: usize, url: &str) -> Reply {
    finish(
        agent()
            .get(url)
            .header(
                "x-forwarded-for",
                format!("10.0.{}.{}", n / 250, n % 250 + 1),
            )
            .call(),
    )
}

fn post(url: &str, body: &Value) -> Reply {
    finish(
        agent()
            .post(url)
            .header("content-type", "application/json")
            .send(body.to_string()),
    )
}

/// `n` GETs of `url` sent at the same moment by `n` visitors, each from its own thread.
fn at_once(n: usize, url: &str) -> Vec<Reply> {
    let start = Arc::new(Barrier::new(n));
    let threads: Vec<_> = (0..n)
        .map(|i| {
            let (start, url) = (Arc::clone(&start), url.to_owned());
            std::thread::spawn(move || {
                start.wait();
                get_as(i, &url)
            })
        })
        .collect();
    threads.into_iter().map(|t| t.join().unwrap()).collect()
}

#[test]
fn one_block_is_read_once_for_32_simultaneous_requests() {
    let s = Server::start();
    s.node
        .generate(3, &TestKey::new(1).lock(), 1_000_000)
        .unwrap();
    let ex = s.explorer("block", None);
    let base = s.serve(&ex);
    s.reads.delay_ms.store(500, Ordering::SeqCst);
    let replies = at_once(32, &format!("{base}/api/block/{}", s.hash(2)));
    assert_eq!(
        s.reads.blocks.load(Ordering::SeqCst),
        1,
        "one read of the block, shared by every request"
    );
    for (status, _, v) in &replies {
        assert_eq!(*status, 200, "{v}");
        assert_eq!(v["height"], 2);
    }
}

#[test]
fn one_transaction_is_read_once_for_32_simultaneous_requests() {
    let s = Server::start();
    s.node
        .generate(3, &TestKey::new(1).lock(), 1_000_000)
        .unwrap();
    let ex = s.explorer("tx", None);
    let base = s.serve(&ex);
    s.reads.delay_ms.store(500, Ordering::SeqCst);
    let replies = at_once(32, &format!("{base}/api/tx/{}", s.coinbase(2)));
    assert_eq!(s.reads.txs.load(Ordering::SeqCst), 1, "one read, shared");
    for (status, _, v) in &replies {
        assert_eq!(*status, 200, "{v}");
        assert_eq!(v["txid"], s.coinbase(2).to_string());
    }
}

#[test]
fn a_failed_read_wakes_its_waiters_and_is_not_kept() {
    let s = Server::start();
    s.node
        .generate(3, &TestKey::new(1).lock(), 1_000_000)
        .unwrap();
    let ex = s.explorer("fail", None);
    let base = s.serve(&ex);
    let url = format!("{base}/api/block/{}", s.hash(2));
    s.reads.delay_ms.store(500, Ordering::SeqCst);
    *s.reads.fail.lock().unwrap() = 1;
    let started = std::time::Instant::now();
    let replies = at_once(8, &url);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "nobody waits for a read that failed"
    );
    assert_eq!(s.reads.blocks.load(Ordering::SeqCst), 1, "one read, failed");
    for (status, _, v) in &replies {
        assert_eq!(*status, 503, "{v}");
    }
    // The failure was not kept: the next request reads again, and succeeds.
    s.reads.delay_ms.store(0, Ordering::SeqCst);
    let (status, _, v) = get(&url);
    assert_eq!((status, &v["height"]), (200, &json!(2)), "{v}");
    assert_eq!(s.reads.blocks.load(Ordering::SeqCst), 2);
}

/// The hex length of the coinbase of block `height`.
fn coinbase_hex_len(s: &Server, height: u32) -> usize {
    use ltr_primitives::encode::Encode;
    let st = s.node.state();
    let hash = st.chain.block_hash(height).unwrap();
    hex::encode(st.chain.read_block(&hash).unwrap().unwrap().txs[0].encode()).len()
}

#[test]
fn the_wallet_reads_nothing_it_cannot_send_within_the_budget() {
    let s = Server::start();
    s.node
        .generate(3, &TestKey::new(1).lock(), 1_000_000)
        .unwrap();
    let one = coinbase_hex_len(&s, 2);
    let cfg = WalletConfig {
        rate_per_second: 0,
        byte_budget: (one - 1) as u64,
        ..WalletConfig::default()
    };
    let ex = s.explorer("budget", Some(cfg));
    let base = s.serve(&ex);
    let (status, retry, v) = post(
        &format!("{base}/api/wallet/v1/txs"),
        &json!({ "txids": [s.coinbase(2).to_string()] }),
    );
    assert_eq!(status, 429, "{v}");
    assert_eq!(v["code"], "byte_budget");
    assert!(retry.unwrap().parse::<u64>().unwrap() >= 1);
    assert_eq!(
        s.reads.txs.load(Ordering::SeqCst),
        0,
        "refused from the size in the index, before any read"
    );
}

#[test]
fn the_wallet_reads_nothing_past_its_response_cap() {
    let s = Server::start();
    s.node
        .generate(3, &TestKey::new(1).lock(), 1_000_000)
        .unwrap();
    let one = coinbase_hex_len(&s, 2);
    let cfg = WalletConfig {
        rate_per_second: 0,
        response_cap: one + one / 2,
        ..WalletConfig::default()
    };
    let ex = s.explorer("cap", Some(cfg));
    let base = s.serve(&ex);
    let (status, _, v) = post(
        &format!("{base}/api/wallet/v1/txs"),
        &json!({ "txids": [s.coinbase(1).to_string(), s.coinbase(2).to_string()] }),
    );
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["txs"].as_array().unwrap().len(), 1);
    assert_eq!(v["truncated"], true);
    assert_eq!(
        s.reads.txs.load(Ordering::SeqCst),
        1,
        "only the transaction that is sent is read"
    );
}

#[test]
fn parallel_wallet_requests_read_only_what_the_budget_pays_for_and_it_stays_exact() {
    let s = Server::start();
    s.node
        .generate(50, &TestKey::new(1).lock(), 1_000_000)
        .unwrap();
    let one = (1..=50).map(|h| coinbase_hex_len(&s, h)).max().unwrap();
    // Five transactions' worth for one visitor.
    let cfg = WalletConfig {
        rate_per_second: 0,
        byte_budget: (one * 5 + one / 2) as u64,
        ..WalletConfig::default()
    };
    let ex = s.explorer("burst", Some(cfg));
    let base = s.serve(&ex);
    let url = format!("{base}/api/wallet/v1/txs");
    s.reads.delay_ms.store(300, Ordering::SeqCst);
    let start = Arc::new(Barrier::new(40));
    let threads: Vec<_> = (1..=40u32)
        .map(|h| {
            let (start, url) = (Arc::clone(&start), url.clone());
            let txid = s.coinbase(h).to_string();
            std::thread::spawn(move || {
                start.wait();
                // A refused request's connection may be closed before its body is read; Windows then
                // tells the client of an aborted connection, not of the 429. Refused either way: that
                // nothing paid for is lost is checked below (every read was sent).
                match agent().post(&url).send_json(json!({ "txids": [txid] })) {
                    Err(ureq::Error::Io(_)) => (429, None, Value::Null),
                    r => finish(r),
                }
            })
        })
        .collect();
    let replies: Vec<Reply> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    let reads = s.reads.txs.load(Ordering::SeqCst);
    assert!(reads <= 5, "{reads} reads for a budget of five");
    let sent = replies
        .iter()
        .filter(|(status, _, v)| {
            *status == 200 && v["txs"].as_array().is_some_and(|t| t.len() == 1)
        })
        .count();
    for (status, _, v) in &replies {
        assert!(matches!(status, 200 | 429), "{status} {v}");
    }
    assert_eq!(sent as u64, reads, "every read was sent");
    // The budget is exact: what is left is five less those sent, refunds included.
    s.reads.delay_ms.store(0, Ordering::SeqCst);
    let left = 5 - sent;
    let more: Vec<String> = (41..41 + u32::try_from(left).unwrap())
        .map(|h| s.coinbase(h).to_string())
        .collect();
    if !more.is_empty() {
        let (status, _, v) = post(&url, &json!({ "txids": more }));
        assert_eq!(status, 200, "{v}");
        assert_eq!(
            (v["txs"].as_array().unwrap().len(), &v["truncated"]),
            (left, &json!(false)),
            "{v}"
        );
    }
    let (status, _, v) = post(&url, &json!({ "txids": [s.coinbase(50).to_string()] }));
    assert_eq!((status, &v["code"]), (429, &json!("byte_budget")), "{v}");
}
