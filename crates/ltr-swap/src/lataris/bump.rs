//! Fee bumping of the Lataris side of a swap (docs/SWAPS.md, "Fees of the Lataris side").
//!
//! A swap's Lataris transactions are priced once, when built. One that stays unconfirmed past the
//! relevant timeout lets the counterparty's competing spend in (its refund after a claim's lock
//! time, its claim against a late refund), and one side could end with both coins. So every
//! Lataris transaction this wallet can sign again is followed until it confirms:
//!
//! - **What.** The lock it funded (a child pays for it: its txid, which the record, the memo and
//!   the counterparty's confirmations count on, stays the same); the claims and refunds it built
//!   from its own leaf of the tree (signed again at a higher fee: the mempool replaces any
//!   conflicting transaction that pays more, [POL-6], no signalling). A joint abort needs the
//!   maker's signature too: it is sent again, never signed again.
//! - **When.** Each has a deadline, the relevant timeout on the Lataris clock (median time past): a
//!   claim, the refund time of the lock it claims; a refund at `T`, `T + R`; the taker's lock,
//!   `lock_by`; the maker's lock, `T2 − R` (the taker needs it confirmed with `R` left). Unconfirmed
//!   after [`REBROADCAST_AFTER_BLOCKS`] blocks it is sent again (to more peers on the light
//!   client); once half the margin left at its last send has passed, it is replaced at a higher
//!   fee; the next replacement comes at half of what is left then, and so on, at least
//!   [`BLOCKS_PER_REPLACEMENT`] blocks apart (past the deadline, every such interval). One the node
//!   does not hold (refused, or dropped) is replaced at once.
//! - **How much.** Each replacement pays twice the fee before, at least the current rate and what
//!   [POL-6] asks (the evicted fee plus 1 unit/vB), and never more than the wallet's fee cap
//!   ([`FeeLimits::default`]: 100 units/vB, 0.01 LTR) or [`MAX_FEE_SHARE_BPS`] of the amount it
//!   moves. The fee comes out of the swap's own output. A lock's child is the one payment from the
//!   wallet's other coins (the lock's change): at most [`LOCK_CHILD_SHARE_BPS`] of the amount and
//!   the wallet's fee cap, one per lock, and only while the wallet is unlocked; it is in the swap's
//!   record ([`LtrBump::from_wallet`]) and shown with the swap.
//! - **Locked.** Claims and refunds are signed with the swap's own key, which the engine keeps for
//!   open swaps while the wallet is locked, so they are bumped then too.
//!
//! Every action is logged in the swap's record ([`LtrFees::bumps`]); every version sent is kept
//! ([`LtrWatch::earlier`]), since an earlier one may still be mined.

use ltr_crypto::mldsa::SecretKey;
use ltr_wallet::FeeLimits;

use crate::error::Result;
use crate::lataris::{LatarisChain, LeafSpendPlan, RawLtrTx, sign_tree};

/// Blocks a transaction may wait unconfirmed before it is sent again.
pub const REBROADCAST_AFTER_BLOCKS: u64 = 2;
/// The fewest blocks between two replacements (each gets a chance to be mined).
pub const BLOCKS_PER_REPLACEMENT: u64 = 3;
/// A claim's or refund's fee is at most this share of the amount it moves, in basis points
/// (10 %, as a Bitcoin funding and an Ethereum lock's gas).
pub const MAX_FEE_SHARE_BPS: u64 = 1_000;
/// A lock's child pays at most this share of the lock's amount from the wallet's other coins, in
/// basis points (1 %), and never more than the wallet's fee cap.
pub const LOCK_CHILD_SHARE_BPS: u64 = 100;
/// [POL-6] (b): a replacement pays at least the fees it evicts plus this many units per vbyte of
/// its own size (the relay floor).
pub const REPLACE_INCREMENT: u64 = 1;

/// Which Lataris transaction of a swap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LtrTxKind {
    /// This wallet's lock (it funded it).
    Lock,
    /// Its claim of the counterparty's lock.
    Claim,
    /// Its refund of its own lock.
    Refund,
}

/// What was done to speed a transaction up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BumpAction {
    /// Sent again, unchanged (to more peers where the transport reaches them).
    Rebroadcast,
    /// Signed again at a higher fee, replacing the version before.
    Replaced,
    /// A child spending the lock's change pays for both.
    Child,
    /// The fee reached the cap: not raised further.
    AtCap,
}

