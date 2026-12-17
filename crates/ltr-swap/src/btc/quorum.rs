//! Reading Bitcoin through a quorum of independent sources (design §6).
//!
//! A decisive fact must be seen by at least two operators with identical outpoint, amount and
//! script, each with a Merkle proof against a header whose proof of work meets its `bits` within
//! the network's limit; tips may differ by at most 2 blocks or 30 minutes. The user's own
//! `bitcoind` alone is enough (it validates everything itself).

use std::sync::Arc;

use crate::btc::fees::FeeRate;
use crate::btc::proof::{header_hash, header_merkle_root, header_pow_ok, verify_merkle};
use crate::btc::source::{BitcoinSource, ScriptUtxo};
use crate::btc::tx::{OutPoint, Tx};
use crate::chain::{ChainId, TipView, agree_tips};
use crate::error::{Result, SwapError};
use crate::net::BtcNetwork;

/// The highest fee rate an estimate is ever taken at (500 sat/vB): no source, nor all of them
/// together, can make the wallet pay more per byte.
pub const MAX_FEE_RATE: FeeRate = FeeRate(500_000);

/// A lock seen by enough sources.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockFact {
    /// The output.
    pub outpoint: OutPoint,
    /// Its value.
    pub value: u64,
    /// Confirmations, the least any agreeing source gives (0: in the mempool).
    pub confirmations: u64,
}

/// Several sources read as one.
pub struct BtcQuorum {
    sources: Vec<Arc<dyn BitcoinSource>>,
    network: BtcNetwork,
    /// Whose proof-of-work limit headers are checked against: the network's, except in tests
    /// that run main's timings on the in-memory chain (its headers carry regtest work).
    pow_network: BtcNetwork,
    min_sources: usize,
    fallback_fee: FeeRate,
}

/// One source's sighting of a lock.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Sighting {
    outpoint: OutPoint,
    value: u64,
    confirmations: u64,
}

impl BtcQuorum {
    /// At least two independent sources.
    pub fn new(sources: Vec<Arc<dyn BitcoinSource>>, network: BtcNetwork) -> Result<Self> {
        if sources.len() < 2 {
            return Err(SwapError::Config(
                "Bitcoin needs at least two independent sources, or the user's own bitcoind".into(),
            ));
        }
        Ok(Self {
            sources,
            network,
            pow_network: network,
            min_sources: 2,
            fallback_fee: FeeRate(2_000),
        })
    }

    /// The user's own node, alone.
    pub fn own_node(source: Arc<dyn BitcoinSource>, network: BtcNetwork) -> Self {
        Self {
            sources: vec![source],
            network,
            pow_network: network,
            min_sources: 1,
            fallback_fee: FeeRate(2_000),
        }
    }

    /// Headers checked against regtest's proof-of-work limit: main's timings on the in-memory
    /// chain, whose headers carry regtest work.
    #[cfg(test)]
    #[must_use]
    pub(crate) const fn with_sim_work(mut self) -> Self {
        self.pow_network = BtcNetwork::Regtest;
        self
    }

    /// The fee rate used when no source gives an estimate (regtest gives none).
    #[must_use]
    pub const fn with_fallback_fee(mut self, rate: FeeRate) -> Self {
        self.fallback_fee = rate;
        self
    }

    /// The network.
    pub const fn network(&self) -> BtcNetwork {
        self.network
    }

    /// The agreed tip.
    pub fn tip_view(&self) -> Result<TipView> {
        let tips: Vec<_> = self.sources.iter().filter_map(|s| s.tip().ok()).collect();
        agree_tips(ChainId::Bitcoin, &tips, self.min_sources)
    }

