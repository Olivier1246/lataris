//! Solo mining over the light client (`README.md`): the core of the Lataris Miner app, usable on
//! Linux too.
//!
//! - **Headers only.** [`ltr_light`] follows the chain by its headers (every header checked as a
//!   full node checks it, RandomX on its window and samples, `docs/LIGHT.md`) and scans nothing:
//!   no wallet, no filters, no blocks.
//! - **Work from the header chain**, as a full node's `getblocktemplate` gives it for an empty
//!   block: the parent is the header tip, the `bits` and RandomX key are what the header checks
//!   demand of its child, the time is the clock but after the median of the last 11 and at most
//!   2 hours ahead, and the coinbase (`ltr-node`'s shape) pays the subsidy of that height, nothing
//!   during the launch period, to the payout address.
//! - **Hashing** with `ltr-miner`'s RandomX-LTR search, light mode (256 MiB) by default, fast mode
//!   (the 2 GiB dataset) when asked. In light mode the cache is the one the light client checks
//!   headers with, when this process's engine is the crate's own.
//! - **A found block** is checked as a node checks it (its proof of work by the reference path
//!   too), then sent as a P2P `block` message to every connected full node ([P2P-5]), and
//!   followed: [`FoundState::Sent`], then [`FoundState::InChain`] once the header chain holds it at
//!   its height, or [`FoundState::Lost`] when another block holds that height.
//!
//! The API: [`Miner::start`] with a [`Config`], then [`Miner::status`] (a [`Status`], serde for the
//! app), [`Miner::set_threads`], [`Miner::pause`], [`Miner::resume`] and [`Miner::stop`].
#![forbid(unsafe_code)]

pub mod job;

mod found;
mod pow;
mod rates;
mod run;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ltr_consensus::Params;
use ltr_light::{Light, LightConfig};
use ltr_primitives::{Address, Amount, Block, BlockHash, Network, OutputLock};
use serde::{Deserialize, Serialize};

use crate::found::FoundLog;
use crate::pow::Keys;
use crate::run::{Control, Shared, Snapshot};

/// The coinbase tag of a block this crate mines (in the coinbase witness, with a per-run salt and
/// each worker's extra nonce after it).
pub const COINBASE_TAG: &[u8] = b"/lataris-miner-android/";

/// Settings of one run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// The network: [`Network::Main`], the public test network [`Network::Devnet`] (shown as
    /// testnet), or [`Network::Regtest`] for tests.
    pub network: Network,
    /// Where found blocks pay: an address of `network` (`lt1…` on main, `tlt1…` on the testnet,
    /// `rlt1…` on regtest). Anything else is refused by [`Miner::start`] ([`check_address`]).
    pub payout_address: String,
    /// Hashing threads; clamped to `1..=`[`max_threads`].
    pub threads: usize,
    /// Light (256 MiB, the default) or fast (about 2.1 GiB).
    pub mode: Mode,
    /// Where the light client keeps its header chain, and the record of found blocks.
    pub data_dir: PathBuf,
    /// Connect to these peers only, instead of the network's seeds (regtest and tests).
    pub peers_override: Option<Vec<SocketAddr>>,
}

impl Config {
    /// One thread in light mode through `network`'s seeds, paying `payout_address`, files in
    /// `data_dir`.
    pub fn new(
        network: Network,
        payout_address: impl Into<String>,
        data_dir: impl Into<PathBuf>,
    ) -> Self {
        Self {
            network,
            payout_address: payout_address.into(),
            threads: 1,
            mode: Mode::Light,
            data_dir: data_dir.into(),
            peers_override: None,
        }
    }
}

/// How RandomX-LTR is computed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// The 256 MiB cache: slower (some tens of hashes a second per thread on a phone), and shared
    /// with the light client's header checks where it can be.
    #[default]
    Light,
    /// The 2,080 MiB dataset: about ten times faster, for machines with the memory.
    Fast,
}

/// Why a run could not start.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The payout address is not one of this network's (or not an address).
    #[error("payout address: {0}")]
    Address(String),
    /// A setting that cannot work.
    #[error("{0}")]
    Config(String),
    /// The light client could not start (its files, a thread).
    #[error("the light client: {0}")]
    Light(String),
    /// The proof-of-work engine could not be installed.
    #[error("proof of work: {0}")]
    Pow(String),
    /// The data directory could not be made.
    #[error("data directory: {0}")]
    Io(#[from] std::io::Error),
}

