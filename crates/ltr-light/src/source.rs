//! [`ChainSource`] over the light client, so a wallet built for a full node runs on it.
//!
//! The chain it shows ends at the last height the client has *decided*: every height up to there
//! has had its filter checked against every lock the wallet watches, or (block mode) its whole
//! block checked against its header. A height whose filter matched, or that was decided by its
//! block, comes as its verified block; any other as its header with no transactions, which is all
//! the wallet needs of a block that holds nothing of its own. Before deciding a height the source asks
//! the wallet for its locks again (through the provider it was given) whenever the wallet may
//! have learned new ones, so a payment to an address the window just reached is seen.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ltr_primitives::{Block, BlockHash, BlockHeader, Encode, OutputLock, Transaction, Txid};
use ltr_wallet::ChainSource;

use crate::Status;
use crate::driver::Light;
use crate::error::LightError;

/// The wallet's locks ([`ltr_wallet::Wallet::watched_locks`]), asked for whenever they may have
/// changed; `None` when they cannot be read just now (the wallet is busy): they are asked for
/// again at the next height. A height decided without them is caught by the re-check.
pub type LockProvider = Arc<dyn Fn() -> Option<Vec<OutputLock>> + Send + Sync>;

/// The first height the wallet needs ([`wallet_needs_from`]), asked for with the locks; `None`
/// when it cannot be read just now.
pub type FromProvider = Arc<dyn Fn() -> Option<u32> + Send + Sync>;

/// The first height `w` needs scanned: the next one it applies, or its birth height while a
/// restore's first scan or a rescan is under way (they look back over every height for addresses
/// they learn as they go). A wallet synced to W reads nothing below W + 1: a payment there to an
/// address it learns later is found as a wallet on a full node finds it, by a rescan.
pub fn wallet_needs_from(w: &ltr_wallet::Wallet) -> u32 {
    if w.restore_scanning() || w.rescanning() {
        w.birth_height()
    } else {
        w.next_sync_height()
    }
}

/// How often the locks are asked for at least.
const REFRESH: Duration = Duration::from_secs(2);
/// Hashes remembered with their heights, for [`ChainSource::block`].
const REMEMBERED: usize = 64;
/// A tip within this of now counts as caught up ([OPS-1]).
const MAX_TIP_AGE: u64 = 24 * 60 * 60;

/// The height a new wallet is born at, read from `s` without waiting, with `checkpoint` the
/// height of [`crate::LightConfig::scan_checkpoint`]; `None` (birth 0) while it cannot be told.
/// A wallet is never born above a height the client knows to be on the network's chain: a
/// birth above the real tip would skip every real block below it. That is the last decided
/// height (never above the header tip), held to what backs it:
/// - heights up to the verified filter headers, which filter peers in two network groups
///   agreed on (filter mode);
/// - heights up to the scan checkpoint, which the release names.
///
/// Above both, a height was decided from blocks of a chain that one peer may have shown alone
/// (block mode): its headers carry real work, but a peer with cheap work could run that chain a
/// couple of hours past the real tip, so it does not set a birth. On a network without a scan
/// checkpoint (the testnet, regtest) a wallet made in block mode is born at 0, which only makes
/// it scan more.
pub fn known_height(s: &Status, checkpoint: Option<u32>) -> Option<u32> {
    let tip = s.tip.as_ref()?.height;
    let decided = s.decided?.min(tip);
    let backed = match (s.filter_headers, checkpoint) {
        (Some(f), Some(c)) => Some(f.max(c)),
        (f, c) => f.or(c),
    }?;
    Some(decided.min(backed))
}

#[derive(Default)]
struct State {
    refreshed: Option<Instant>,
    stale: bool,
    hashes: VecDeque<(BlockHash, u32)>,
}

/// A [`ChainSource`] backed by a [`Light`] client.
pub struct LightSource {
    light: Arc<Light>,
    locks: LockProvider,
    from: Option<FromProvider>,
    state: Mutex<State>,
    wait: Duration,
}

impl LightSource {
    /// A source over `light`, watching the locks `locks` returns.
    pub fn new(light: Arc<Light>, locks: LockProvider) -> Self {
        Self {
            light,
            locks,
            from: None,
            state: Mutex::new(State {
                stale: true,
                ..State::default()
            }),
            wait: Duration::from_secs(60),
        }
    }

