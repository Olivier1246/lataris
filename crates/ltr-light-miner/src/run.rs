//! The running parts: the control thread (the header chain to work, found blocks to peers, the
//! status) and the hashing threads.
//!
//! - **Control** looks at the light client every [`TICK`]: a new header tip gives new work at once
//!   (the old job is marked stale, so every thread moves on within one batch of nonces). Work is
//!   given only while the header chain has caught up with its peers (and, on main, holds the
//!   light client's checkpoint with its work).
//! - **Threads** search nonces with `ltr-miner`'s RandomX-LTR search, each with its own coinbase
//!   extra (tag, run salt, thread, extra nonce) and so its own witness root and nonce space; the
//!   header time follows the clock. A thread above the thread count, or any while paused, waits
//!   and keeps nothing but its stack (its machine goes; the cache or dataset stays).
//! - **A found block** is checked ([`crate::job::check_found`]) and, if it still builds on the
//!   tip, sent to every peer. No other block of the same parent is sent: until the tip moves (or
//!   [`HOLD`] passes, the block not taken), no work is given on that parent.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ltr_consensus::Params;
use ltr_consensus::pow::PowError;
use ltr_light::{Light, NextBlock, ScanMode};
use ltr_miner::hasher::HEADER_LEN;
use ltr_miner::search::{RxSearch, set_time};
use ltr_miner::work::Job;
use ltr_primitives::encode::Encode;
use ltr_primitives::{Block, BlockHash, OutputLock};

use crate::found::FoundLog;
use crate::pow::Keys;
use crate::rates::Meter;
use crate::{Found, FoundState, State, job};

/// How often control looks at the light client.
pub(crate) const TICK: Duration = Duration::from_millis(100);
/// How long no work is given on the parent of a block just sent, unless the tip moves first.
pub(crate) const HOLD: Duration = Duration::from_secs(30);
/// How long the threads may fail to get RandomX ready before the status says so.
pub(crate) const POW_ERROR_AFTER: Duration = Duration::from_secs(20);
/// Nonces searched before a thread rolls its extra nonce (as `ltr-miner`).
pub(crate) const ROLL_AFTER: u64 = 1 << 32;
/// How long the reference check of a found block waits for the engine (a cache being built).
const CHECK_WAIT: Duration = Duration::from_secs(20);
/// How often work refused on the same tip ([`Refused`]) is built again: the clock moves, but not
/// every look needs a new try.
const REFUSED_RETRY: Duration = Duration::from_secs(5);
/// How often the peers' heights are read.
const PEERS_EVERY: Duration = Duration::from_secs(1);
/// Blocks the network's rate is measured over (the explorer's window).
const RATE_WINDOW: u32 = 120;

/// Unix seconds now.
pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The coinbase extra of thread `index` at `extranonce`: the run's prefix (the tag and its salt),
/// then both numbers (little-endian, 2 and 8 bytes).
pub(crate) fn coinbase_extra(prefix: &[u8], index: usize, extranonce: u64) -> Vec<u8> {
    let mut extra = prefix.to_vec();
    extra.extend_from_slice(&u16::try_from(index).unwrap_or(u16::MAX).to_le_bytes());
    extra.extend_from_slice(&extranonce.to_le_bytes());
    extra
}

/// Whether the header chain has caught up enough for work on its tip: a peer is connected, the tip
/// is at least `target` (the highest height a peer has shown, read after `st`), main's scan
/// checkpoint is held, and the chain has the network's minimum work.
pub(crate) fn caught_up(st: &ltr_light::Status, target: u32, params: &Params) -> bool {
    st.peers > 0
        && st
            .tip
            .is_some_and(|t| t.height >= target && t.work >= params.minimum_chain_work)
        && st.scan != ScanMode::WaitingForCheckpoint
}