/// Where a run stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum State {
    /// No peer connected (at the start, or after every peer left): nothing is hashed.
    Starting,
    /// Following the header chain to the peers' tip; nothing is hashed yet.
    SyncingHeaders {
        /// The header tip's height.
        height: u32,
        /// The highest height a connected peer announced.
        target: u32,
    },
    /// Hashing on the header tip.
    Mining,
    /// Paused by [`Miner::pause`]: the threads wait, the RandomX cache is kept, headers still sync.
    Paused,
    /// This device's clock is more than [`CLOCK_TOLERANCE`] off the network's (the median of the
    /// peers' clocks), or so far behind that the chain's next block cannot be timed within two
    /// hours of it: nothing is hashed until the clock is set. Over two hours ahead, nodes refuse
    /// every block it would find ([BLK-8]); over two hours behind, the chain's newest headers are
    /// refused and the header chain stays behind.
    ClockWrong {
        /// This device's clock minus the network's, in seconds (above 0: ahead).
        offset_secs: i64,
    },
    /// Stopped by a fault it cannot get past (the light client's store failed, RandomX cannot run
    /// here, or [`Miner::stop`] was called): the message says which.
    Error(String),
}

/// What became of a found block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoundState {
    /// Sent to the connected full nodes; the header chain has no block at its height yet.
    Sent,
    /// The header chain holds it at its height. It pays once [`Status::maturity_blocks`] blocks
    /// are on top (check it on the explorer).
    InChain,
    /// Another block holds its height in the header chain (a block found first, or a
    /// reorganisation). It becomes [`FoundState::InChain`] again if the chain goes back to it.
    Lost,
}

/// A block this miner found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    /// Its height.
    pub height: u32,
    /// Its id, as the explorer shows it (hex).
    pub hash: String,
    /// What became of it.
    pub state: FoundState,
    /// When it was found (Unix seconds).
    pub found_at: u64,
}

/// The launch period of a network that has one (main: blocks 1 to 4,320 pay no subsidy, ADR 0013),
/// while it lasts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launch {
    /// The last block that pays nothing.
    pub last_free_height: u32,
    /// The first block that pays the subsidy.
    pub first_paid_height: u32,
    /// Blocks still to be mined before the first paid one (the next block's height to it).
    pub blocks_left: u32,
}

/// A run's status, for the app (serde: [`State`] is `{"kind": …, "detail": …}`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// Where the run stands.
    pub state: State,
    /// This miner's hashes per second over the last few seconds (0 when not hashing).
    pub hashrate_hs: f64,
    /// The network's hashes per second over its last 120 blocks, from their work and times (the
    /// explorer's estimate); `None` before block 2.
    pub network_hashrate_hs: Option<f64>,
    /// The header tip's height; `None` before the light client has opened its chain.
    pub height: Option<u32>,
    /// Connected peers.
    pub peers: usize,
    /// Hashing threads asked for.
    pub threads: usize,
    /// Blocks found in this data directory, newest last (the last 100).
    pub found: Vec<Found>,
    /// The launch period, while the next block still pays nothing; `None` on networks without
    /// one and once it is over.
    pub launch: Option<Launch>,
    /// Blocks on top of a found block before its reward can be spent (main 1,000, testnet 100).
    pub maturity_blocks: u32,
}

/// A running miner. Clones are not offered: hold it in an `Arc` to share it.
pub struct Miner {
    light: Arc<Light>,
    params: &'static Params,
    shared: Arc<Shared>,
    snapshot: Arc<Mutex<Snapshot>>,
    found_tx: Mutex<Sender<Block>>,
    threads: Mutex<Threads>,
    stopped: AtomicBool,
}

/// The threads a run started.
#[derive(Default)]
struct Threads {
    control: Option<JoinHandle<()>>,
    workers: Vec<JoinHandle<()>>,
}

impl std::fmt::Debug for Miner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Miner")
            .field("network", &self.params.network)
            .field("status", &self.status())
            .finish_non_exhaustive()
    }
}