    /// Start the scan where the wallet needs it, as `from` says ([`wallet_needs_from`]), rather
    /// than at [`crate::LightConfig::scan_start`]: after a restart the client does not read the
    /// chain below the wallet's tip again, unless a caller asks for a lower height (a swap's
    /// index, a rollback), which starts the scan there once; the engine never raises it again
    /// after that ([`crate::engine::Input::ScanFrom`]).
    #[must_use]
    pub fn with_from(mut self, from: FromProvider) -> Self {
        self.from = Some(from);
        self
    }

    /// How long a call waits for the client to decide a height (default 60 s).
    #[must_use]
    pub const fn with_wait(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    /// The client.
    pub fn light(&self) -> &Arc<Light> {
        &self.light
    }

    /// [`known_height`] of the client's status now: never waits.
    pub fn known_height(&self) -> Option<u32> {
        let checkpoint = self.light.config().scan_checkpoint.map(|c| c.height);
        known_height(&self.light.status(), checkpoint)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ask the wallet for its locks now and watch any new ones; then wait until the client has
    /// checked them against every height it had already scanned.
    pub fn refresh(&self) -> Result<(), LightError> {
        // Where the scan starts first: new locks on a scan that starts over are no re-check.
        if let Some(from) = self.from.as_ref().and_then(|f| f())
            && from > self.light.status().scan_from
        {
            self.light.scan_from(from)?;
        }
        let Some(locks) = (self.locks)() else {
            return Ok(());
        };
        let locks: Vec<Vec<u8>> = locks.iter().map(Encode::encode).collect();
        self.light.watch(locks)?;
        {
            let mut s = self.state();
            s.refreshed = Some(Instant::now());
            s.stale = false;
        }
        let end = Instant::now() + self.wait;
        while self.light.rechecking()? {
            if Instant::now() >= end {
                return Err(LightError::Timeout("a re-check of new locks".into()));
            }
            let _ = self
                .light
                .wait_for("progress", Duration::from_millis(100), |_| false);
        }
        Ok(())
    }

    fn refresh_if_due(&self) -> Result<(), LightError> {
        let due = {
            let s = self.state();
            s.stale || s.refreshed.is_none_or(|t| t.elapsed() >= REFRESH)
        };
        if due { self.refresh() } else { Ok(()) }
    }

    /// Wait until every height up to `height` is decided, from a scan that started at or below
    /// it (asked to start there if it started above).
    fn wait_decided(&self, height: u32) -> Result<(), LightError> {
        if height < self.light.status().scan_from {
            self.light.scan_from(height)?;
        }
        self.light
            .wait_for(&format!("height {height} to be scanned"), self.wait, |s| {
                covers(s, height)
            })
            .map(|_| ())
    }

    fn remember(&self, hash: BlockHash, height: u32) {
        let mut s = self.state();
        if s.hashes.len() >= REMEMBERED {
            s.hashes.pop_front();
        }
        s.hashes.push_back((hash, height));
    }

    fn height_of(&self, hash: &BlockHash) -> Result<Option<u32>, LightError> {
        let known = self
            .state()
            .hashes
            .iter()
            .rev()
            .find(|(h, _)| h == hash)
            .map(|(_, n)| *n);
        match known {
            Some(n) => Ok(Some(n)),
            None => self.light.height_of(*hash),
        }
    }
}

impl ChainSource for LightSource {
    fn tip_height(&self) -> Result<u32, String> {
        self.refresh_if_due().map_err(|e| e.to_string())?;
        let s = self
            .light
            .wait_for("the first scanned height", self.wait, |s| {
                tip_of(s).is_some()
            })
            .map_err(|e| e.to_string())?;
        tip_of(&s).ok_or_else(|| "no scanned height".to_owned())
    }

    fn block_hash(&self, height: u32) -> Result<Option<BlockHash>, String> {
        let hash = self.light.hash_at(height).map_err(|e| e.to_string())?;
        if let Some(h) = hash {
            self.remember(h, height);
        }
        Ok(hash)
    }

    fn block(&self, hash: &BlockHash) -> Result<Block, String> {
        self.refresh_if_due().map_err(|e| e.to_string())?;
        let height = self
            .height_of(hash)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("block {hash} is not on the light client's chain"))?;
        self.wait_decided(height).map_err(|e| e.to_string())?;
        let header = self
            .light
            .header_at(height)
            .map_err(|e| e.to_string())?
            .filter(|h| h.hash() == *hash)
            .ok_or_else(|| format!("block {hash} left the light client's chain"))?;
        let matched = self.light.is_matched(height).map_err(|e| e.to_string())?;
        if !covers(&self.light.status(), height) {
            return Err(format!("the scan of height {height} started again"));
        }
        let (block, whole) = answer(hash, header, matched, || {
            self.light
                .block_at(height, self.wait)
                .map_err(|e| e.to_string())
        })?;
        if whole {
            // The wallet may find a payment in it and widen its window: ask again before the
            // next height is decided for it.
            self.state().stale = true;
        }
        Ok(block)
    }

    fn mempool_txids(&self) -> Result<Vec<Txid>, String> {
        Ok(self
            .light
            .unmined()
            .map_err(|e| e.to_string())?
            .iter()
            .map(Transaction::txid)
            .collect())
    }

    fn mempool_tx(&self, txid: &Txid) -> Result<Option<Transaction>, String> {
        Ok(self
            .light
            .unmined()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|t| t.txid() == *txid))
    }

