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

use ltr_primitives::{Block, BlockHash, Encode, OutputLock, Transaction, Txid};
use ltr_wallet::ChainSource;

use crate::Status;
use crate::driver::Light;
use crate::error::LightError;

/// The wallet's locks ([`ltr_wallet::Wallet::watched_locks`]), asked for whenever they may have
/// changed; `None` when they cannot be read just now (the wallet is busy): they are asked for
/// again at the next height. A height decided without them is caught by the re-check.
pub type LockProvider = Arc<dyn Fn() -> Option<Vec<OutputLock>> + Send + Sync>;

/// How often the locks are asked for at least.
const REFRESH: Duration = Duration::from_secs(2);
/// Hashes remembered with their heights, for [`ChainSource::block`].
const REMEMBERED: usize = 64;
/// A tip within this of now counts as caught up ([OPS-1]).
const MAX_TIP_AGE: u64 = 24 * 60 * 60;

/// The height a new wallet is born at, read from `s` without waiting: the last decided height,
/// never above the header tip; `None` (birth 0) while nothing is decided. In filter mode a decided
/// height is protected by filter peers in at least two network groups agreeing on its filter
/// headers; in block mode (fewer filter peers than that) by its block, checked against a header
/// chain held to proof of work. Either way the chain must hold the scan checkpoint with its work
/// on main ([`crate::LightConfig::scan_checkpoint`]); the network's minimum chain work is 0 on
/// main today, so it adds nothing yet. The header tip alone is not used: it can run ahead of
/// what was checked.
pub fn known_height(s: &Status) -> Option<u32> {
    let tip = s.tip.as_ref()?.height;
    s.decided.map(|d| d.min(tip))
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
    state: Mutex<State>,
    wait: Duration,
}

impl LightSource {
    /// A source over `light`, watching the locks `locks` returns.
    pub fn new(light: Arc<Light>, locks: LockProvider) -> Self {
        Self {
            light,
            locks,
            state: Mutex::new(State {
                stale: true,
                ..State::default()
            }),
            wait: Duration::from_secs(60),
        }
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
        known_height(&self.light.status())
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ask the wallet for its locks now and watch any new ones; then wait until the client has
    /// checked them against every height it had already scanned.
    pub fn refresh(&self) -> Result<(), LightError> {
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

    /// Wait until every height up to `height` is decided.
    fn wait_decided(&self, height: u32) -> Result<(), LightError> {
        self.light
            .wait_for(&format!("height {height} to be scanned"), self.wait, |s| {
                s.decided.is_some_and(|d| d >= height)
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
        let start = self.light.config().scan_start;
        let s = self
            .light
            .wait_for("the first scanned height", self.wait, |s| {
                s.decided.is_some()
            })
            .map_err(|e| e.to_string())?;
        Ok(s.decided.unwrap_or_else(|| start.saturating_sub(1)))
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
        if self.light.is_matched(height).map_err(|e| e.to_string())? {
            let block = self
                .light
                .block_at(height, self.wait)
                .map_err(|e| e.to_string())?;
            // The wallet may find a payment in it and widen its window: ask again before the
            // next height is decided for it.
            self.state().stale = true;
            return Ok((*block).clone());
        }
        Ok(Block {
            header,
            txs: Vec::new(),
        })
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

/// Whether the client stands at the network's tip at unix time `now`: every height up to a tip
/// less than a day old is decided, and the scan that decided them is done: in block mode, by
/// blocks checked against their headers; in filter mode, with every filter header verified, by
/// at least `min_filter_peers` filter peers and no conflict.
fn caught_up(s: &Status, min_filter_peers: usize, now: u64) -> bool {
    let Some(t) = s.tip else {
        return false;
    };
    let at_tip = s.decided == Some(t.height) && now.saturating_sub(t.time) <= MAX_TIP_AGE;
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

    #[test]
    fn a_new_wallet_s_height_is_none_while_nothing_is_known() {
        assert_eq!(known_height(&status(None, None)), None);
    }

    #[test]
    fn a_header_tip_alone_gives_no_height() {
        // Headers arrive before anything is decided.
        assert_eq!(known_height(&status(Some(1_000), None)), None);
    }

    #[test]
    fn a_new_wallet_s_height_is_the_decided_one() {
        assert_eq!(known_height(&status(Some(1_000), Some(990))), Some(990));
        assert_eq!(known_height(&status(Some(1_000), Some(1_000))), Some(1_000));
    }

    #[test]
    fn a_new_wallet_s_height_is_never_above_the_header_tip() {
        assert_eq!(known_height(&status(Some(10), Some(12))), Some(10));
        assert_eq!(known_height(&status(None, Some(12))), None);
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