impl Miner {
    /// Check the settings (the payout address first), start the light client (headers only) and
    /// the hashing threads, and return at once: the run starts in [`State::Starting`] and mines
    /// once the header chain has caught up with its peers.
    pub fn start(config: Config) -> Result<Self, Error> {
        let Config {
            network,
            payout_address,
            threads,
            mode,
            data_dir,
            peers_override,
        } = config;
        let payee = check_address(network, &payout_address)?;
        let threads = threads.clamp(1, max_threads());
        let dir = data_dir.join(network.name());
        std::fs::create_dir_all(&dir)?;
        let engine = pow::install().map_err(Error::Pow)?;
        let light = Light::start(light_config(network, &dir, peers_override))
            .map_err(|e| Error::Light(e.to_string()))?;
        let light = Arc::new(light);
        let prefix = run_prefix()?;
        let keys = Keys::new(mode, engine, max_threads());
        tracing::info!(
            network = network.user_name(),
            mode = ?mode,
            threads,
            shared_cache = keys.is_shared(),
            "the light miner starts"
        );
        let params = ltr_consensus::params(network);
        let shared = Arc::new(Shared::new(threads, prefix, payee, keys));
        let log = FoundLog::open(&dir.join("found.json"));
        let snapshot = Arc::new(Mutex::new(Snapshot {
            state: State::Starting,
            hashrate: 0.0,
            network: None,
            height: None,
            peers: 0,
            found: log.list().to_vec(),
            next_height: 1,
        }));
        let (found_tx, found_rx) = mpsc::channel();
        let miner = Self {
            light: Arc::clone(&light),
            params,
            shared: Arc::clone(&shared),
            snapshot: Arc::clone(&snapshot),
            found_tx: Mutex::new(found_tx),
            threads: Mutex::new(Threads::default()),
            stopped: AtomicBool::new(false),
        };
        let control = Control::new(light, params, shared, snapshot, found_rx, log);
        let handle = std::thread::Builder::new()
            .name("ltr-light-miner".into())
            .spawn(move || control.run())
            .map_err(|e| Error::Config(format!("could not start a thread: {e}")))?;
        miner.lock_threads().control = Some(handle);
        miner.spawn_workers(threads)?;
        Ok(miner)
    }

    fn lock_threads(&self) -> MutexGuard<'_, Threads> {
        self.threads.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Start hashing threads until there are `n` (they are never ended before [`Miner::stop`]:
    /// those above the thread count wait).
    fn spawn_workers(&self, n: usize) -> Result<(), Error> {
        let mut t = self.lock_threads();
        while t.workers.len() < n {
            let index = t.workers.len();
            let shared = Arc::clone(&self.shared);
            let found = self
                .found_tx
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            let h = std::thread::Builder::new()
                .name(format!("ltr-light-miner-{index}"))
                .spawn(move || run::worker(index, &shared, &found))
                .map_err(|e| Error::Config(format!("could not start a thread: {e}")))?;
            t.workers.push(h);
        }
        Ok(())
    }

    /// Where the run stands, without waiting for the light client.
    pub fn status(&self) -> Status {
        let snap = self
            .snapshot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let paused = self.shared.paused.load(Ordering::Relaxed);
        let state = match snap.state {
            s @ (State::Error(_) | State::ClockWrong { .. }) => s,
            _ if paused => State::Paused,
            s => s,
        };
        Status {
            hashrate_hs: if state == State::Mining {
                snap.hashrate
            } else {
                0.0
            },
            state,
            network_hashrate_hs: snap.network,
            height: snap.height,
            peers: snap.peers,
            threads: self.shared.threads.load(Ordering::Relaxed),
            found: snap.found,
            launch: job::launch(self.params, snap.next_height),
            maturity_blocks: self.params.coinbase_maturity,
        }
    }

    /// Hash on `n` threads from now on (clamped to `1..=`[`max_threads`]); the RandomX cache or
    /// dataset is kept.
    pub fn set_threads(&self, n: usize) {
        if self.stopped.load(Ordering::Relaxed) {
            return;
        }
        let n = n.clamp(1, max_threads());
        self.shared.threads.store(n, Ordering::Relaxed);
        if let Err(e) = self.spawn_workers(n) {
            tracing::warn!(error = %e, "fewer hashing threads than asked for");
        }
        self.shared.notify();
    }

    /// Stop hashing until [`Miner::resume`]: the threads wait, the RandomX cache or dataset is
    /// kept, the header chain keeps following the network.
    pub fn pause(&self) {
        self.shared.paused.store(true, Ordering::Relaxed);
        self.shared.notify();
    }

    /// Hash again after [`Miner::pause`].
    pub fn resume(&self) {
        self.shared.paused.store(false, Ordering::Relaxed);
        self.shared.notify();
    }

    /// Stop hashing and the light client, and wait for the threads, at most [`STOP_WITHIN`]
    /// (a thread inside a RandomX cache build ends when the build does). Afterwards the status is
    /// [`State::Error`] ("stopped"). Calling it again does nothing; dropping the miner calls it.
    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.notify();
        let end = Instant::now() + STOP_WITHIN;
        let all: Vec<JoinHandle<()>> = {
            let mut t = self.lock_threads();
            t.control
                .take()
                .into_iter()
                .chain(t.workers.drain(..))
                .collect()
        };
        while Instant::now() < end && all.iter().any(|h| !h.is_finished()) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let (done, late): (Vec<_>, Vec<_>) = all.into_iter().partition(JoinHandle::is_finished);
        for h in done {
            if h.join().is_err() {
                tracing::error!("a light miner thread panicked");
            }
        }
        if late.is_empty() {
            // Every thread has ended: nothing of RandomX's stays with this miner.
            self.shared.keys.release();
        } else {
            tracing::warn!(
                threads = late.len(),
                "threads still busy at the stop (a RandomX build): they end when it does, and a new run builds its own after that"
            );
            STOPPED
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend(late);
        }
        self.light.shutdown();
        let mut snap = self.snapshot.lock().unwrap_or_else(PoisonError::into_inner);
        snap.state = State::Error("stopped".into());
        snap.hashrate = 0.0;
        snap.peers = 0;
    }
}