    /// The lowest height a re-check of grown locks matched: a block served without the wallet's
    /// transactions that holds some.
    fn rescan_from(&self) -> Result<Option<u32>, String> {
        self.refresh_if_due().map_err(|e| e.to_string())?;
        self.light.take_late().map_err(|e| e.to_string())
    }

    fn caught_up(&self) -> Result<bool, String> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        Ok(caught_up(
            &self.light.status(),
            self.light.config().min_filter_peers,
            now,
        ))
    }
}

/// What [`ChainSource::block`] gives for the block `hash`, whose header is `header`, and whether
/// it is the whole block: when the scan `matched` its height, the block `fetch` returns, if it is
/// the block `hash` names (a reorganisation between the lookup of its height and the fetch puts
/// another chain's block at that height, which is answered as a block that left the chain is);
/// otherwise the header alone, as nothing in the block concerns the wallet.
fn answer(
    hash: &BlockHash,
    header: BlockHeader,
    matched: bool,
    fetch: impl FnOnce() -> Result<Arc<Block>, String>,
) -> Result<(Block, bool), String> {
    if !matched {
        return Ok((
            Block {
                header,
                txs: Vec::new(),
            },
            false,
        ));
    }
    let block = fetch()?;
    if block.hash() == *hash {
        Ok(((*block).clone(), true))
    } else {
        Err(format!("block {hash} left the light client's chain"))
    }
}

/// The height [`ChainSource::tip_height`] gives for `s`, `None` while it must wait: the last
/// decided height; with none, while the scan starts above the header tip, the header tip (the
/// scan has nothing to decide until the chain reaches its start). Never above the header tip: a
/// wallet whose own tip is above it (the light client's files were lost, the wallet kept) then
/// waits for blocks it can read instead of asking again and again for heights with no header.
fn tip_of(s: &Status) -> Option<u32> {
    if let Some(d) = s.decided {
        return Some(d);
    }
    let tip = s.tip.as_ref()?.height;
    (tip < s.scan_from).then_some(tip)
}

/// Whether `s` has `height` decided: the scan started at or below it and has reached it.
fn covers(s: &Status, height: u32) -> bool {
    s.scan_from <= height && s.decided.is_some_and(|d| d >= height)
}

