//! [`NodeApi`] over the light client: the wallet service (`ltr-walletd`'s `Service` and every
//! `ltr-wallet-api` method) runs on it unchanged, as the Android app does.
//!
//! What a light client cannot know, it says so, or asks for:
//! - **Fees.** It sees no mempool to estimate from: [`NodeApi::fee_rate`] is the wallet
//!   service's estimate ([`LightNode::with_fees`], [`crate::fees`]: bounded by the relay floor and
//!   a ceiling, a fallback of ten times the floor while no service answers), or the relay policy
//!   minimum on a node made without one ([`LightNode::new`]). A payment that waits too long is
//!   sped up with `bumpfee` (replace-by-fee), which needs nothing from the node; `cpfp` needs a
//!   parent's fee, which a light client never learns (it does not see the coins a transaction
//!   spends), so it is refused here.
//! - **Headers** of blocks older than the hash index ([`crate::headers::RECENT`] blocks) are not
//!   found by hash: the work figure of so old a payment is not given.

use std::sync::{Arc, Mutex, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use ltr_json::ClientError;
use ltr_primitives::{Block, BlockHash, Network, OutputLock, Transaction, Txid};
use ltr_wallet::{ChainSource, Wallet};
use ltr_wallet_api::{HeaderInfo, NodeApi};

use crate::block::PaymentState;
use crate::driver::Light;
use crate::error::LightError;
use crate::fees::FeeOracle;
use crate::source::{FromProvider, LightSource, LockProvider, wallet_needs_from};

/// The relay policy minimum (units/vB), `ltr-mempool`'s default `min_relay_fee_rate`: the fee
/// rate of a light client without a wallet service, and the floor of one with it.
pub const POLICY_MIN_FEE_RATE: u64 = 1;
/// How long [`NodeApi::broadcast`] waits for a peer to take the transaction.
const BROADCAST_WAIT: Duration = Duration::from_secs(10);
/// How long [`NodeApi::follow_events`] waits before a keep-alive.
const KEEP_ALIVE: Duration = Duration::from_secs(30);

type WalletFn = Arc<dyn Fn() -> Option<Arc<Mutex<Wallet>>> + Send + Sync>;

struct Inner {
    light: Arc<Light>,
    source: LightSource,
    wallet: Arc<Mutex<Option<WalletFn>>>,
    url: String,
    /// The fee rate's source; none: the relay floor.
    fees: Option<FeeOracle>,
}

/// The light client as the wallet service's node. Clones share one client.
#[derive(Clone)]
pub struct LightNode {
    inner: Arc<Inner>,
}

/// The locks of `w`, unless another thread holds it just now.
fn locks_of(w: &Mutex<Wallet>) -> Option<Vec<OutputLock>> {
    match w.try_lock() {
        Ok(g) => Some(g.watched_locks()),
        Err(TryLockError::Poisoned(p)) => Some(p.into_inner().watched_locks()),
        Err(TryLockError::WouldBlock) => None,
    }
}

impl LightNode {
    /// A node over `light` whose fee rate is the relay floor. It watches no lock until
    /// [`LightNode::follow_wallet`] says whose.
    pub fn new(light: Arc<Light>) -> Self {
        Self::make(light, None)
    }

    /// A node over `light` whose fee rate is `fees`'s (the wallet service's), not the relay floor.
    /// The services are asked at once, in the background, so the first payment finds an answer.
    pub fn with_fees(light: Arc<Light>, fees: FeeOracle) -> Self {
        fees.refresh();
        Self::make(light, Some(fees))
    }

    fn make(light: Arc<Light>, fees: Option<FeeOracle>) -> Self {
        let wallet: Arc<Mutex<Option<WalletFn>>> = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&wallet);
        let locks: LockProvider = Arc::new(move || -> Option<Vec<OutputLock>> {
            let f = slot
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()?;
            let w = f()?;
            locks_of(&w)
        });
        let slot = Arc::clone(&wallet);
        let from: FromProvider = Arc::new(move || -> Option<u32> {
            let f = slot
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()?;
            let w = f()?;
            match w.try_lock() {
                Ok(g) => Some(wallet_needs_from(&g)),
                Err(TryLockError::Poisoned(p)) => Some(wallet_needs_from(&p.into_inner())),
                Err(TryLockError::WouldBlock) => None,
            }
        });
        let url = format!(
            "light client ({} peer-to-peer)",
            light.config().network.name()
        );
        Self {
            inner: Arc::new(Inner {
                source: LightSource::new(Arc::clone(&light), locks).with_from(from),
                light,
                wallet,
                url,
                fees,
            }),
        }
    }

    /// Watch the locks of the wallet `wallet` returns: the service's loaded wallet, which a
    /// create or restore replaces (`move || weak_service.upgrade()?.wallet()`).
    pub fn follow_wallet(
        &self,
        wallet: impl Fn() -> Option<Arc<Mutex<Wallet>>> + Send + Sync + 'static,
    ) {
        *self
            .inner
            .wallet
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(wallet));
    }

    /// The client.
    pub fn light(&self) -> &Arc<Light> {
        &self.inner.light
    }

    /// The chain source the sync uses.
    pub fn source(&self) -> &LightSource {
        &self.inner.source
    }

    /// Where a payment in the block at `tx_height` stands now: shown from 1 confirmation,
    /// confirmed from [`crate::LightConfig::confirmed_at`] (3).
    pub fn payment_state(&self, tx_height: u32) -> PaymentState {
        let tip = self.inner.light.status().decided.unwrap_or(0);
        PaymentState::of(tx_height, tip, self.inner.light.config().confirmed_at)
    }

    /// Wait until a peer was sent `tx` (queued as `wtxid`), for at most [`BROADCAST_WAIT`].
    fn wait_sent(
        &self,
        tx: &Transaction,
        wtxid: ltr_primitives::Wtxid,
    ) -> Result<Txid, ClientError> {
        let light = &self.inner.light;
        let end = Instant::now() + BROADCAST_WAIT;
        loop {
            let sent = light
                .broadcast_state(&wtxid)
                .map_err(|e| connection(&e))?
                .is_some_and(|s| s.sent_to > 0);
            if sent {
                return Ok(tx.txid());
            }
            if Instant::now() >= end {
                return Err(ClientError::Connection(
                    "no peer took the transaction: the light client has no connection".into(),
                ));
            }
            let _ = light.wait_for("a peer", Duration::from_millis(100), |_| false);
        }
    }
}