/// One fee action, in the swap's record and its details.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LtrBump {
    /// Wall-clock time.
    pub time: u64,
    /// The Lataris height then.
    pub height: u64,
    /// Which transaction.
    pub kind: LtrTxKind,
    /// What was done.
    pub action: BumpAction,
    /// The transaction sent: the replacement, the child, or the one sent again.
    pub txid: [u8; 32],
    /// The version a replacement replaced.
    #[serde(default)]
    pub replaces: Option<[u8; 32]>,
    /// The fee before (units; 0 when not known).
    pub fee_before: u64,
    /// The fee now (a child: the parent's and the child's together).
    pub fee: u64,
    /// Units paid from the wallet's other coins (a lock's child), else 0.
    #[serde(default)]
    pub from_wallet: u64,
}

/// A Lataris transaction of the swap followed until it confirms.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LtrWatch {
    /// Which transaction.
    pub kind: LtrTxKind,
    /// The version sent last.
    pub txid: [u8; 32],
    /// A leaf spend's plan, to sign it again (the preimage removed: it is derived again).
    #[serde(default)]
    pub plan: Option<LeafSpendPlan>,
    /// The fee the version sent last pays (units; a lock's: 0 until known).
    pub fee: u64,
    /// Its virtual size.
    pub vsize: u64,
    /// The amount it moves (the share cap is taken of it).
    pub amount: u64,
    /// The Lataris height when the version sent last was sent.
    pub sent_height: u64,
    /// The Lataris median time past then.
    pub sent_mtp: u64,
    /// The relevant timeout on the Lataris clock (see the module documentation).
    pub deadline: u64,
    /// The version sent last was sent again.
    #[serde(default)]
    pub rebroadcast: bool,
    /// Earlier versions (any may still be mined).
    #[serde(default)]
    pub earlier: Vec<[u8; 32]>,
    /// A lock's child.
    #[serde(default)]
    pub child: Option<RawLtrTx>,
    /// The fee reached the cap.
    #[serde(default)]
    pub capped: bool,
}

/// `bps` basis points of `amount`.
fn share(amount: u64, bps: u64) -> u64 {
    u64::try_from(u128::from(amount) * u128::from(bps) / 10_000).unwrap_or(u64::MAX)
}

/// What a watch asks for now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Due {
    /// Nothing yet.
    Wait,
    /// Send it again.
    Rebroadcast,
    /// Raise its fee (replace it, or a lock's child).
    Raise,
}

impl LtrWatch {
    /// The median time past at which the version sent last is raised: half the margin left at its
    /// send (at once when the deadline had passed).
    pub const fn raise_at(&self) -> u64 {
        self.sent_mtp
            .saturating_add(self.deadline.saturating_sub(self.sent_mtp) / 2)
    }

    /// What is due at the tip (`height`, `mtp`); `known`: the source holds it (mempool or chain).
    pub const fn due(&self, height: u64, mtp: u64, known: bool) -> Due {
        let waited = height.saturating_sub(self.sent_height);
        if waited < REBROADCAST_AFTER_BLOCKS {
            return Due::Wait;
        }
        if !known {
            // Refused or dropped: a leaf spend is replaced at once; a lock is sent again by the
            // step that follows it (a child of a transaction no node holds would not relay).
            return if self.capped || matches!(self.kind, LtrTxKind::Lock) {
                Due::Wait
            } else {
                Due::Raise
            };
        }
        if !self.rebroadcast {
            return Due::Rebroadcast;
        }
        if self.capped || waited < BLOCKS_PER_REPLACEMENT || mtp < self.raise_at() {
            return Due::Wait;
        }
        Due::Raise
    }

    /// The most a version may pay: the wallet's cap and [`MAX_FEE_SHARE_BPS`] of the amount.
    pub fn cap(&self, limits: &FeeLimits) -> u64 {
        limits
            .max_fee_rate
            .saturating_mul(self.vsize.max(1))
            .min(limits.max_fee.units())
            .min(share(self.amount, MAX_FEE_SHARE_BPS))
    }