    /// What one source shows of outputs paying exactly `amount` (any amount: `None`) to
    /// `script_pubkey`, each confirmed one checked by Merkle proof and header proof of work.
    fn sightings(
        &self,
        source: &dyn BitcoinSource,
        script_pubkey: &[u8],
        amount: Option<u64>,
    ) -> Result<Vec<Sighting>> {
        let tip = source.tip()?.height;
        let mut out = Vec::new();
        for txid in source.script_history(script_pubkey)? {
            let Some(tx) = source.tx(&txid)? else {
                continue;
            };
            if tx.txid() != txid {
                return Err(SwapError::Disagree(format!(
                    "{} served another transaction",
                    source.name()
                )));
            }
            for (vout, o) in tx.outputs.iter().enumerate() {
                if o.script_pubkey != script_pubkey || amount.is_some_and(|a| a != o.value) {
                    continue;
                }
                let outpoint = OutPoint {
                    txid,
                    vout: u32::try_from(vout).map_err(|_| SwapError::overflow("vout"))?,
                };
                let confirmations = self.proven_confirmations(source, &txid, tip)?;
                out.push(Sighting {
                    outpoint,
                    value: o.value,
                    confirmations,
                });
            }
        }
        Ok(out)
    }

    /// Confirmations of `txid` at one source, after checking its proof (0: in the mempool).
    fn proven_confirmations(
        &self,
        source: &dyn BitcoinSource,
        txid: &[u8; 32],
        tip: u64,
    ) -> Result<u64> {
        let Some(status) = source.tx_status(txid)? else {
            return Ok(0);
        };
        let (true, Some(height), Some(hash)) =
            (status.confirmed, status.block_height, status.block_hash)
        else {
            return Ok(0);
        };
        let header = source.header(&hash)?;
        let proof = source.merkle_proof(txid)?;
        let ok = header_hash(&header) == hash
            && header_pow_ok(&header, self.pow_network)
            && proof.is_some_and(|p| {
                p.block_height == height && verify_merkle(txid, &p, &header_merkle_root(&header))
            });
        if !ok {
            return Err(SwapError::Disagree(format!(
                "{} gave a bad proof for {}",
                source.name(),
                crate::btc::tx::txid_to_hex(txid)
            )));
        }
        // The proof's block must be the one enough sources have at that height: a header with
        // valid work on a branch nobody else follows proves nothing (unconfirmed until then).
        let on_chain = self
            .sources
            .iter()
            .filter(|s| s.block_hash(height).is_ok_and(|h| h == hash))
            .count();
        if on_chain < self.min_sources {
            return Ok(0);
        }
        Ok(tip
            .checked_sub(height)
            .and_then(|d| d.checked_add(1))
            .unwrap_or(0))
    }

    /// The output paying exactly `amount` (any amount: `None`) to `script_pubkey`, if enough
    /// sources show it (with valid proofs for a confirmed one). A source caught giving a bad
    /// proof or a transaction that is not the one asked for makes it "sources disagree".
    pub fn lock_fact(&self, script_pubkey: &[u8], amount: Option<u64>) -> Result<Option<LockFact>> {
        let mut best: Option<LockFact> = None;
        for f in self.lock_facts(script_pubkey, amount)? {
            if best.is_none_or(|b| f.confirmations > b.confirmations) {
                best = Some(f);
            }
        }
        Ok(best)
    }

    /// Every output paying exactly `amount` (any amount: `None`) to `script_pubkey` that enough
    /// sources show, as [`BtcQuorum::lock_fact`] checks them.
    pub fn lock_facts(&self, script_pubkey: &[u8], amount: Option<u64>) -> Result<Vec<LockFact>> {
        let mut seen: Vec<Vec<Sighting>> = Vec::new();
        for s in &self.sources {
            match self.sightings(s.as_ref(), script_pubkey, amount) {
                Ok(v) => seen.push(v),
                Err(e @ SwapError::Disagree(_)) => return Err(e),
                Err(_) => {}
            }
        }
        let mut facts: Vec<LockFact> = Vec::new();
        let candidates: Vec<Sighting> = seen.iter().flatten().copied().collect();
        for c in candidates {
            if facts.iter().any(|f| f.outpoint == c.outpoint) {
                continue;
            }
            let agreeing: Vec<u64> = seen
                .iter()
                .filter_map(|v| {
                    v.iter()
                        .find(|s| s.outpoint == c.outpoint && s.value == c.value)
                        .map(|s| s.confirmations)
                })
                .collect();
            if agreeing.len() < self.min_sources {
                continue;
            }
            let confirmations = agreeing.iter().copied().min().unwrap_or(0);
            facts.push(LockFact {
                outpoint: c.outpoint,
                value: c.value,
                confirmations,
            });
        }
        Ok(facts)
    }