impl ChainSource for LightNode {
    fn tip_height(&self) -> Result<u32, String> {
        self.inner.source.tip_height()
    }
    fn block_hash(&self, height: u32) -> Result<Option<BlockHash>, String> {
        self.inner.source.block_hash(height)
    }
    fn block(&self, hash: &BlockHash) -> Result<Block, String> {
        self.inner.source.block(hash)
    }
    fn mempool_txids(&self) -> Result<Vec<Txid>, String> {
        self.inner.source.mempool_txids()
    }
    fn mempool_tx(&self, txid: &Txid) -> Result<Option<Transaction>, String> {
        self.inner.source.mempool_tx(txid)
    }
    fn caught_up(&self) -> Result<bool, String> {
        self.inner.source.caught_up()
    }
    fn rescan_from(&self) -> Result<Option<u32>, String> {
        self.inner.source.rescan_from()
    }
}

fn connection(e: &LightError) -> ClientError {
    ClientError::Connection(e.to_string())
}

impl NodeApi for LightNode {
    fn url(&self) -> &str {
        &self.inner.url
    }

    fn network(&self) -> Result<Network, String> {
        Ok(self.inner.light.config().network)
    }

    /// Queue `tx` for two peers (one when only two are connected) and wait until one has it.
    /// That a peer it was not sent to has it too shows in [`Light::broadcast_state`]. A light
    /// client hears of no refusal: a transaction no peer shows back leaves the mempool view after
    /// [`crate::engine::UNCONFIRMED_GRACE_SECS`].
    fn broadcast(&self, tx: &Transaction) -> Result<Txid, ClientError> {
        let light = &self.inner.light;
        let wtxid = light.broadcast(tx.clone()).map_err(|e| connection(&e))?;
        self.wait_sent(tx, wtxid)
    }

    /// Send `tx` again to every connected peer at once (a swap's stuck claim or refund: the two
    /// peers a first send reaches may never relay it), and wait until one has it.
    fn rebroadcast(&self, tx: &Transaction) -> Result<Txid, ClientError> {
        let light = &self.inner.light;
        let wtxid = light.rebroadcast(tx.clone()).map_err(|e| connection(&e))?;
        self.wait_sent(tx, wtxid)
    }