/// What control and the threads share.
#[derive(Debug)]
pub(crate) struct Shared {
    job: RwLock<Option<Arc<Job>>>,
    /// Set by [`crate::Miner::stop`].
    pub(crate) stop: AtomicBool,
    /// Set by [`crate::Miner::pause`].
    pub(crate) paused: AtomicBool,
    /// Threads asked for.
    pub(crate) threads: AtomicUsize,
    /// Hashes done.
    pub(crate) hashes: AtomicU64,
    /// Hashing threads still running: the last to end after a stop lets go of the RandomX
    /// preparation.
    pub(crate) live: AtomicUsize,
    park: Mutex<()>,
    wake: Condvar,
    /// The threads' last failure to get RandomX ready, and since when they fail.
    pow_error: Mutex<Option<(String, Instant)>>,
    /// Coinbase extra before each thread's own part: the tag and the run's salt.
    prefix: Vec<u8>,
    payee: OutputLock,
    pub(crate) keys: Keys,
}

impl Shared {
    /// Nothing to do yet.
    pub(crate) fn new(threads: usize, prefix: Vec<u8>, payee: OutputLock, keys: Keys) -> Self {
        Self {
            job: RwLock::new(None),
            stop: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            threads: AtomicUsize::new(threads),
            hashes: AtomicU64::new(0),
            live: AtomicUsize::new(0),
            park: Mutex::new(()),
            wake: Condvar::new(),
            pow_error: Mutex::new(None),
            prefix,
            payee,
            keys,
        }
    }