/// Whether the client stands at the network's tip at unix time `now`: every height up to a tip
/// less than a day old is decided, the tip by this run's scan (the height a restart borrows from
/// the wallet's stored progress, [`Status::decided`] below [`Status::scan_from`], is not enough:
/// it alone never ends a restore's first scan or a rescan), and the scan that decided them is
/// done: in block mode, by blocks checked against their headers; in filter mode, with every
/// filter header verified, by at least `min_filter_peers` filter peers and no conflict.
fn caught_up(s: &Status, min_filter_peers: usize, now: u64) -> bool {
    let Some(t) = s.tip else {
        return false;
    };
    let at_tip = s.decided == Some(t.height)
        && s.decided.is_some_and(|d| d >= s.scan_from)
        && now.saturating_sub(t.time) <= MAX_TIP_AGE;
    let scan = match s.scan {
        crate::ScanMode::Blocks => true,
        _ => {
            s.filter_headers == Some(t.height)
                && s.conflict.is_none()
                && s.filter_peers >= min_filter_peers
        }
    };
    at_tip && scan
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::headers::Tip;
    use ltr_consensus::pow::U256;

    fn status(tip: Option<u32>, decided: Option<u32>) -> Status {
        Status {
            tip: tip.map(|height| Tip {
                height,
                hash: BlockHash::default(),
                work: U256::from(1u8),
                time: 0,
            }),
            decided,
            ..Status::default()
        }
    }

    /// A status in filter mode: the decided heights all have verified filter headers.
    fn filters(tip: Option<u32>, decided: Option<u32>) -> Status {
        Status {
            filter_headers: tip,
            ..status(tip, decided)
        }
    }

    #[test]
    fn a_block_from_another_chain_is_not_given_under_the_hash_asked_for() {
        let mut block = Block {
            header: BlockHeader {
                version: 1,
                prev_hash: BlockHash::default(),
                merkle_root: ltr_crypto::Hash256::default(),
                witness_root: ltr_crypto::Hash256::default(),
                time: 0,
                bits: 0x207f_ffff,
                nonce: 0,
            },
            txs: Vec::new(),
        };
        block.txs.push(Transaction {
            version: 1,
            inputs: Vec::new(),
            outputs: Vec::new(),
            lock_time: 0,
        });
        let hash = block.hash();
        let header = block.header;
        // Matched: the whole block, when it is the one asked for.
        let same = Arc::new(block.clone());
        let (got, whole) = answer(&hash, header, true, || Ok(same)).unwrap();
        assert!(whole);
        assert_eq!(got, block);
        // Another chain's block at that height (a reorganisation in between): refused.
        let mut other = block.clone();
        other.header.nonce = other.header.nonce.wrapping_add(1);
        let other = Arc::new(other);
        let err = answer(&hash, header, true, || Ok(other)).unwrap_err();
        assert!(err.contains("left the light client's chain"), "{err}");
        // Not matched: the header alone, and nothing is fetched.
        let (got, whole) = answer(&hash, header, false, || panic!("fetched")).unwrap();
        assert!(!whole);
        assert_eq!(got.header, header);
        assert_eq!(got.txs, Vec::new());
    }

    #[test]
    fn the_tip_given_is_never_above_the_header_tip() {
        let at = |tip, decided, scan_from| {
            tip_of(&Status {
                scan_from,
                ..status(tip, decided)
            })
        };
        assert_eq!(at(Some(700), Some(690), 0), Some(690));
        // Nothing decided yet below the header tip: wait.
        assert_eq!(at(Some(700), None, 0), None);
        assert_eq!(at(Some(700), None, 700), None);
        assert_eq!(at(None, None, 0), None);
        // The scan starts above the header tip: nothing to decide, the header tip stands, even
        // when the wallet's own tip (the start less one) is far above it.
        assert_eq!(at(Some(700), None, 701), Some(700));
        assert_eq!(at(Some(0), None, 5_001), Some(0));
    }

    #[test]
    fn a_new_wallet_s_height_is_none_while_nothing_is_known() {
        assert_eq!(known_height(&status(None, None), None), None);
        assert_eq!(known_height(&status(None, None), Some(640)), None);
    }

    #[test]
    fn a_header_tip_alone_gives_no_height() {
        // Headers arrive before anything is decided.
        assert_eq!(known_height(&filters(Some(1_000), None), Some(640)), None);
    }

    #[test]
    fn a_new_wallet_s_height_is_the_decided_one_in_filter_mode() {
        assert_eq!(
            known_height(&filters(Some(1_000), Some(990)), None),
            Some(990)
        );
        assert_eq!(
            known_height(&filters(Some(1_000), Some(1_000)), None),
            Some(1_000)
        );
    }

    #[test]
    fn a_new_wallet_s_height_is_never_above_the_header_tip() {
        assert_eq!(known_height(&filters(Some(10), Some(12)), None), Some(10));
        assert_eq!(known_height(&status(None, Some(12)), Some(640)), None);
    }

    #[test]
    fn in_block_mode_a_new_wallet_is_born_at_most_at_the_checkpoint() {
        // Decided from blocks one peer may have shown alone: no filter header backs them.
        let blocks = status(Some(2_000), Some(2_000));
        assert_eq!(known_height(&blocks, Some(640)), Some(640));
        assert_eq!(known_height(&blocks, None), None, "no checkpoint: birth 0");
        assert_eq!(
            known_height(&status(Some(2_000), Some(500)), Some(640)),
            Some(500)
        );
        // Filter headers verified earlier back the heights up to them.
        let mixed = Status {
            filter_headers: Some(1_500),
            ..blocks.clone()
        };
        assert_eq!(known_height(&mixed, Some(640)), Some(1_500));
        assert_eq!(known_height(&mixed, None), Some(1_500));
    }

    #[test]
    fn the_height_is_read_without_waiting_for_a_scan() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = crate::LightConfig::new(ltr_primitives::Network::Regtest, dir.path());
        cfg.dns_seeds.clear();
        cfg.fixed_seeds.clear();
        let light = Arc::new(Light::start(cfg).unwrap());
        // A minute's wait, as in the app: the read must not take it.
        let src = LightSource::new(Arc::clone(&light), Arc::new(|| None));
        let t = Instant::now();
        assert_eq!(src.known_height(), None);
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    }

    #[test]
    fn a_height_borrowed_from_the_wallets_progress_is_not_caught_up() {
        let now = 1_000_000;
        for scan in [crate::ScanMode::Blocks, crate::ScanMode::Filters] {
            // A restart at the tip: the scan starts at 101, and 100 is the wallet's stored
            // progress; no block is decided in this run yet.
            let mut s = Status {
                scan,
                scan_from: 101,
                filter_peers: 2,
                ..filters(Some(100), Some(100))
            };
            s.tip.as_mut().unwrap().time = now - 60;
            assert!(!caught_up(&s, 2, now), "{scan:?}");
            // The next block, decided by the scan.
            let t = s.tip.as_mut().unwrap();
            t.height = 101;
            t.time = now - 30;
            s.decided = Some(101);
            s.filter_headers = Some(101);
            assert!(caught_up(&s, 2, now), "{scan:?}");
        }
    }

    #[test]
    fn caught_up_in_filter_mode_and_in_block_mode() {
        let now = 1_000_000;
        let mut s = status(Some(100), Some(100));
        s.tip.as_mut().unwrap().time = now - 60;
        s.filter_headers = Some(100);
        s.filter_peers = 2;
        assert!(caught_up(&s, 2, now));
        // Filter mode needs every filter header, enough filter peers and no conflict.
        assert!(!caught_up(
            &Status {
                filter_headers: Some(99),
                ..s.clone()
            },
            2,
            now
        ));
        assert!(!caught_up(
            &Status {
                filter_peers: 1,
                ..s.clone()
            },
            2,
            now
        ));
        assert!(!caught_up(
            &Status {
                conflict: Some(50),
                ..s.clone()
            },
            2,
            now
        ));
        // Block mode: the blocks were checked, with one filter peer or none.
        let blocks = Status {
            scan: crate::ScanMode::Blocks,
            filter_headers: None,
            filter_peers: 0,
            ..s.clone()
        };
        assert!(caught_up(&blocks, 2, now));
        // Either way: every height decided, and a tip less than a day old.
        assert!(!caught_up(
            &Status {
                decided: Some(99),
                ..blocks.clone()
            },
            2,
            now
        ));
        assert!(!caught_up(&blocks, 2, now + MAX_TIP_AGE + 61));
        for mode in [
            crate::ScanMode::WaitingForFilterPeers,
            crate::ScanMode::WaitingForCheckpoint,
        ] {
            assert!(!caught_up(
                &Status {
                    scan: mode,
                    ..blocks.clone()
                },
                2,
                now
            ));
        }
    }
}