    /// The fee of a replacement at `rate_now` (units/vB): twice the fee, at least the rate and
    /// [POL-6]'s minimum, within [`Self::cap`]; `None` when the cap leaves no room for one.
    pub fn raised_fee(&self, rate_now: u64, limits: &FeeLimits) -> Option<u64> {
        let vsize = self.vsize.max(1);
        // [POL-6]: at least everything it evicts plus the relay floor on its own size (and so a
        // higher rate, the size being the same).
        let least = self
            .fee
            .saturating_add(vsize.saturating_mul(REPLACE_INCREMENT));
        let fee = self
            .fee
            .saturating_mul(2)
            .max(rate_now.saturating_mul(vsize))
            .max(least)
            .min(self.cap(limits));
        (fee >= least).then_some(fee)
    }

    /// The package rate a lock's child aims at: twice the lock's own, at least `rate_now`.
    pub fn child_rate(&self, rate_now: u64) -> u64 {
        self.fee
            .div_ceil(self.vsize.max(1))
            .saturating_mul(2)
            .max(rate_now)
            .max(1)
    }

    /// The most a lock's child may pay from the wallet's other coins.
    pub fn child_budget(&self, limits: &FeeLimits) -> u64 {
        share(self.amount, LOCK_CHILD_SHARE_BPS).min(limits.max_fee.units())
    }
}

/// The fee state of a swap's Lataris transactions: what is followed, and every action taken.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LtrFees {
    /// One per kind at most.
    #[serde(default)]
    pub watches: Vec<LtrWatch>,
    /// Every action, oldest first.
    #[serde(default)]
    pub bumps: Vec<LtrBump>,
}

/// A lock's child, as the wallet built it (signed, not sent).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockChild {
    /// The child.
    pub tx: RawLtrTx,
    /// Its fee, paid from the wallet's other coins.
    pub fee: u64,
    /// The lock's own fee.
    pub parent_fee: u64,
}

/// What the engine gives a step.
pub struct Ctx<'a> {
    /// The Lataris wallet and node.
    pub ltr: &'a dyn LatarisChain,
    /// The Lataris tip: height and median time past.
    pub height: u64,
    /// Its median time past.
    pub mtp: u64,
    /// Wall-clock time.
    pub now: u64,
    /// The swap's own Lataris key, when held.
    pub key: Option<SecretKey>,
    /// `x`, for a claim.
    pub preimage: Option<[u8; 32]>,
    /// The wallet is locked: its own coins cannot pay a child.
    pub wallet_locked: bool,
}

/// What a step did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing.
    Nothing,
    /// Sent again.
    Rebroadcast,
    /// A replacement to store, then send.
    Replaced(RawLtrTx),
    /// A lock's child to store, then send.
    Child(RawLtrTx),
    /// Not raised further, and why (shown on the swap).
    Stuck(String),
}

impl LtrFees {
    /// The watch of `kind`.
    pub fn watch(&self, kind: LtrTxKind) -> Option<&LtrWatch> {
        self.watches.iter().find(|w| w.kind == kind)
    }

    /// Follow `raw`, just built and about to be stored and sent (a watch of the same kind is
    /// replaced). `plan`: a leaf spend's, its preimage is dropped.
    #[allow(clippy::too_many_arguments)]
    pub fn follow(
        &mut self,
        kind: LtrTxKind,
        raw: &RawLtrTx,
        plan: Option<&LeafSpendPlan>,
        vsize: u64,
        amount: u64,
        (height, mtp): (u64, u64),
        deadline: u64,
    ) {
        // Versions of a transaction of the same kind sent before stay ours.
        let mut earlier = Vec::new();
        if let Some(i) = self.watches.iter().position(|w| w.kind == kind) {
            let old = self.watches.swap_remove(i);
            earlier = old.earlier;
            earlier.push(old.txid);
        }
        let plan = plan.map(|p| LeafSpendPlan {
            preimage: None,
            ..p.clone()
        });
        self.watches.push(LtrWatch {
            kind,
            txid: raw.txid,
            fee: plan.as_ref().map_or(0, |p| p.fee),
            plan,
            vsize,
            amount,
            sent_height: height,
            sent_mtp: mtp,
            deadline,
            rebroadcast: false,
            earlier,
            child: None,
            capped: false,
        });
    }

    /// Whether `txid` is any version of any transaction this wallet sent and follows.
    pub fn is_ours(&self, txid: &[u8; 32]) -> bool {
        self.watches
            .iter()
            .any(|w| w.txid == *txid || w.earlier.contains(txid))
    }