    /// The current job.
    pub(crate) fn current(&self) -> Option<Arc<Job>> {
        self.job
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Make `job` the current one; the old one goes stale.
    pub(crate) fn install(&self, job: Option<Arc<Job>>) {
        {
            let mut slot = self.job.write().unwrap_or_else(PoisonError::into_inner);
            if let Some(old) = slot.as_ref() {
                old.stale.store(true, Ordering::Relaxed);
            }
            *slot = job;
        }
        self.notify();
    }

    /// Wake every waiting thread (a new job, a pause or resume, a thread count, a stop).
    pub(crate) fn notify(&self) {
        let _g = self.park.lock().unwrap_or_else(PoisonError::into_inner);
        self.wake.notify_all();
    }

    fn nap(&self, at_most: Duration) {
        let g = self.park.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = self
            .wake
            .wait_timeout(g, at_most)
            .unwrap_or_else(PoisonError::into_inner);
    }

    fn pow_failed(&self, e: String) {
        let mut g = self
            .pow_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let since = g.as_ref().map_or_else(Instant::now, |(_, t)| *t);
        *g = Some((e, since));
    }

    fn pow_ok(&self) {
        *self
            .pow_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The threads' failure to get RandomX ready, if it has lasted [`POW_ERROR_AFTER`].
    fn lasting_pow_error(&self) -> Option<String> {
        self.pow_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|(_, since)| since.elapsed() >= POW_ERROR_AFTER)
            .map(|(e, _)| e.clone())
    }

    /// Whether the thread `index` should hash now.
    fn may_hash(&self, index: usize) -> bool {
        !self.paused.load(Ordering::Relaxed) && index < self.threads.load(Ordering::Relaxed)
    }
}

/// One hashing thread, until [`Shared::stop`].
pub(crate) fn worker(index: usize, shared: &Shared, found: &Sender<Block>) {
    shared.live.fetch_add(1, Ordering::SeqCst);
    hash(index, shared, found);
    // The last thread of a stopped run lets go of the cache or dataset. Not each one as it ends:
    // a thread still waiting for the one building it would then build it again.
    if shared.live.fetch_sub(1, Ordering::SeqCst) == 1 && shared.stop.load(Ordering::SeqCst) {
        shared.keys.release();
    }
}

fn hash(index: usize, shared: &Shared, found: &Sender<Block>) {
    let mut extranonce = 0u64;
    let mut slot: Option<RxSearch> = None;
    let mut waited = false;
    while !shared.stop.load(Ordering::Relaxed) {
        if !shared.may_hash(index) {
            // Its machine (2 MiB) goes; the key's cache or dataset stays with the others.
            slot = None;
            shared.nap(Duration::from_millis(500));
            continue;
        }
        let Some(job) = shared.current().filter(|j| !j.is_stale()) else {
            shared.nap(Duration::from_millis(200));
            continue;
        };
        if slot
            .as_ref()
            .is_none_or(|s| s.prepared().seed != job.seed_hash)
        {
            slot = None;
            if !shared.keys.is_shared() && !crate::stopped_runs_ended() {
                // A stopped run's threads still hold or build their own cache or dataset (2 GiB
                // in fast mode): this run builds its own once they have let it go.
                if !waited {
                    tracing::info!(
                        thread = index,
                        "waiting for a stopped run to give back its RandomX memory"
                    );
                    waited = true;
                }
                shared.nap(Duration::from_millis(200));
                continue;
            }
            match shared
                .keys
                .get(&job.seed_hash)
                .and_then(|p| RxSearch::new(p, false))
            {
                Ok(s) => {
                    shared.pow_ok();
                    slot = Some(s);
                }
                Err(e) => {
                    tracing::debug!(thread = index, error = %e, "RandomX not ready; asking again");
                    shared.pow_failed(e);
                    shared.nap(Duration::from_secs(1));
                    continue;
                }
            }
        }
        let Some(search) = slot.as_mut() else {
            continue;
        };
        if let Err(e) = search_job(index, shared, &job, search, &mut extranonce, found) {
            tracing::error!(thread = index, error = %e, "RandomX failed while hashing");
            shared.pow_failed(e);
            slot = None;
            shared.nap(Duration::from_secs(1));
        }
    }
}

/// Search `job` until it goes stale, the thread should stop, or a block is found.
fn search_job(
    index: usize,
    shared: &Shared,
    job: &Job,
    search: &mut RxSearch,
    extranonce: &mut u64,
    found: &Sender<Block>,
) -> Result<(), String> {
    loop {
        let extra = coinbase_extra(&shared.prefix, index, *extranonce);
        *extranonce = extranonce.wrapping_add(1);
        let mut block = job.block(&shared.payee, &extra, unix_now());
        let mut bytes = <[u8; HEADER_LEN]>::try_from(block.header.encode())
            .map_err(|_| "a header that is not 120 bytes".to_owned())?;
        let mut nonce = 0u64;
        while nonce < ROLL_AFTER {
            if job.is_stale()
                || shared.stop.load(Ordering::Relaxed)
                || !shared.may_hash(index)
                || shared
                    .current()
                    .is_none_or(|c| c.seed_hash != search.prepared().seed)
            {
                return Ok(());
            }
            let Some(time) = job::block_time(job, unix_now()) else {
                return Ok(());
            };
            set_time(&mut bytes, time);
            let count = search.batch().clamp(1, ROLL_AFTER - nonce);
            let out = search.search(&bytes, nonce, count, &job.target, 1)?;
            shared.hashes.fetch_add(out.tried, Ordering::Relaxed);
            if let Some(hit) = out.hits.first() {
                block.header.time = time;
                block.header.nonce = hit.nonce;
                // Every thread moves on; control gives the next work.
                job.stale.store(true, Ordering::Relaxed);
                let _ = found.send(block);
                return Ok(());
            }
            if out.tried == 0 {
                break;
            }
            nonce = nonce.saturating_add(out.tried);
        }
    }
}

/// Why no work is given though the chain has caught up.
#[derive(Clone, Debug)]
enum Refused {
    /// The work breaks a rule (bits the target cannot be made from).
    Rule(String),
    /// The chain's next block cannot be timed within two hours of this clock: this clock minus
    /// the earliest time allowed, in seconds.
    Clock(i64),
}

/// What control publishes for [`crate::Miner::status`].
#[derive(Clone, Debug)]
pub(crate) struct Snapshot {
    /// Where the run stands.
    pub(crate) state: State,
    /// This miner's rate.
    pub(crate) hashrate: f64,
    /// The network's rate.
    pub(crate) network: Option<f64>,
    /// The header tip.
    pub(crate) height: Option<u32>,
    /// Connected peers.
    pub(crate) peers: usize,
    /// Found blocks.
    pub(crate) found: Vec<Found>,
    /// The next block's height (the launch period is shown from it).
    pub(crate) next_height: u32,
}

/// The control thread's state.
pub(crate) struct Control {
    /// The light client.
    pub(crate) light: Arc<Light>,
    /// The network's parameters.
    pub(crate) params: &'static Params,
    /// Shared with the threads.
    pub(crate) shared: Arc<Shared>,
    /// Published for the status.
    pub(crate) snapshot: Arc<Mutex<Snapshot>>,
    /// Blocks the threads found.
    pub(crate) found_rx: Receiver<Block>,
    /// The record of found blocks.
    pub(crate) log: FoundLog,
    meter: Meter,
    next_id: u64,
    /// The work given now, with what it was built from.
    current: Option<(NextBlock, Arc<Job>)>,
    /// Build work again at the next look (a block was found on the current one).
    need_job: bool,
    /// The parent of the block last sent, and when: no work on it until the tip moves or
    /// [`HOLD`] passes.
    hold: Option<(BlockHash, Instant)>,
    last_tip: Option<BlockHash>,
    /// The highest height the peers have shown, read on every change of the tip or of the
    /// number of peers and every [`PEERS_EVERY`]: a peer that has just connected is never taken
    /// as having nothing above the tip.
    target: u32,
    /// Peers when `target` was last read.
    target_peers: usize,
    peers_read: Option<Instant>,
    network: Option<f64>,
    /// Why work cannot be given now, though the chain has caught up.
    blocked: Option<Refused>,
    /// The tip work was last refused on, and when: tried again on that tip after
    /// [`REFUSED_RETRY`].
    refused_at: Option<(BlockHash, Instant)>,
    /// This device's clock minus the network's ([`Light::clock_offset`]), read with `target`.
    clock: Option<i64>,
}

impl Control {
    /// Control over `light` for `params`'s network.
    pub(crate) fn new(
        light: Arc<Light>,
        params: &'static Params,
        shared: Arc<Shared>,
        snapshot: Arc<Mutex<Snapshot>>,
        found_rx: Receiver<Block>,
        log: FoundLog,
    ) -> Self {
        Self {
            light,
            params,
            shared,
            snapshot,
            found_rx,
            log,
            meter: Meter::default(),
            next_id: 1,
            current: None,
            need_job: false,
            hold: None,
            last_tip: None,
            target: 0,
            target_peers: 0,
            peers_read: None,
            network: None,
            blocked: None,
            refused_at: None,
            clock: None,
        }
    }