impl Drop for Miner {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The light client's settings for a run on `network` in `dir` (the network's own folder): the
/// network's seeds and checkpoints, headers only, or `peers` alone when given.
fn light_config(network: Network, dir: &Path, peers: Option<Vec<SocketAddr>>) -> LightConfig {
    let mut light = LightConfig::new(network, dir.join("light"));
    light.headers_only = true;
    // Nothing is scanned: no filter or block is kept.
    light.filter_cache_bytes = 1 << 20;
    light.block_cache_bytes = 1 << 20;
    light.user_agent = concat!("/lataris-light-miner:", env!("CARGO_PKG_VERSION"), "/").into();
    if let Some(peers) = peers {
        light.connect = peers;
        light.dns_seeds.clear();
        light.fixed_seeds.clear();
    }
    light
}

/// The coinbase extra's prefix for one run: [`COINBASE_TAG`] and 8 random bytes, so that two runs
/// paying the same address never search the same headers.
fn run_prefix() -> Result<Vec<u8>, Error> {
    let mut salt = [0u8; 8];
    getrandom::fill(&mut salt).map_err(|e| Error::Config(format!("no randomness: {e}")))?;
    let mut prefix = COINBASE_TAG.to_vec();
    prefix.extend_from_slice(&salt);
    Ok(prefix)
}

/// The work a [`Miner`] would hash first, as one value: what its thread 0 searches (nonce 0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Work {
    /// The network.
    pub network: Network,
    /// The block's height.
    pub height: u32,
    /// Its parent: the header tip.
    pub prev_hash: BlockHash,
    /// The header version.
    pub version: u32,
    /// The `bits` the chain demands of it.
    pub bits: u32,
    /// Its target (32 bytes, big-endian).
    pub target: [u8; 32],
    /// The earliest time allowed: the median time past plus one.
    pub min_time: u64,
    /// The time it carries: the clock, but at least `min_time`.
    pub time: u64,
    /// Its RandomX key.
    pub seed_hash: BlockHash,
    /// The next key, once its block exists.
    pub next_seed_hash: Option<BlockHash>,
    /// What its coinbase pays (the subsidy: an empty block has no fees).
    pub coinbase_value: Amount,
    /// The coinbase extra of thread 0 at extra nonce 0.
    pub coinbase_extra: Vec<u8>,
    /// The block, nonce 0.
    pub block: Block,
}

/// The work `config` would mine first, without mining: start the light client as [`Miner::start`]
/// does (the network's seeds and checkpoints, headers only, or `config.peers_override`), wait at
/// most `wait` for its header chain to catch up as the miner waits, build the job for the tip's
/// child exactly as the miner builds it, stop the light client and return it. No hashing thread
/// starts, no RandomX cache or dataset is built for hashing (the light client checks headers as
/// always), nothing is sent and nothing is written but the header chain. `config.threads` and
/// `config.mode` are not read.
pub fn work(config: &Config, wait: Duration) -> Result<Work, Error> {
    let payee = check_address(config.network, &config.payout_address)?;
    let dir = config.data_dir.join(config.network.name());
    std::fs::create_dir_all(&dir)?;
    pow::install().map_err(Error::Pow)?;
    let params = ltr_consensus::params(config.network);
    let light = Light::start(light_config(
        config.network,
        &dir,
        config.peers_override.clone(),
    ))
    .map_err(|e| Error::Light(e.to_string()))?;
    let work = work_on(&light, config.network, params, &payee, wait);
    light.shutdown();
    work
}