    /// The most confirmations of any version of `kind` (`None`: no source knows one).
    pub fn confirmations(&self, kind: LtrTxKind, ltr: &dyn LatarisChain) -> Result<Option<u32>> {
        let Some(w) = self.watch(kind) else {
            return Ok(None);
        };
        let mut most = None;
        for t in w.earlier.iter().chain(std::iter::once(&w.txid)) {
            most = most.max(ltr.confirmations(t)?);
        }
        Ok(most)
    }

    /// Advance the watch of `kind`, whose version sent last is `current` (the record's): send it
    /// again, replace it, or give a lock its child, as due. A replacement or child is returned to
    /// be stored before it is sent.
    #[allow(clippy::too_many_lines)] // one arm per action, in the order they come
    pub fn step(&mut self, kind: LtrTxKind, current: &RawLtrTx, ctx: &Ctx<'_>) -> Result<Outcome> {
        if self.confirmations(kind, ctx.ltr)?.is_some_and(|c| c >= 1) {
            return Ok(Outcome::Nothing);
        }
        let known = ctx.ltr.confirmations(&current.txid)?.is_some();
        let Some(w) = self.watches.iter_mut().find(|w| w.kind == kind) else {
            return Ok(Outcome::Nothing);
        };
        if w.txid != current.txid {
            return Ok(Outcome::Nothing);
        }
        let log = |action, txid, replaces, fee_before, fee, from_wallet| LtrBump {
            time: ctx.now,
            height: ctx.height,
            kind,
            action,
            txid,
            replaces,
            fee_before,
            fee,
            from_wallet,
        };
        match w.due(ctx.height, ctx.mtp, known) {
            Due::Wait => Ok(Outcome::Nothing),
            Due::Rebroadcast => {
                w.rebroadcast = true;
                let (txid, fee) = (w.txid, w.fee);
                self.bumps
                    .push(log(BumpAction::Rebroadcast, txid, None, fee, fee, 0));
                ctx.ltr.rebroadcast(current)?;
                Ok(Outcome::Rebroadcast)
            }
            Due::Raise if w.kind == LtrTxKind::Lock => {
                if w.child.is_some() {
                    return Ok(Outcome::Nothing);
                }
                if ctx.wallet_locked {
                    return Ok(Outcome::Stuck(
                        "the lock waits for a block: unlock the wallet so a fee-paying payment \
                         from its change can speed it up"
                            .into(),
                    ));
                }
                let rate = w.child_rate(ctx.ltr.fee_rate_now());
                let budget = w.child_budget(&FeeLimits::default());
                let Some(c) = ctx.ltr.lock_child(current, rate, budget)? else {
                    w.capped = true;
                    return Ok(Outcome::Stuck(
                        "the lock waits for a block and pays no change a fee-paying payment \
                         could spend"
                            .into(),
                    ));
                };
                w.child = Some(c.tx.clone());
                w.fee = c.parent_fee;
                let total = c.parent_fee.saturating_add(c.fee);
                self.bumps.push(log(
                    BumpAction::Child,
                    c.tx.txid,
                    None,
                    c.parent_fee,
                    total,
                    c.fee,
                ));
                Ok(Outcome::Child(c.tx))
            }
            Due::Raise => {
                let limits = FeeLimits::default();
                let Some(fee) = w.raised_fee(ctx.ltr.fee_rate_now(), &limits) else {
                    w.capped = true;
                    let (txid, fee) = (w.txid, w.fee);
                    self.bumps
                        .push(log(BumpAction::AtCap, txid, None, fee, fee, 0));
                    return Ok(Outcome::Stuck(format!(
                        "{kind:?}: the fee is at the cap ({fee} units): not raised further"
                    )));
                };
                let (Some(key), Some(plan)) = (&ctx.key, &w.plan) else {
                    return Ok(Outcome::Stuck(
                        "the swap's key is not in memory: unlock the wallet to raise the fee"
                            .into(),
                    ));
                };
                let mut plan = plan.clone();
                plan.fee = fee;
                if plan.leaf.first() == Some(&super::LEAF_V1) {
                    let Some(x) = ctx.preimage else {
                        return Ok(Outcome::Stuck(
                            "x is not in memory: unlock the wallet to raise the claim's fee".into(),
                        ));
                    };
                    plan.preimage = Some(x);
                }
                let prepared = ctx.ltr.prepare_leaf_spend(&plan)?;
                let sig = sign_tree(key, &prepared.message)?;
                let raw = ctx.ltr.finish_leaf_spend(&prepared, &[Some(sig)])?;
                let (old, before) = (w.txid, w.fee);
                w.earlier.push(old);
                w.txid = raw.txid;
                w.fee = fee;
                w.sent_height = ctx.height;
                w.sent_mtp = ctx.mtp;
                w.rebroadcast = false;
                self.bumps.push(log(
                    BumpAction::Replaced,
                    raw.txid,
                    Some(old),
                    before,
                    fee,
                    0,
                ));
                Ok(Outcome::Replaced(raw))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use ltr_primitives::Amount;

    use super::*;

    fn watch(kind: LtrTxKind, fee: u64, amount: u64) -> LtrWatch {
        LtrWatch {
            kind,
            txid: [1; 32],
            plan: None,
            fee,
            vsize: 1_600,
            amount,
            sent_height: 100,
            sent_mtp: 10_000,
            deadline: 10_000 + 3_600,
            rebroadcast: false,
            earlier: Vec::new(),
            child: None,
            capped: false,
        }
    }

    #[test]
    fn nothing_is_due_before_two_blocks() {
        let w = watch(LtrTxKind::Claim, 1_600, 1_000_000_000);
        assert_eq!(w.due(101, 10_030, true), Due::Wait);
    }

    #[test]
    fn it_is_sent_again_first_then_raised_at_half_the_margin() {
        let mut w = watch(LtrTxKind::Claim, 1_600, 1_000_000_000);
        assert_eq!(w.due(102, 10_060, true), Due::Rebroadcast);
        w.rebroadcast = true;
        assert_eq!(w.raise_at(), 10_000 + 1_800);
        assert_eq!(
            w.due(110, 11_799, true),
            Due::Wait,
            "before half the margin"
        );
        assert_eq!(w.due(110, 11_800, true), Due::Raise, "at half the margin");
    }

    #[test]
    fn each_replacement_comes_sooner_and_past_the_deadline_every_few_blocks() {
        let mut w = watch(LtrTxKind::Refund, 1_600, 1_000_000_000);
        w.rebroadcast = true;
        // Replaced at half: the next one at half of what is left.
        w.sent_mtp = 11_800;
        w.sent_height = 160;
        assert_eq!(w.raise_at(), 11_800 + 900);
        // Past the deadline: due as soon as it had its blocks.
        w.sent_mtp = 13_700;
        w.sent_height = 200;
        assert_eq!(w.raise_at(), 13_700);
        assert_eq!(w.due(202, 13_800, true), Due::Wait, "two blocks only");
        assert_eq!(w.due(203, 13_830, true), Due::Raise);
    }

    #[test]
    fn a_spend_the_node_does_not_hold_is_raised_at_once_a_lock_is_not() {
        let w = watch(LtrTxKind::Claim, 1_600, 1_000_000_000);
        assert_eq!(w.due(102, 10_060, false), Due::Raise);
        let l = watch(LtrTxKind::Lock, 0, 1_000_000_000);
        assert_eq!(
            l.due(102, 10_060, false),
            Due::Wait,
            "its sender sends it again"
        );
    }

    #[test]
    fn a_capped_watch_is_only_sent_again() {
        let mut w = watch(LtrTxKind::Claim, 1_600, 1_000_000_000);
        w.capped = true;
        assert_eq!(w.due(102, 20_000, true), Due::Rebroadcast);
        w.rebroadcast = true;
        assert_eq!(w.due(150, 20_000, true), Due::Wait);
        assert_eq!(w.due(150, 20_000, false), Due::Wait);
    }

    #[test]
    fn a_replacement_doubles_the_fee_and_meets_the_rate_and_pol_6() {
        let limits = FeeLimits::default();
        let w = watch(LtrTxKind::Claim, 1_600, 1_000_000_000);
        assert_eq!(w.raised_fee(1, &limits), Some(3_200), "twice the fee");
        assert_eq!(w.raised_fee(5, &limits), Some(8_000), "the current rate");
        // A fee below the vsize (a sim's tiny one): [POL-6]'s fee + 1 unit/vB.
        let tiny = watch(LtrTxKind::Claim, 100, 1_000_000_000);
        assert_eq!(tiny.raised_fee(0, &limits), Some(1_700));
    }

    #[test]
    fn the_cap_is_the_wallet_s_and_a_share_of_the_amount() {
        let limits = FeeLimits::default();
        // 100 units/vB × 1,600 vB.
        let big = watch(LtrTxKind::Claim, 1_600, 1_000_000_000);
        assert_eq!(big.cap(&limits), 160_000);
        // 10 % of 600,000 units.
        let small = watch(LtrTxKind::Claim, 1_600, 600_000);
        assert_eq!(small.cap(&limits), 60_000);
        // The wallet's highest fee (0.01 LTR) on a huge transaction.
        let mut huge = watch(LtrTxKind::Claim, 1_600, 1_000_000_000_000);
        huge.vsize = 50_000;
        assert_eq!(huge.cap(&limits), 1_000_000);
        // Raised to the cap, never past it; then no room is left.
        let mut w = watch(LtrTxKind::Claim, 100_000, 1_000_000_000);
        assert_eq!(w.raised_fee(1, &limits), Some(160_000));
        w.fee = 160_000;
        assert_eq!(w.raised_fee(1, &limits), None);
        w.fee = 159_000;
        assert_eq!(
            w.raised_fee(1, &limits),
            None,
            "less than POL-6's step is left"
        );
        let tight = FeeLimits::new(2, Amount::from_units(1_000_000)).unwrap();
        assert_eq!(
            watch(LtrTxKind::Claim, 1_600, 1_000_000_000).raised_fee(9, &tight),
            Some(3_200)
        );
    }

    #[test]
    fn a_lock_s_child_aims_at_twice_its_rate_within_a_small_budget() {
        let limits = FeeLimits::default();
        let mut l = watch(LtrTxKind::Lock, 4_800, 1_000_000_000);
        l.vsize = 2_400;
        assert_eq!(l.child_rate(1), 4, "twice 2 units/vB");
        assert_eq!(l.child_rate(7), 7, "at least the current rate");
        assert_eq!(
            l.child_budget(&limits),
            1_000_000,
            "the wallet's highest fee"
        );
        let small = watch(LtrTxKind::Lock, 0, 10_000_000);
        assert_eq!(small.child_budget(&limits), 100_000, "1 % of the amount");
        assert_eq!(small.child_rate(0), 1, "never below the floor");
    }

    #[test]
    fn follow_keeps_one_watch_per_kind_and_every_version_counts_as_ours() {
        let mut f = LtrFees::default();
        let raw = |b: u8| RawLtrTx {
            txid: [b; 32],
            bytes: vec![b],
        };
        let plan = LeafSpendPlan {
            outpoint: crate::lataris::LtrOutPoint {
                txid: [9; 32],
                vout: 0,
            },
            value: 1_000,
            leaf: vec![1],
            path: Vec::new(),
            preimage: Some([7; 32]),
            lock_time: 0,
            dest: "d".into(),
            fee: 10,
        };
        f.follow(
            LtrTxKind::Claim,
            &raw(1),
            Some(&plan),
            100,
            1_000,
            (5, 50),
            99,
        );
        let w = f.watch(LtrTxKind::Claim).unwrap();
        assert_eq!(
            (w.txid, w.fee, w.vsize, w.sent_height, w.sent_mtp),
            ([1; 32], 10, 100, 5, 50)
        );
        assert_eq!(
            w.plan.as_ref().unwrap().preimage,
            None,
            "no secret in the record"
        );
        f.watches[0].earlier.push([3; 32]);
        f.follow(LtrTxKind::Refund, &raw(2), None, 100, 1_000, (6, 60), 99);
        assert_eq!(f.watches.len(), 2);
        assert!(f.is_ours(&[1; 32]) && f.is_ours(&[2; 32]) && f.is_ours(&[3; 32]));
        assert!(!f.is_ours(&[4; 32]));
        f.follow(LtrTxKind::Refund, &raw(4), None, 100, 1_000, (7, 70), 99);
        assert_eq!(f.watches.len(), 2, "one per kind");
        assert_eq!(f.watch(LtrTxKind::Refund).unwrap().txid, [4; 32]);
    }
}