    /// Run until [`Shared::stop`].
    pub(crate) fn run(mut self) {
        while !self.shared.stop.load(Ordering::Relaxed) {
            match self.found_rx.recv_timeout(TICK) {
                Ok(block) => self.on_found(block),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {}
            }
            self.step();
        }
        self.shared.install(None);
    }

    /// One look at the light client: work, found blocks' states, the status.
    fn step(&mut self) {
        let st = self.light.status();
        self.meter
            .sample(Instant::now(), self.shared.hashes.load(Ordering::Relaxed));
        let tip = st.tip;
        let tip_hash = tip.map(|t| t.hash);
        let tip_changed = tip_hash != self.last_tip;
        if tip_changed
            || st.peers != self.target_peers
            || self.peers_read.is_none_or(|t| t.elapsed() >= PEERS_EVERY)
        {
            match self.light.best_peer_height() {
                Ok(h) => {
                    self.target = h.unwrap_or(0);
                    self.target_peers = st.peers;
                    self.peers_read = Some(Instant::now());
                }
                // The last height read is kept, and read again at the next look; it ends no wait
                // unless it was read with as many peers as there are now.
                Err(e) => tracing::debug!(error = %e, "the peers' height could not be read"),
            }
            if let Ok(c) = self.light.clock_offset() {
                self.clock = c;
            }
        }
        if tip_changed {
            self.last_tip = tip_hash;
            self.on_tip();
        }
        let height = tip.map_or(0, |t| t.height);
        let caught_up = self.target_peers == st.peers && caught_up(&st, self.target, self.params);
        let clock_wrong = self
            .clock
            .filter(|o| o.unsigned_abs() >= crate::CLOCK_TOLERANCE.as_secs());
        let state = if let Some(e) = &st.error {
            self.give(None);
            State::Error(format!("the light client stopped: {e}"))
        } else if let Some(offset_secs) = clock_wrong {
            self.give(None);
            State::ClockWrong { offset_secs }
        } else if !caught_up {
            self.give(None);
            if st.peers == 0 {
                State::Starting
            } else {
                State::SyncingHeaders {
                    height,
                    target: self.target.max(height),
                }
            }
        } else {
            self.give_work(tip_hash);
            if let Some(r) = self.blocked.clone() {
                match r {
                    Refused::Rule(e) => State::Error(e),
                    Refused::Clock(offset_secs) => State::ClockWrong { offset_secs },
                }
            } else if let Some(e) = self.shared.lasting_pow_error() {
                State::Error(format!("RandomX cannot run: {e}"))
            } else {
                State::Mining
            }
        };
        let paused = self.shared.paused.load(Ordering::Relaxed);
        let state = match state {
            State::Error(_) | State::ClockWrong { .. } => state,
            _ if paused => State::Paused,
            s => s,
        };
        let hashrate = if state == State::Mining {
            self.meter.rate()
        } else {
            0.0
        };
        let mut snap = self.snapshot.lock().unwrap_or_else(PoisonError::into_inner);
        snap.state = state;
        snap.hashrate = hashrate;
        snap.network = self.network;
        snap.height = tip.map(|t| t.height);
        snap.peers = st.peers;
        snap.next_height = height.saturating_add(1);
        if snap.found.as_slice() != self.log.list() {
            snap.found = self.log.list().to_vec();
        }
    }