    /// Whether any source shows an output paying exactly `amount` to `script_pubkey`, confirmed
    /// or in its mempool: one is enough (a payment of another amount, dust, is not it). An error
    /// unless at least `min_sources` answered, so a source that cannot be read is never taken for
    /// "nothing there".
    pub fn any_output(&self, script_pubkey: &[u8], amount: u64) -> Result<bool> {
        let mut answered = 0usize;
        for s in &self.sources {
            if let Ok(seen) = self.sightings(s.as_ref(), script_pubkey, Some(amount)) {
                if !seen.is_empty() {
                    return Ok(true);
                }
                answered = answered.saturating_add(1);
            }
        }
        if answered < self.min_sources {
            return Err(SwapError::Disagree(format!(
                "{answered} of {} sources answered",
                self.min_sources
            )));
        }
        Ok(false)
    }

    /// What each source says spends `outpoint`: a transaction that really spends it (checked
    /// by its id and its inputs), per source; an error if no source answered.
    fn spends_of(&self, outpoint: &OutPoint) -> Result<Vec<Tx>> {
        let mut errors = 0usize;
        let mut out = Vec::new();
        for s in &self.sources {
            match s.outspend(outpoint) {
                Ok(Some(txid)) => {
                    if let Ok(Some(tx)) = s.tx(&txid)
                        && tx.txid() == txid
                        && tx.inputs.iter().any(|i| i.prevout == *outpoint)
                    {
                        out.push(tx);
                    }
                }
                Ok(None) => {}
                Err(_) => errors = errors.saturating_add(1),
            }
        }
        if errors == self.sources.len() {
            return Err(SwapError::Disagree("no source answered".into()));
        }
        Ok(out)
    }

    /// The transaction spending `outpoint`, once at least `min_sources` sources show the same
    /// one: a decision (the lock is gone; no refund, no fee bump) never rests on one source.
    pub fn find_spend(&self, outpoint: &OutPoint) -> Result<Option<Tx>> {
        let spends = self.spends_of(outpoint)?;
        Ok(spends
            .iter()
            .find(|t| {
                let id = t.txid();
                spends.iter().filter(|u| u.txid() == id).count() >= self.min_sources
            })
            .cloned())
    }

    /// A transaction spending `outpoint` that any one source shows: enough to read a preimage
    /// from, which the caller checks against the hash lock (it proves itself).
    pub fn find_spend_any(&self, outpoint: &OutPoint) -> Result<Option<Tx>> {
        Ok(self.spends_of(outpoint)?.into_iter().next())
    }

    /// Confirmations of `txid` (the least among sources that know it; `None` unless enough do).
    pub fn confirmations(&self, txid: &[u8; 32]) -> Result<Option<u64>> {
        let mut confs = Vec::new();
        for s in &self.sources {
            let Ok(tip) = s.tip() else { continue };
            if let Ok(Some(st)) = s.tx_status(txid) {
                let c = match st.block_height {
                    Some(h) if st.confirmed => tip
                        .height
                        .checked_sub(h)
                        .and_then(|d| d.checked_add(1))
                        .unwrap_or(0),
                    _ => 0,
                };
                confs.push(c);
            }
        }
        if confs.len() < self.min_sources {
            return Ok(None);
        }
        Ok(confs.into_iter().min())
    }

    /// Send `tx` through every source; an error only if none took it.
    pub fn broadcast(&self, tx: &Tx) -> Result<()> {
        let mut last = None;
        let mut ok = false;
        for s in &self.sources {
            match s.broadcast(tx) {
                Ok(_) => ok = true,
                Err(e) => last = Some(e),
            }
        }
        match (ok, last) {
            (true, _) => Ok(()),
            (false, Some(e)) => Err(e),
            (false, None) => Err(SwapError::Disagree("no source".into())),
        }
    }

