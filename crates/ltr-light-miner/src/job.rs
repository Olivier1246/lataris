//! The work: what a full node's `getblocktemplate` gives for an empty block on the same tip, built
//! from the light client's header chain ([`NextBlock`]), and the checks a found block passes
//! before it is sent.

use std::sync::atomic::AtomicBool;

use ltr_consensus::Params;
use ltr_consensus::params::MAX_FUTURE_BLOCK_TIME;
use ltr_consensus::pow::{PowError, PowHasher, hash_meets_target, target_from_compact};
use ltr_consensus::validation::{
    HeaderContext, check_block, check_block_contextual, check_header_contextual,
};
use ltr_light::NextBlock;
use ltr_miner::work::Job;
use ltr_primitives::{Amount, Block};

use crate::Launch;

/// The header version `ltr-node`'s templates carry (`mining::BLOCK_VERSION`; no consensus rule
/// reads it since [BLK-1] was withdrawn).
pub const BLOCK_VERSION: u32 = 1;

/// The job for an empty block on top of `next`'s parent: its height, parent, `bits` and RandomX
/// key as the header chain demands of the tip's child; the earliest time after the median of the
/// last 11 ([BLK-7]); and a coinbase worth this height's subsidy ([SUBSIDY-1], nothing during the
/// launch period), the only transaction.
pub fn job(next: &NextBlock, params: &Params, id: u64) -> Result<Job, String> {
    let target = target_from_compact(next.bits)
        .map_err(|e| format!("bits {:08x}: {e:?}", next.bits))?
        .to_be_bytes::<32>();
    Ok(Job {
        id,
        height: next.height,
        prev_hash: next.prev_hash,
        version: BLOCK_VERSION,
        bits: next.bits,
        target,
        seed_hash: next.seed,
        next_seed_hash: next.next_seed,
        min_time: next.parent_mtp.saturating_add(1),
        coinbase_value: params.subsidy(next.height),
        txs: Vec::new(),
        fees: Amount::ZERO,
        longpollid: String::new(),
        stale: AtomicBool::new(false),
    })
}

/// The time a block of `job` carries at `now`: the clock, but never before the job's earliest
/// time; `None` when that earliest time is more than two hours ahead of `now` ([BLK-8]: nodes
/// would refuse the block until their clocks catch up).
pub fn block_time(job: &Job, now: u64) -> Option<u64> {
    let t = now.max(job.min_time);
    (t <= now.saturating_add(MAX_FUTURE_BLOCK_TIME)).then_some(t)
}

/// The launch period as the app shows it, for a next block at `next_height`: `None` once that
/// block pays the subsidy, or on a network without a launch period.
pub fn launch(params: &Params, next_height: u32) -> Option<Launch> {
    let last = params.launch_free_blocks;
    let first = last.checked_add(1)?;
    (last > 0 && next_height <= last).then(|| Launch {
        last_free_height: last,
        first_paid_height: first,
        blocks_left: first.saturating_sub(next_height),
    })
}

/// Why a found block is not sent.
#[derive(Debug, thiserror::Error)]
pub enum CheckError {
    /// It breaks a rule.
    #[error("{0}")]
    Rule(String),
    /// Its proof of work could not be checked now (the engine is building a cache, or has no
    /// memory for one).
    #[error("the reference check could not run: {0}")]
    Pow(PowError),
}