    /// The tip moved: the found blocks' states and the network's rate.
    fn on_tip(&mut self) {
        let heights = self.log.heights();
        let looked = self.light.query(move |e| {
            let held: Vec<Option<BlockHash>> = heights.iter().map(|h| e.hash_at(*h)).collect();
            let rate = e.status().tip.and_then(|tip| {
                let blocks = RATE_WINDOW.min(tip.height.saturating_sub(1));
                if blocks == 0 {
                    return None;
                }
                let base = e.hash_at(tip.height - blocks)?;
                let (_, header, work) = e.header_info(&base)?;
                Some((
                    tip.work.saturating_sub(work),
                    tip.time.saturating_sub(header.time),
                ))
            });
            (held, rate)
        });
        match looked {
            Ok((held, rate)) => {
                self.log.update(&held);
                self.network = rate.and_then(|(w, s)| crate::rates::network(w, s));
            }
            Err(e) => tracing::debug!(error = %e, "the light client did not answer"),
        }
    }

    /// Give `job` to the threads.
    fn give(&mut self, job: Option<(NextBlock, Arc<Job>)>) {
        if job.is_none() && self.current.is_none() {
            return;
        }
        self.shared
            .install(job.as_ref().map(|(_, j)| Arc::clone(j)));
        self.current = job;
    }