    /// The median of the sources' estimates (the lower middle one of an even count), once at
    /// least `min_sources` give one, else the fallback; never above [`MAX_FEE_RATE`]. A lying
    /// source moves it no further than an honest source's estimate. For funding: a transaction
    /// with a deadline takes [`Self::deadline_fee_estimate`].
    pub fn fee_estimate(&self, target_blocks: u16) -> FeeRate {
        self.estimate_at(target_blocks, |n| n.saturating_sub(1) / 2)
    }

    /// The rate of a transaction with a deadline (a claim, a refund, and their bumps): the upper
    /// median of the sources' estimates (the higher middle one of an even count; of two, the
    /// higher), so one of two sources answering low cannot price it below what it needs (review
    /// F, L3, as review E, M1 for Ethereum). Of three or more it is a real middle, as
    /// [`Self::fee_estimate`]'s; the same fallback and ceiling.
    pub fn deadline_fee_estimate(&self, target_blocks: u16) -> FeeRate {
        self.estimate_at(target_blocks, |n| n / 2)
    }

    /// The estimate at index `pick(count)` of the sorted answers.
    fn estimate_at(&self, target_blocks: u16, pick: fn(usize) -> usize) -> FeeRate {
        let mut rates: Vec<FeeRate> = self
            .sources
            .iter()
            .filter_map(|s| s.fee_estimate(target_blocks).ok())
            .collect();
        rates.sort_unstable();
        let median = if rates.len() < self.min_sources {
            None
        } else {
            rates.get(pick(rates.len())).copied()
        };
        median.unwrap_or(self.fallback_fee).min(MAX_FEE_RATE)
    }

    /// Unspent outputs paying `script_pubkey` that enough sources agree on.
    pub fn script_utxos(&self, script_pubkey: &[u8]) -> Result<Vec<ScriptUtxo>> {
        let lists: Vec<Vec<ScriptUtxo>> = self
            .sources
            .iter()
            .filter_map(|s| s.script_utxos(script_pubkey).ok())
            .collect();
        if lists.len() < self.min_sources {
            return Err(SwapError::Disagree("too few sources answered".into()));
        }
        let mut out: Vec<ScriptUtxo> = Vec::new();
        for u in lists.iter().flatten() {
            if out.iter().any(|o| o.outpoint == u.outpoint) {
                continue;
            }
            let same: Vec<&ScriptUtxo> = lists
                .iter()
                .filter_map(|l| {
                    l.iter()
                        .find(|x| x.outpoint == u.outpoint && x.value == u.value)
                })
                .collect();
            if same.len() >= self.min_sources {
                // Confirmed only if every agreeing source says so.
                let height = if same.iter().all(|x| x.height.is_some()) {
                    same.iter().filter_map(|x| x.height).max()
                } else {
                    None
                };
                out.push(ScriptUtxo { height, ..*u });
            }
        }
        Ok(out)
    }

    /// Every transaction any source shows touching `script_pubkey` (restore checks each).
    pub fn script_history(&self, script_pubkey: &[u8]) -> Result<Vec<[u8; 32]>> {
        let mut out: Vec<[u8; 32]> = Vec::new();
        let mut answered = 0usize;
        for s in &self.sources {
            if let Ok(h) = s.script_history(script_pubkey) {
                answered = answered.saturating_add(1);
                for t in h {
                    if !out.contains(&t) {
                        out.push(t);
                    }
                }
            }
        }
        if answered == 0 {
            return Err(SwapError::Disagree("no source gave a history".into()));
        }
        Ok(out)
    }