/// Check a found `block` as a node will, before it is sent: a node scores an invalid block
/// as misbehaviour enough to refuse the sender's address for a day ([P2P-10]). The context-free
/// rules ([`check_block`]), the header in its context ([BLK-6]–[BLK-8]) at `now`, the coinbase's
/// height ([TX-7]) and value ([BLK-11]), and its proof of work by `engine`'s reference path
/// (interpreter and software AES), which does not share a JIT fault the search might have hit.
pub fn check_found(
    block: &Block,
    next: &NextBlock,
    params: &Params,
    now: u64,
    engine: &dyn PowHasher,
) -> Result<(), CheckError> {
    let rule = |e: String| CheckError::Rule(e);
    if block.header.prev_hash != next.prev_hash {
        return Err(rule("it does not build on the job's parent".into()));
    }
    check_block(block, params).map_err(|e| rule(e.to_string()))?;
    let ctx = HeaderContext {
        height: next.height,
        expected_bits: next.bits,
        parent_mtp: next.parent_mtp,
    };
    check_header_contextual(&block.header, &ctx, now).map_err(|e| rule(e.to_string()))?;
    check_block_contextual(block, &ctx).map_err(|e| rule(e.to_string()))?;
    let paid = block
        .txs
        .first()
        .and_then(|cb| Amount::checked_sum(cb.outputs.iter().map(|o| o.value)))
        .ok_or_else(|| rule("no coinbase, or its outputs overflow".into()))?;
    if paid > params.subsidy(next.height) {
        return Err(rule(format!(
            "the coinbase pays {} units, more than the subsidy",
            paid.units()
        )));
    }
    let target =
        target_from_compact(block.header.bits).map_err(|e| rule(format!("bits: {e:?}")))?;
    let hash = engine
        .hash_reference(&next.seed, &block.header.to_bytes())
        .map_err(CheckError::Pow)?;
    if !hash_meets_target(&hash, target) {
        return Err(rule(
            "its RandomX-LTR hash misses the target on the reference path".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use ltr_primitives::{BlockHash, Network};

    fn next(height: u32, network: Network) -> NextBlock {
        let p = ltr_consensus::params(network);
        NextBlock {
            height,
            prev_hash: BlockHash(ltr_crypto_hash(height)),
            bits: p.pow_limit_bits,
            parent_mtp: 1_800_000_000,
            seed: p.genesis_hash,
            next_seed: None,
        }
    }

    fn ltr_crypto_hash(n: u32) -> ltr_crypto::Hash256 {
        ltr_crypto::sha256(&n.to_le_bytes())
    }

    #[test]
    fn the_coinbase_is_worth_nothing_until_the_launch_period_ends() {
        // [SUBSIDY-1], ADR 0013: main pays nothing for blocks 1 to 4,320, then 5 LTR.
        let main = ltr_consensus::params(Network::Main);
        assert_eq!(main.launch_free_blocks, 4_320);
        for (height, units) in [
            (1, 0),
            (4_320, 0),
            (4_321, 5 * ltr_primitives::COIN),
            (2_100_000, 5 * ltr_primitives::COIN / 2),
        ] {
            let j = job(&next(height, Network::Main), main, 1).unwrap();
            assert_eq!(j.coinbase_value.units(), units, "height {height}");
            let b = j.block(&ltr_primitives::OutputLock::data(b"x").unwrap(), b"t", 0);
            assert_eq!(b.txs.len(), 1, "an empty block: the coinbase alone");
            assert_eq!(b.txs[0].lock_time, u64::from(height), "[TX-7]");
        }
        // The testnet has no launch period.
        let testnet = ltr_consensus::params(Network::Devnet);
        assert_eq!(
            job(&next(1, Network::Devnet), testnet, 1)
                .unwrap()
                .coinbase_value
                .units(),
            5 * ltr_primitives::COIN
        );
    }

    #[test]
    fn the_launch_period_is_shown_while_the_next_block_pays_nothing() {
        let main = ltr_consensus::params(Network::Main);
        assert_eq!(
            launch(main, 1),
            Some(Launch {
                last_free_height: 4_320,
                first_paid_height: 4_321,
                blocks_left: 4_320
            })
        );
        assert_eq!(launch(main, 4_320).map(|l| l.blocks_left), Some(1));
        assert_eq!(launch(main, 4_321), None);
        assert_eq!(launch(ltr_consensus::params(Network::Devnet), 1), None);
        assert_eq!(launch(ltr_consensus::params(Network::Regtest), 1), None);
    }

    #[test]
    fn the_time_is_the_clock_after_the_median_and_never_two_hours_ahead() {
        let p = ltr_consensus::params(Network::Regtest);
        let j = job(&next(5, Network::Regtest), p, 1).unwrap();
        assert_eq!(j.min_time, 1_800_000_001);
        assert_eq!(block_time(&j, 1_900_000_000), Some(1_900_000_000));
        assert_eq!(
            block_time(&j, 1_700_000_000),
            None,
            "the chain is far ahead of the clock"
        );
        let close = j.min_time - MAX_FUTURE_BLOCK_TIME;
        assert_eq!(block_time(&j, close), Some(j.min_time));
        assert_eq!(block_time(&j, close - 1), None);
    }

    /// Set the nonce of `b` so that its stand-in hash (SHA256d, whatever the key) meets its target
    /// (`meets`) or misses it.
    fn grind(b: &mut Block, meets: bool) {
        let target = target_from_compact(b.header.bits).unwrap();
        for nonce in 0.. {
            b.header.nonce = nonce;
            let h = ltr_crypto::sha256d(&b.header.to_bytes());
            if hash_meets_target(&h, target) == meets {
                return;
            }
        }
    }

    #[test]
    fn a_found_block_is_sent_only_if_a_node_would_take_it() {
        let net = Network::Regtest;
        let p = ltr_consensus::params(net);
        let dir = tempfile::tempdir().unwrap();
        let next = ltr_light::headers::HeaderChain::open(dir.path(), net)
            .unwrap()
            .next_block()
            .unwrap();
        let j = job(&next, p, 1).unwrap();
        let payee = ltr_consensus::testkit::TestKey::new(1).lock();
        let now = j.min_time + 600;
        let made = |extra: &[u8]| {
            let mut b = j.block(&payee, extra, block_time(&j, now).unwrap());
            grind(&mut b, true);
            b
        };
        let engine = ltr_consensus::testkit::Sha256dPow;
        let rule = |b: &Block| match check_found(b, &next, p, now, &engine) {
            Err(CheckError::Rule(e)) => e,
            other => panic!("not refused by a rule: {other:?}"),
        };
        let good = made(b"/lataris-miner-android/");
        check_found(&good, &next, p, now, &engine).unwrap();

        // The engine cannot check it now (a cache being built): no verdict, the caller waits.
        ltr_consensus::testkit::hold_key_busy(next.seed, true);
        let busy = check_found(&good, &next, p, now, &engine);
        ltr_consensus::testkit::hold_key_busy(next.seed, false);
        assert!(
            matches!(busy, Err(CheckError::Pow(PowError::Busy(_)))),
            "{busy:?}"
        );

        let mut b = good.clone();
        grind(&mut b, false);
        assert!(rule(&b).contains("misses the target"));

        let mut b = good.clone();
        b.header.prev_hash = BlockHash(ltr_crypto_hash(7));
        assert!(rule(&b).contains("parent"));

        // One unit more than the subsidy, the roots set again and solved again.
        let mut b = good.clone();
        b.txs[0].outputs[0].value = Amount::from_units(j.coinbase_value.units() + 1);
        ltr_node::mining::update_roots(&mut b);
        grind(&mut b, true);
        let e = rule(&b);
        assert!(e.contains("more than the subsidy"), "{e}");

        // At the median time past, not after it ([BLK-7]).
        let mut b = good.clone();
        b.header.time = next.parent_mtp;
        grind(&mut b, true);
        rule(&b);

        // The coinbase must commit to the height ([TX-7]).
        let mut b = good;
        b.txs[0].lock_time += 1;
        ltr_node::mining::update_roots(&mut b);
        grind(&mut b, true);
        rule(&b);
    }
}