    /// The chain has caught up: give work on the tip `tip`, unless it is given already or a
    /// block of ours on it waits to come back.
    fn give_work(&mut self, tip: Option<BlockHash>) {
        let Some(tip) = tip else {
            return;
        };
        if let Some((parent, since)) = self.hold {
            if parent == tip && since.elapsed() < HOLD {
                self.give(None);
                return;
            }
            self.hold = None;
        }
        if self.blocked.is_some()
            && self
                .refused_at
                .is_some_and(|(at, since)| at == tip && since.elapsed() < REFUSED_RETRY)
        {
            return;
        }
        let current_on_tip = self
            .current
            .as_ref()
            .is_some_and(|(n, _)| n.prev_hash == tip);
        if current_on_tip && !self.need_job {
            return;
        }
        let next = match self.light.next_block() {
            Ok(n) if n.prev_hash == tip => n,
            Ok(_) => return, // the tip moved meanwhile: the next look gives its work
            Err(e) => {
                tracing::warn!(error = %e, "no work from the header chain");
                self.give(None);
                return;
            }
        };
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let job = match job::job(&next, self.params, id) {
            Ok(j) => j,
            Err(e) => {
                self.blocked = Some(Refused::Rule(format!("no work: {e}")));
                self.refused_at = Some((tip, Instant::now()));
                self.give(None);
                return;
            }
        };
        let now = unix_now();
        if job::block_time(&job, now).is_none() {
            // The chain's next block cannot be timed within two hours of this clock.
            let behind = i64::try_from(job.min_time.saturating_sub(now)).unwrap_or(i64::MAX);
            self.blocked = Some(Refused::Clock(behind.saturating_neg()));
            self.refused_at = Some((tip, Instant::now()));
            self.give(None);
            return;
        }
        self.blocked = None;
        self.refused_at = None;
        self.need_job = false;
        tracing::info!(
            height = job.height,
            bits = format!("{:08x}", job.bits),
            key = %job.seed_hash,
            reward = job.coinbase_value.units(),
            "new work"
        );
        self.give(Some((next, Arc::new(job))));
    }

    /// A thread found `block`: check it and send it, if it still builds on the tip.
    fn on_found(&mut self, block: Block) {
        self.need_job = true;
        let hash = block.hash();
        let Some(next) = self
            .current
            .as_ref()
            .map(|(n, _)| *n)
            .filter(|n| n.prev_hash == block.header.prev_hash)
        else {
            tracing::info!(%hash, "a block found on old work: not sent");
            return;
        };
        if self.light.status().tip.map(|t| t.hash) != Some(next.prev_hash) {
            tracing::info!(%hash, "a block found on a tip that has moved: not sent");
            return;
        }
        if let Err(e) = self.check(&block, &next) {
            tracing::error!(%hash, height = next.height, error = %e, "a found block fails the checks: not sent");
            return;
        }
        match self.light.submit_block(block) {
            Ok(0) => {
                // The light client checks again as it sends: the tip moved meanwhile (the
                // reference check can take seconds), or no peer has shown it.
                tracing::info!(%hash, height = next.height, "a found block not sent: the tip moved, or no peer has it");
            }
            Ok(peers) => {
                tracing::info!(%hash, height = next.height, peers, "block found and sent");
                self.hold = Some((next.prev_hash, Instant::now()));
                self.log.add(Found {
                    height: next.height,
                    hash: hash.to_string(),
                    state: FoundState::Sent,
                    found_at: unix_now(),
                });
            }
            Err(e) => {
                tracing::error!(%hash, error = %e, "the light client could not send the block");
            }
        }
    }

    /// [`job::check_found`], waiting for the engine while it builds a cache.
    fn check(&self, block: &Block, next: &NextBlock) -> Result<(), String> {
        let engine = crate::pow::engine().ok_or("no proof-of-work engine")?;
        let end = Instant::now() + CHECK_WAIT;
        loop {
            match job::check_found(block, next, self.params, unix_now(), engine.as_ref()) {
                Err(job::CheckError::Pow(PowError::Busy(_) | PowError::Unavailable(_)))
                    if Instant::now() < end && !self.shared.stop.load(Ordering::Relaxed) =>
                {
                    std::thread::sleep(Duration::from_millis(250));
                }
                r => return r.map_err(|e| e.to_string()),
            }
        }
    }
}