    /// A light client never sees the coins a transaction spends, so never its fee.
    fn mempool_entry(&self, _txid: &Txid) -> Option<(u64, u64, bool)> {
        None
    }

    /// The last decided height that the filter cross-check or the scan checkpoint backs,
    /// without waiting for one ([`crate::source::known_height`]): [`ChainSource::tip_height`]
    /// would wait up to a minute for the scan.
    fn known_height(&self) -> Option<u32> {
        self.inner.source.known_height()
    }

    /// The wallet service's rate for `target` within its bounds ([`crate::fees`]), or the relay
    /// floor on a node made without one.
    fn fee_rate(&self, target: u32) -> Option<u64> {
        Some(
            self.inner
                .fees
                .as_ref()
                .map_or(POLICY_MIN_FEE_RATE, |f| f.rate(target)),
        )
    }

    fn best_block_hash(&self) -> Result<BlockHash, String> {
        self.inner
            .light
            .status()
            .tip
            .map(|t| t.hash)
            .ok_or_else(|| "the light client has no headers yet".into())
    }

    fn header(&self, hash: &BlockHash) -> Result<HeaderInfo, String> {
        let (height, header, chainwork) = self
            .inner
            .light
            .header_info(*hash)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| {
                format!(
                    "block {hash} is not among the light client's last {} blocks",
                    crate::headers::RECENT
                )
            })?;
        Ok(HeaderInfo {
            height,
            time: header.time,
            chainwork,
            active: true,
            prev: (height > 0).then_some(header.prev_hash),
        })
    }

    /// `block` whenever the header tip or the scanned height moves; a keep-alive (empty name)
    /// every 30 s of quiet.
    fn follow_events(&self, on_event: &mut dyn FnMut(&str) -> bool) -> Result<(), String> {
        let light = &self.inner.light;
        let key = |s: &crate::Status| (s.tip.map(|t| t.hash), s.decided);
        let mut last = key(&light.status());
        loop {
            match light.wait_for("an event", KEEP_ALIVE, |s| key(s) != last) {
                Ok(s) => {
                    last = key(&s);
                    if !on_event("block") {
                        return Ok(());
                    }
                }
                Err(LightError::Timeout(_)) => {
                    if !on_event("") {
                        return Ok(());
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::LightConfig;
    use crate::fees::{FeePolicy, Fetch};

    /// A light client on regtest that connects nowhere.
    fn offline(dir: &std::path::Path) -> Arc<Light> {
        let mut cfg = LightConfig::new(Network::Regtest, dir);
        cfg.dns_seeds.clear();
        cfg.fixed_seeds.clear();
        Arc::new(Light::start(cfg).unwrap())
    }

    #[test]
    fn the_fee_rate_is_the_wallet_service_s_when_one_is_given() {
        let dir = tempfile::tempdir().unwrap();
        let light = offline(dir.path());
        let fetch: Fetch = Arc::new(|_: &str| {
            Ok(br#"{"estimated":true,"floor":1,"fast":40,"normal":25,"slow":3}"#.to_vec())
        });
        let fees = FeeOracle::new(
            vec!["https://wallet.example/api/wallet/v1".into()],
            fetch,
            FeePolicy::default(),
        );
        let node = LightNode::with_fees(Arc::clone(&light), fees.clone());
        assert!(fees.wait_idle(Duration::from_secs(10)));
        assert_eq!(node.fee_rate(1), Some(40));
        assert_eq!(node.fee_rate(6), Some(25));
        assert_eq!(node.fee_rate(144), Some(3));
        // Without one, the relay floor.
        assert_eq!(LightNode::new(light).fee_rate(6), Some(POLICY_MIN_FEE_RATE));
    }

    #[test]
    fn with_the_service_unreachable_the_fee_rate_is_the_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let fetch: Fetch = Arc::new(|_: &str| Err("unreachable".into()));
        let fees = FeeOracle::new(
            vec!["https://wallet.example/api/wallet/v1".into()],
            fetch,
            FeePolicy::default(),
        );
        let node = LightNode::with_fees(offline(dir.path()), fees.clone());
        assert!(fees.wait_idle(Duration::from_secs(10)));
        assert_eq!(
            node.fee_rate(6),
            Some(POLICY_MIN_FEE_RATE * crate::fees::DEFAULT_MULTIPLIER)
        );
    }
}