    /// A transaction from any source, checked against its id.
    pub fn tx(&self, txid: &[u8; 32]) -> Result<Option<Tx>> {
        for s in &self.sources {
            if let Ok(Some(tx)) = s.tx(txid)
                && &tx.txid() == txid
            {
                return Ok(Some(tx));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use crate::btc::sim::{Lie, SimBitcoin};
    use crate::btc::tx::{TxIn, TxOut};

    const T0: u64 = 1_800_000_000;

    fn chain() -> SimBitcoin {
        let c = SimBitcoin::new(T0).unwrap();
        c.mine(12).unwrap();
        c
    }

    fn quorum(c: &SimBitcoin, lie: Lie) -> BtcQuorum {
        BtcQuorum::new(
            vec![Arc::new(c.source("a")), Arc::new(c.lying_source("b", lie))],
            BtcNetwork::Regtest,
        )
        .unwrap()
    }

    fn p2wsh() -> Vec<u8> {
        let mut s = vec![0x00, 0x20];
        s.extend_from_slice(&[7; 32]);
        s
    }

    #[test]
    fn single_source_only_when_own_node() {
        let c = chain();
        assert!(BtcQuorum::new(vec![Arc::new(c.source("a"))], BtcNetwork::Regtest).is_err());
        let own = BtcQuorum::own_node(Arc::new(c.source("a")), BtcNetwork::Regtest);
        assert_eq!(own.tip_view().unwrap().sources, 1);
    }

    #[test]
    fn tips_within_two_blocks_agree() {
        let c = chain();
        let v = quorum(&c, Lie::Behind(2)).tip_view().unwrap();
        assert_eq!(v.height_max - v.height_min, 2);
        assert!(v.mtp_min < v.mtp_max);
        assert!(matches!(
            quorum(&c, Lie::Behind(3)).tip_view(),
            Err(SwapError::Disagree(_))
        ));
    }

    #[test]
    fn lock_fact_needs_both_sources_and_exact_amount() {
        let c = chain();
        c.fund(&p2wsh(), 50_000).unwrap();
        let q = quorum(&c, Lie::None);
        let f = q.lock_fact(&p2wsh(), Some(50_000)).unwrap().unwrap();
        assert_eq!(f.confirmations, 0, "mempool");
        c.mine(2).unwrap();
        let f = q.lock_fact(&p2wsh(), Some(50_000)).unwrap().unwrap();
        assert_eq!((f.value, f.confirmations), (50_000, 2));
        assert_eq!(
            q.lock_fact(&p2wsh(), Some(49_999)).unwrap(),
            None,
            "exact amount only"
        );
        assert_eq!(
            quorum(&c, Lie::Hide)
                .lock_fact(&p2wsh(), Some(50_000))
                .unwrap(),
            None,
            "one source is not two"
        );
    }

    #[test]
    fn disagreeing_lock_is_not_a_fact() {
        let c = chain();
        c.fund(&p2wsh(), 50_000).unwrap();
        c.mine(1).unwrap();
        // A source serving altered transactions is caught by the txid check.
        assert!(matches!(
            quorum(&c, Lie::AlteredValues).lock_fact(&p2wsh(), Some(50_000)),
            Err(SwapError::Disagree(_))
        ));
    }

    #[test]
    fn one_lying_source_cannot_set_the_fee() {
        let c = chain();
        c.set_fee_rate(FeeRate(5_000)).unwrap();
        // One of two sources claims 10,000 sat/vB: the estimate stays the honest one's.
        let q = quorum(&c, Lie::Fee(FeeRate(10_000_000)));
        assert_eq!(q.fee_estimate(2), FeeRate(5_000));
        // Of three, the median.
        let q = BtcQuorum::new(
            vec![
                Arc::new(c.source("a")),
                Arc::new(c.lying_source("b", Lie::Fee(FeeRate(9_000)))),
                Arc::new(c.lying_source("c", Lie::Fee(FeeRate(10_000_000)))),
            ],
            BtcNetwork::Regtest,
        )
        .unwrap();
        assert_eq!(q.fee_estimate(2), FeeRate(9_000));
        // Every source agrees on an absurd rate: the hard ceiling holds.
        c.set_fee_rate(FeeRate(50_000_000)).unwrap();
        let r = quorum(&c, Lie::None).fee_estimate(2);
        assert!(r <= FeeRate(500_000), "{r:?}");
    }

    /// Review F, L3: with two sources, a claim's or a refund's rate is the higher estimate, so
    /// one source answering low cannot price a transaction with a deadline below what it needs
    /// (as review E, M1 for Ethereum). Funding keeps the lower; of three, both are the median.
    #[test]
    fn a_deadline_s_rate_is_the_higher_of_two_sources() {
        let c = chain();
        c.set_fee_rate(FeeRate(5_000)).unwrap();
        let q = quorum(&c, Lie::Fee(FeeRate(1_000)));
        assert_eq!(q.fee_estimate(2), FeeRate(1_000));
        assert_eq!(q.deadline_fee_estimate(2), FeeRate(5_000));
        // One of two answering high moves a deadline's rate no further than the ceiling.
        let q = quorum(&c, Lie::Fee(FeeRate(10_000_000)));
        assert_eq!(q.deadline_fee_estimate(2), MAX_FEE_RATE);
        let q = BtcQuorum::new(
            vec![
                Arc::new(c.source("a")),
                Arc::new(c.lying_source("b", Lie::Fee(FeeRate(1_000)))),
                Arc::new(c.lying_source("c", Lie::Fee(FeeRate(10_000_000)))),
            ],
            BtcNetwork::Regtest,
        )
        .unwrap();
        assert_eq!(q.fee_estimate(2), FeeRate(5_000));
        assert_eq!(q.deadline_fee_estimate(2), FeeRate(5_000));
        // Too few answering: the fallback, as for funding.
        let q = quorum(&c, Lie::None);
        assert_eq!(q.deadline_fee_estimate(2), q.fee_estimate(2));
    }

    #[test]
    fn a_spend_needs_two_sources_and_must_spend_the_outpoint() {
        let c = chain();
        let op = c.fund(&p2wsh(), 50_000).unwrap();
        let unrelated = c.fund(&p2wsh(), 40_000).unwrap();
        c.mine(1).unwrap();
        // One source says `op` was spent by a transaction that does not spend it.
        let q = quorum(&c, Lie::Outspend(unrelated.txid));
        assert_eq!(q.find_spend(&op).unwrap(), None);
    }

    #[test]
    fn a_proof_counts_only_for_a_block_on_the_agreed_chain() {
        let c = chain();
        c.fund(&p2wsh(), 50_000).unwrap();
        c.mine(3).unwrap();
        // One source's chain has other blocks: its proof is against a header the other source
        // does not have, so the lock is not confirmed.
        let f = quorum(&c, Lie::Fork)
            .lock_fact(&p2wsh(), Some(50_000))
            .unwrap()
            .unwrap();
        assert_eq!(f.confirmations, 0);
        let f = quorum(&c, Lie::None)
            .lock_fact(&p2wsh(), Some(50_000))
            .unwrap()
            .unwrap();
        assert_eq!(f.confirmations, 3);
    }

    #[test]
    fn spends_utxos_and_broadcast() {
        let c = chain();
        let op = c.fund(&p2wsh(), 50_000).unwrap();
        c.mine(1).unwrap();
        let q = quorum(&c, Lie::None);
        assert_eq!(q.script_utxos(&p2wsh()).unwrap().len(), 1);
        assert_eq!(q.find_spend(&op).unwrap(), None);
        assert_eq!(q.confirmations(&op.txid).unwrap(), Some(1));
        // An unsigned spend of an HTLC is refused by every source.
        let tx = Tx {
            version: 2,
            inputs: vec![TxIn {
                prevout: op,
                script_sig: vec![],
                sequence: 0xFFFF_FFFD,
                witness: vec![],
            }],
            outputs: vec![TxOut {
                value: 1_000,
                script_pubkey: p2wsh(),
            }],
            lock_time: 0,
        };
        assert!(q.broadcast(&tx).is_err());
        assert_eq!(q.fee_estimate(2), FeeRate(2_000));
        assert_eq!(q.script_history(&p2wsh()).unwrap().len(), 1);
        assert_eq!(q.tx(&op.txid).unwrap().unwrap().txid(), op.txid);
    }
}