fn work_on(
    light: &Light,
    network: Network,
    params: &'static Params,
    payee: &OutputLock,
    wait: Duration,
) -> Result<Work, Error> {
    let end = Instant::now() + wait;
    loop {
        let st = light.status();
        if let Some(e) = &st.error {
            return Err(Error::Light(e.clone()));
        }
        // A height that could not be read now is read again at the next look.
        let target = light.best_peer_height().ok().map(|h| h.unwrap_or(0));
        if let Some(target) = target
            && run::caught_up(&st, target, params)
        {
            let next = light
                .next_block()
                .map_err(|e| Error::Light(e.to_string()))?;
            if st.tip.map(|t| t.hash) == Some(next.prev_hash) {
                let job = job::job(&next, params, 1).map_err(Error::Light)?;
                let time = job::block_time(&job, run::unix_now()).ok_or_else(|| {
                    Error::Config(
                        "the chain's time is more than two hours ahead of this device's clock: set the clock"
                            .into(),
                    )
                })?;
                let coinbase_extra = run::coinbase_extra(&run_prefix()?, 0, 0);
                let block = job.block(payee, &coinbase_extra, time);
                return Ok(Work {
                    network,
                    height: job.height,
                    prev_hash: job.prev_hash,
                    version: job.version,
                    bits: job.bits,
                    target: job.target,
                    min_time: job.min_time,
                    time,
                    seed_hash: job.seed_hash,
                    next_seed_hash: job.next_seed_hash,
                    coinbase_value: job.coinbase_value,
                    coinbase_extra,
                    block,
                });
            }
            // The tip moved meanwhile: look again.
        }
        if Instant::now() >= end {
            return Err(Error::Light(format!(
                "the header chain did not catch up within {} s (header tip {}, peers {}, their height {})",
                wait.as_secs(),
                st.tip
                    .map_or_else(|| "none".to_owned(), |t| t.height.to_string()),
                st.peers,
                target.map_or_else(|| "unknown".to_owned(), |t| t.to_string()),
            )));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// How long [`Miner::stop`] waits for the threads.
pub const STOP_WITHIN: Duration = Duration::from_secs(5);

/// How far this device's clock may be off the network's before nothing is hashed
/// ([`State::ClockWrong`]): 100 minutes, inside the two hours a block's time may run ahead of a
/// node's clock ([BLK-8]), with room for the peers' own clocks.
pub const CLOCK_TOLERANCE: Duration = Duration::from_mins(100);

/// Threads of stopped miners that had not ended by the end of [`Miner::stop`] (inside a RandomX
/// cache or dataset build, which cannot be cut short).
static STOPPED: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

/// Whether every thread of every stopped miner has ended.
fn stopped_runs_ended() -> bool {
    let (done, ended) = {
        let mut late = STOPPED.lock().unwrap_or_else(PoisonError::into_inner);
        let (done, running): (Vec<_>, Vec<_>) = late.drain(..).partition(JoinHandle::is_finished);
        *late = running;
        (done, late.is_empty())
    };
    for h in done {
        let _ = h.join();
    }
    ended
}

/// Wait at most `timeout` for every thread of every stopped [`Miner`] to end, and say whether
/// they all have (`Duration::ZERO`: only look). [`Miner::stop`] waits at most [`STOP_WITHIN`]; a
/// thread inside a RandomX build (a fast-mode dataset takes from seconds to minutes) ends when the
/// build does, and its memory goes with it. A new miner needs no call to this: its threads wait
/// for these before building a cache or dataset of their own, so two datasets are never held at
/// once. An app may call it to show that it waits.
pub fn wait_for_stopped_runs(timeout: Duration) -> bool {
    let end = Instant::now() + timeout;
    loop {
        if stopped_runs_ended() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The most hashing threads: the machine's parallelism.
pub fn max_threads() -> usize {
    std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
}

/// The output lock `address` pays, if it is an address of `network` that a coinbase may pay (the
/// kinds `generatetoaddress` accepts): `lt1…` on main, `tlt1…` on the testnet, `rlt1…` on regtest.
pub fn check_address(network: Network, address: &str) -> Result<OutputLock, Error> {
    Address::parse_for(address.trim(), network)
        .map(|a| a.lock())
        .map_err(|e| {
            Error::Address(format!(
                "{e} (a {} address starts with {}1)",
                network.user_name(),
                network.hrp()
            ))
        })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

    use ltr_consensus::testkit::TestKey;
    use serde_json::json;

    use super::*;

    const NETWORKS: [Network; 3] = [Network::Main, Network::Devnet, Network::Regtest];

    fn address(network: Network, key: u8) -> String {
        Address::from_lock(&TestKey::new(key).lock(), network)
            .unwrap()
            .to_string()
    }

    #[test]
    fn an_address_pays_only_on_its_own_network() {
        for (net, prefix) in NETWORKS.into_iter().zip(["lt1", "tlt1", "rlt1"]) {
            let a = address(net, 1);
            assert!(a.starts_with(prefix), "{a}");
            let lock = TestKey::new(1).lock();
            assert_eq!(check_address(net, &a).unwrap(), lock);
            // Pasted with spaces or a line end around it.
            assert_eq!(check_address(net, &format!("  {a}\n")).unwrap(), lock);
            for other in NETWORKS.into_iter().filter(|o| *o != net) {
                let Err(Error::Address(e)) = check_address(other, &a) else {
                    panic!("{a} taken on {other:?}");
                };
                assert!(e.contains(&format!("starts with {}1", other.hrp())), "{e}");
            }
        }
        let good = address(Network::Main, 2);
        let mut typo = good.clone();
        let last = typo.pop().unwrap();
        typo.push(if last == 'q' { 'p' } else { 'q' });
        for bad in [
            "",
            "lt1",
            "not an address",
            typo.as_str(),
            &good.to_uppercase()[..10],
        ] {
            assert!(
                matches!(check_address(Network::Main, bad), Err(Error::Address(_))),
                "{bad:?} taken"
            );
        }
    }

    #[test]
    fn a_stopped_run_s_late_threads_are_waited_for() {
        assert!(wait_for_stopped_runs(Duration::ZERO));
        // A thread still inside a RandomX build at the stop.
        let build = std::thread::spawn(|| std::thread::sleep(Duration::from_millis(300)));
        STOPPED.lock().unwrap().push(build);
        assert!(!wait_for_stopped_runs(Duration::ZERO), "it runs");
        assert!(!stopped_runs_ended());
        assert!(wait_for_stopped_runs(Duration::from_secs(5)), "it ended");
        assert!(stopped_runs_ended());
    }

    #[test]
    fn the_status_is_the_json_the_app_reads() {
        let s = Status {
            state: State::SyncingHeaders {
                height: 5,
                target: 9,
            },
            hashrate_hs: 12.5,
            network_hashrate_hs: None,
            height: Some(5),
            peers: 2,
            threads: 3,
            found: vec![Found {
                height: 4,
                hash: "ab".repeat(32),
                state: FoundState::InChain,
                found_at: 1_800_000_000,
            }],
            launch: Some(Launch {
                last_free_height: 4_320,
                first_paid_height: 4_321,
                blocks_left: 4_315,
            }),
            maturity_blocks: 1_000,
        };
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(
            v["state"],
            json!({"kind": "syncing_headers", "detail": {"height": 5, "target": 9}})
        );
        assert_eq!(v["found"][0]["state"], json!("in_chain"));
        assert_eq!(v["launch"]["first_paid_height"], json!(4_321));
        assert_eq!(v["network_hashrate_hs"], json!(null));
        assert_eq!(serde_json::from_value::<Status>(v).unwrap(), s);
        for (state, want) in [
            (State::Starting, json!({"kind": "starting"})),
            (State::Mining, json!({"kind": "mining"})),
            (State::Paused, json!({"kind": "paused"})),
            (
                State::ClockWrong {
                    offset_secs: -7_300,
                },
                json!({"kind": "clock_wrong", "detail": {"offset_secs": -7_300}}),
            ),
            (
                State::Error("stopped".into()),
                json!({"kind": "error", "detail": "stopped"}),
            ),
        ] {
            assert_eq!(serde_json::to_value(&state).unwrap(), want);
        }
        assert_eq!(serde_json::to_value(Mode::Fast).unwrap(), json!("fast"));
        assert_eq!(
            serde_json::to_value(FoundState::Lost).unwrap(),
            json!("lost")
        );
    }
}
