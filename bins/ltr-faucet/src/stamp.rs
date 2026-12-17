//! The proof-of-work stamp: what a claim costs instead of an account or an email address.
//!
//! The server hands out a **challenge**: 16 random bytes, an expiry time (Unix seconds, `u64`
//! little-endian), the difficulty in bits (one byte), and a 16-byte tag over those 25 bytes,
//! `SHA-256(secret ‖ body)` cut to 16 bytes, with a secret drawn at start. The tag lets the server
//! check a challenge it issued without remembering it, so asking for challenges costs it nothing.
//! The body has a fixed length, so the tag cannot be extended to a longer body.
//!
//! The client finds a `nonce` (`u64`) such that
//! `SHA-256(challenge ‖ address ‖ nonce as 8 bytes little-endian)` starts with at least `bits` zero
//! bits, where `challenge` is the 41 bytes above and `address` the ASCII bytes of the address in
//! lowercase. A challenge pays once: the first valid claim uses it up until it expires. A restart
//! draws a new secret, so challenges issued before it are refused (the web app asks again).
//!
//! A claim's stamp is checked first ([`Stamps::check`]: tag, expiry, difficulty, proof of work,
//! not yet used), and only then are the claim's limits looked at; the challenge is used up
//! ([`Stamps::use_up`]) only by a claim the limits allow, so a claim they refuse takes none of
//! the used-challenge slots. Those slots are capped per client network too (an IPv4 /24, an
//! IPv6 /48), so one network cannot take them all.
//!
//! The difficulty follows the load ([`bits_for_load`]): while the last hour's claims, or the
//! stamps checked in it (paid or refused, each counted once), use up the hourly budget, each
//! quarter of it used adds [`STEP_BITS`] to the configured base, up to a cap, and it falls back
//! as they age out of the hour. A challenge carries the difficulty it was issued with, under the
//! tag, so a client cannot lower it; one issued below the difficulty in force when the claim
//! arrives is refused ([`StampError::Raised`]), so challenges collected while the faucet was
//! quiet cannot be spent cheaply once it is busy.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, PoisonError};

use ltr_crypto::sha256;
use ltr_rpc::auth::constant_time_eq;

/// Random bytes in a challenge.
const RANDOM_LEN: usize = 16;
/// Random bytes, expiry and difficulty: the part the tag covers.
const BODY_LEN: usize = RANDOM_LEN + 8 + 1;
/// Bytes of the tag.
const TAG_LEN: usize = 16;
/// Bytes of a whole challenge.
pub const CHALLENGE_LEN: usize = BODY_LEN + TAG_LEN;
/// The easiest difficulty the faucet accepts as configuration.
pub const MIN_BITS: u8 = 8;
/// The hardest (beyond this a browser would take hours).
pub const MAX_BITS: u8 = 32;
/// Bits added to the difficulty for each quarter of the hourly budget the last hour's claims used.
pub const STEP_BITS: u8 = 2;
/// Used challenges remembered at most until they expire. Each one cost its sender a solved
/// stamp and passed the claim limits, so filling this is expensive; past it, claims are refused
/// until some expire. It also bounds the stamps counted as checked in the last hour.
const MAX_USED: usize = 1_000_000;
/// Used challenges one client network (an IPv4 /24, an IPv6 /48) holds at most until they
/// expire; past it, that network's claims are refused until some expire.
const MAX_USED_PER_NETWORK: usize = 10_000;
/// The window of the checked stamps the difficulty counts: one hour.
const CHECKED_WINDOW: u64 = 3_600;

/// Why a stamp is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StampError {
    /// Not hex, or not the length of a challenge.
    #[error("the challenge is malformed")]
    Malformed,
    /// The tag does not match: not issued by this faucet, or issued before its last restart.
    #[error(
        "the challenge was not issued by this faucet (or it restarted since): ask for a new one"
    )]
    Unknown,
    /// Past its expiry.
    #[error("the challenge has expired: ask for a new one")]
    Expired,
    /// The hash does not start with as many zero bits as the challenge asks for.
    #[error("the proof of work does not meet the difficulty")]
    TooEasy,
    /// The challenge asks for fewer bits than the faucet requires now: its difficulty rose
    /// since the challenge was issued.
    #[error("the faucet is busier now and asks for more work: ask for a new challenge")]
    Raised,
    /// Already used by an earlier claim.
    #[error("the challenge has already been used: ask for a new one")]
    Reused,
    /// Too many unexpired used challenges remembered, in all or from the client's network.
    #[error("the faucet is busy: try again in a few minutes")]
    Busy,
}

/// A stamp whose proof of work is verified and whose challenge was not used yet
/// ([`Stamps::check`]); [`Stamps::use_up`] uses the challenge up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Checked {
    rand: [u8; RANDOM_LEN],
    expires_at: u64,
}

/// The network a client's used challenges count against: its IPv4 /24 (also for IPv4-mapped
/// IPv6), or its IPv6 /48.
pub fn slot_network(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V4(v4) => IpAddr::V4(Ipv4Addr::from(u32::from(v4) & !0xff)),
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !(u128::MAX >> 48))),
    }
}

/// Used challenges (their random part), each with its expiry and network, and how many each
/// network holds.
#[derive(Default)]
struct Used {
    by_rand: HashMap<[u8; RANDOM_LEN], (u64, IpAddr)>,
    per_network: HashMap<IpAddr, usize>,
}

impl Used {
    /// Forget the challenges expired at `now`.
    fn forget_expired(&mut self, now: u64) {
        self.by_rand.retain(|_, (exp, _)| *exp >= now);
        self.per_network.clear();
        for (_, net) in self.by_rand.values() {
            *self.per_network.entry(*net).or_default() += 1;
        }
    }

    fn held_by(&self, net: &IpAddr) -> usize {
        self.per_network.get(net).copied().unwrap_or(0)
    }
}

/// The stamps checked in the last hour, each once (by its challenge's random part), oldest
/// first.
#[derive(Default)]
struct CheckedLog {
    seen: HashSet<[u8; RANDOM_LEN]>,
    order: VecDeque<(u64, [u8; RANDOM_LEN])>,
}

impl CheckedLog {
    fn forget_before(&mut self, now: u64) {
        while let Some((at, rand)) = self.order.front().copied() {
            if at.saturating_add(CHECKED_WINDOW) > now {
                break;
            }
            self.order.pop_front();
            self.seen.remove(&rand);
        }
    }
}

/// A challenge as the API returns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Challenge {
    /// The 41 bytes, hex.
    pub hex: String,
    /// Required leading zero bits.
    pub bits: u8,
    /// Unix seconds after which it is refused.
    pub expires_at: u64,
}

/// `SHA-256(challenge ‖ address ‖ nonce_le)`.
pub fn stamp_hash(challenge: &[u8], address: &str, nonce: u64) -> [u8; 32] {
    let mut msg = Vec::with_capacity(challenge.len() + address.len() + 8);
    msg.extend_from_slice(challenge);
    msg.extend_from_slice(address.as_bytes());
    msg.extend_from_slice(&nonce.to_le_bytes());
    *sha256(&msg).as_bytes()
}

/// The number of leading zero bits of `hash`.
pub fn leading_zero_bits(hash: &[u8; 32]) -> u32 {
    let mut n = 0;
    for b in hash {
        if *b == 0 {
            n += 8;
        } else {
            return n + b.leading_zeros();
        }
    }
    n
}

/// Find a nonce for `challenge` and `address` (tests and command-line clients; the web app does
/// the same in a Web Worker). Expect about `2^bits` hashes.
pub fn solve(challenge: &[u8], address: &str, bits: u8) -> u64 {
    (0..=u64::MAX)
        .find(|n| leading_zero_bits(&stamp_hash(challenge, address, *n)) >= u32::from(bits))
        .unwrap_or(u64::MAX)
}

/// The difficulty for a load: `base` while the last hour's claims (`used`) are under a quarter
/// of the hourly `budget`, [`STEP_BITS`] more for each further quarter, never above `max` (nor
/// below `base`).
pub fn bits_for_load(base: u8, max: u8, used: u64, budget: u64) -> u8 {
    let quarters = used
        .saturating_mul(4)
        .checked_div(budget)
        .unwrap_or(0)
        .min(4);
    let extra = u8::try_from(quarters)
        .unwrap_or(4)
        .saturating_mul(STEP_BITS);
    base.saturating_add(extra).min(max.max(base))
}

/// Issues and checks challenges.
pub struct Stamps {
    secret: [u8; 32],
    /// The configured difficulty, in force while the faucet is quiet.
    base: u8,
    /// The most the difficulty rises to.
    max: u8,
    /// The difficulty in force now: what new challenges ask for and the least a claim's
    /// challenge may ask for.
    bits: AtomicU8,
    ttl: u64,
    /// Used challenges.
    used: Mutex<Used>,
    max_used: usize,
    max_used_per_network: usize,
    /// The stamps checked in the last hour.
    checked: Mutex<CheckedLog>,
}

fn random<const N: usize>() -> Result<[u8; N], getrandom::Error> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b)?;
    Ok(b)
}

impl Stamps {
    /// Challenges of `bits` difficulty, valid for `ttl_secs`, under a fresh random secret.
    pub fn new(bits: u8, ttl_secs: u64) -> Result<Self, getrandom::Error> {
        Ok(Self::with_secret(random()?, bits, ttl_secs))
    }

    /// The same with a given secret (tests). The difficulty stays at `bits` until
    /// [`Stamps::with_max_bits`] lets it rise.
    pub fn with_secret(secret: [u8; 32], bits: u8, ttl_secs: u64) -> Self {
        let base = bits.clamp(MIN_BITS, MAX_BITS);
        Self {
            secret,
            base,
            max: base,
            bits: AtomicU8::new(base),
            ttl: ttl_secs.max(1),
            used: Mutex::new(Used::default()),
            max_used: MAX_USED,
            max_used_per_network: MAX_USED_PER_NETWORK,
            checked: Mutex::new(CheckedLog::default()),
        }
    }

    /// Remember at most `n` used challenges (tests).
    #[must_use]
    pub fn with_max_used(mut self, n: usize) -> Self {
        self.max_used = n.max(1);
        self
    }

    /// Let one client network ([`slot_network`]) hold at most `n` used challenges (tests).
    #[must_use]
    pub fn with_max_used_per_network(mut self, n: usize) -> Self {
        self.max_used_per_network = n.max(1);
        self
    }

    /// Let the difficulty rise up to `max` bits under load (at least the base, at most
    /// [`MAX_BITS`]).
    #[must_use]
    pub fn with_max_bits(mut self, max: u8) -> Self {
        self.max = max.clamp(self.base, MAX_BITS);
        self
    }

    /// The difficulty in force now, in bits.
    pub fn bits(&self) -> u8 {
        self.bits.load(Ordering::Relaxed)
    }

    /// The configured difficulty, in force while the faucet is quiet.
    pub fn base_bits(&self) -> u8 {
        self.base
    }

    /// The most the difficulty rises to.
    pub fn max_bits(&self) -> u8 {
        self.max
    }

    /// Stamps checked in the hour that ends at `now` ([`Stamps::check`]), each counted once
    /// however often it was offered.
    pub fn checked_last_hour(&self, now: u64) -> u64 {
        let mut log = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
        log.forget_before(now);
        log.seen.len() as u64
    }

    /// Set the difficulty for `used` units claimed in the last hour out of an hourly `budget`
    /// ([`bits_for_load`]); returns it.
    pub fn set_load(&self, used: u64, budget: u64) -> u8 {
        let bits = bits_for_load(self.base, self.max, used, budget);
        self.bits.store(bits, Ordering::Relaxed);
        bits
    }

    /// How long a challenge lasts (seconds).
    pub fn ttl(&self) -> u64 {
        self.ttl
    }

    fn tag(&self, body: &[u8]) -> [u8; TAG_LEN] {
        let mut msg = Vec::with_capacity(self.secret.len() + body.len());
        msg.extend_from_slice(&self.secret);
        msg.extend_from_slice(body);
        let h = sha256(&msg);
        let mut tag = [0u8; TAG_LEN];
        for (t, b) in tag.iter_mut().zip(h.as_bytes()) {
            *t = *b;
        }
        tag
    }

    /// A new challenge at `now` (Unix seconds).
    pub fn issue(&self, now: u64) -> Result<Challenge, getrandom::Error> {
        Ok(self.issue_with(random()?, now))
    }

    /// A challenge with the given random part (tests), at the difficulty in force now.
    pub fn issue_with(&self, rand: [u8; RANDOM_LEN], now: u64) -> Challenge {
        let bits = self.bits();
        let expires_at = now.saturating_add(self.ttl);
        let mut bytes = Vec::with_capacity(CHALLENGE_LEN);
        bytes.extend_from_slice(&rand);
        bytes.extend_from_slice(&expires_at.to_le_bytes());
        bytes.push(bits);
        let tag = self.tag(&bytes);
        bytes.extend_from_slice(&tag);
        Challenge {
            hex: hex::encode(bytes),
            bits,
            expires_at,
        }
    }

    /// Check a stamp for `address` (its lowercase form) at `now`, and use the challenge up,
    /// counted against the network `0.0.0.0/24` ([`Stamps::check`], then [`Stamps::use_up`]).
    pub fn verify(
        &self,
        challenge_hex: &str,
        address: &str,
        nonce: u64,
        now: u64,
    ) -> Result<(), StampError> {
        let checked = self.check(challenge_hex, address, nonce, now)?;
        self.use_up(&checked, IpAddr::V4(Ipv4Addr::UNSPECIFIED), now)
    }

    /// Check a stamp for `address` (its lowercase form) at `now`, without using the challenge
    /// up. The hash must meet the difficulty the challenge was issued with (bound by its tag),
    /// that difficulty must be at least the one in force now, and the challenge must not have
    /// been used. A stamp that passes counts as checked for the difficulty ([`bits_for_load`]),
    /// once however often it is offered.
    pub fn check(
        &self,
        challenge_hex: &str,
        address: &str,
        nonce: u64,
        now: u64,
    ) -> Result<Checked, StampError> {
        let bytes = hex::decode(challenge_hex).map_err(|_| StampError::Malformed)?;
        let (Some(body), Some(tag)) = (bytes.get(..BODY_LEN), bytes.get(BODY_LEN..)) else {
            return Err(StampError::Malformed);
        };
        if bytes.len() != CHALLENGE_LEN {
            return Err(StampError::Malformed);
        }
        if !constant_time_eq(&self.tag(body), tag) {
            return Err(StampError::Unknown);
        }
        let rand: [u8; RANDOM_LEN] = body
            .get(..RANDOM_LEN)
            .and_then(|s| s.try_into().ok())
            .ok_or(StampError::Malformed)?;
        let expiry: [u8; 8] = body
            .get(RANDOM_LEN..RANDOM_LEN + 8)
            .and_then(|s| s.try_into().ok())
            .ok_or(StampError::Malformed)?;
        let bits = *body.last().ok_or(StampError::Malformed)?;
        let expires_at = u64::from_le_bytes(expiry);
        if now > expires_at {
            return Err(StampError::Expired);
        }
        if bits < self.bits() {
            return Err(StampError::Raised);
        }
        if leading_zero_bits(&stamp_hash(&bytes, address, nonce)) < u32::from(bits) {
            return Err(StampError::TooEasy);
        }
        if self
            .used
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .by_rand
            .contains_key(&rand)
        {
            return Err(StampError::Reused);
        }
        let mut log = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
        log.forget_before(now);
        if log.seen.len() < self.max_used && log.seen.insert(rand) {
            log.order.push_back((now, rand));
        }
        Ok(Checked { rand, expires_at })
    }

    /// Use up a checked stamp's challenge for a claim from `ip` at `now`: refused if another
    /// claim used it meanwhile ([`StampError::Reused`]), or if the used challenges in all or of
    /// `ip`'s network ([`slot_network`]) are at their cap ([`StampError::Busy`]).
    pub fn use_up(&self, checked: &Checked, ip: IpAddr, now: u64) -> Result<(), StampError> {
        let net = slot_network(ip);
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        if used.by_rand.contains_key(&checked.rand) {
            return Err(StampError::Reused);
        }
        if used.by_rand.len() >= self.max_used || used.held_by(&net) >= self.max_used_per_network {
            used.forget_expired(now);
            if used.by_rand.len() >= self.max_used
                || used.held_by(&net) >= self.max_used_per_network
            {
                return Err(StampError::Busy);
            }
        }
        used.by_rand.insert(checked.rand, (checked.expires_at, net));
        *used.per_network.entry(net).or_default() += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

    use super::*;

    const ADDR: &str = "tlt1example";
    const NOW: u64 = 1_800_000_000;

    fn stamps() -> Stamps {
        Stamps::with_secret([7; 32], 10, 600)
    }

    #[test]
    fn the_stamp_matches_the_web_apps_vector() {
        // The same vector as apps/faucet-web/src/pow.test.ts: the first nonce from 0 that meets
        // the difficulty, for a fixed challenge and a devnet address.
        let challenge: Vec<u8> = (0..41).collect();
        let addr = "tlt1p35whm2hymh3z099rjy864adhrz3hafujtzydnucednl9p4pnaldsshnjmu";
        assert_eq!(solve(&challenge, addr, 12), 2378);
        assert_eq!(
            hex::encode(stamp_hash(&challenge, addr, 2378)),
            "00038ae2fbf836ae86cca89e53728cbd837f858a8899135617c7912ef8a36b2c"
        );
        assert_eq!(solve(&challenge, addr, 16), 29_784);
    }

    #[test]
    fn leading_zero_bits_counts_across_bytes() {
        let mut h = [0xffu8; 32];
        assert_eq!(leading_zero_bits(&h), 0);
        h[0] = 0;
        h[1] = 0x10;
        assert_eq!(leading_zero_bits(&h), 11);
        assert_eq!(leading_zero_bits(&[0; 32]), 256);
    }

    #[test]
    fn a_solved_stamp_is_accepted_once() {
        let s = stamps();
        let c = s.issue_with([1; 16], NOW);
        assert_eq!(c.expires_at, NOW + 600);
        let bytes = hex::decode(&c.hex).unwrap();
        assert_eq!(bytes.len(), CHALLENGE_LEN);
        let nonce = solve(&bytes, ADDR, c.bits);
        assert!(leading_zero_bits(&stamp_hash(&bytes, ADDR, nonce)) >= 10);
        assert_eq!(s.verify(&c.hex, ADDR, nonce, NOW + 1), Ok(()));
        assert_eq!(
            s.verify(&c.hex, ADDR, nonce, NOW + 2),
            Err(StampError::Reused),
            "single use"
        );
    }

    #[test]
    fn a_stamp_below_the_difficulty_is_refused() {
        let s = stamps();
        let c = s.issue_with([2; 16], NOW);
        let bytes = hex::decode(&c.hex).unwrap();
        // A nonce whose hash has fewer than 10 leading zero bits.
        let weak = (0..u64::MAX)
            .find(|n| leading_zero_bits(&stamp_hash(&bytes, ADDR, *n)) < 10)
            .unwrap();
        assert_eq!(s.verify(&c.hex, ADDR, weak, NOW), Err(StampError::TooEasy));
        // The stamp is bound to the address: a nonce for one address fails for another.
        let nonce = solve(&bytes, ADDR, 10);
        let other = (0..u64::MAX)
            .map(|i| format!("tlt1other{i}"))
            .find(|a| leading_zero_bits(&stamp_hash(&bytes, a, nonce)) < 10)
            .unwrap();
        assert_eq!(
            s.verify(&c.hex, &other, nonce, NOW),
            Err(StampError::TooEasy)
        );
        // A refused stamp does not use the challenge up.
        assert_eq!(s.verify(&c.hex, ADDR, nonce, NOW), Ok(()));
    }

    #[test]
    fn a_challenge_from_an_easier_faucet_is_refused() {
        // Issued at 8 bits under the same secret (as if the faucet's difficulty was raised since):
        // solving 8 bits is not enough for a faucet that now wants 10.
        let easy = Stamps::with_secret([7; 32], 8, 600);
        let c = easy.issue_with([3; 16], NOW);
        let bytes = hex::decode(&c.hex).unwrap();
        let nonce = (0..u64::MAX)
            .find(|n| {
                let z = leading_zero_bits(&stamp_hash(&bytes, ADDR, *n));
                (8..10).contains(&z)
            })
            .unwrap();
        assert_eq!(easy.verify(&c.hex, ADDR, nonce, NOW), Ok(()));
        assert_eq!(
            stamps().verify(&c.hex, ADDR, nonce, NOW),
            Err(StampError::Raised)
        );
    }

    #[test]
    fn the_difficulty_rises_two_bits_per_quarter_of_the_budget_up_to_the_cap() {
        let at = |used| bits_for_load(22, 28, used, 100);
        assert_eq!(at(0), 22);
        assert_eq!(at(24), 22, "under a quarter: the base");
        assert_eq!(at(25), 24);
        assert_eq!(at(49), 24);
        assert_eq!(at(50), 26);
        assert_eq!(at(74), 26);
        assert_eq!(at(75), 28);
        assert_eq!(at(100), 28, "the cap");
        assert_eq!(at(1_000), 28);
        assert_eq!(
            bits_for_load(22, 32, 100, 100),
            30,
            "a whole budget: four steps"
        );
        assert_eq!(
            bits_for_load(22, 32, 10_000, 100),
            30,
            "never more than four"
        );
        assert_eq!(bits_for_load(22, 28, 50, 0), 22, "no budget: the base");
        assert_eq!(bits_for_load(22, 20, 100, 100), 22, "a cap below the base");
        assert_eq!(bits_for_load(31, 32, 100, 100), 32);
    }

    #[test]
    fn a_challenge_issued_before_a_rise_is_refused_and_the_difficulty_falls_back() {
        let s = Stamps::with_secret([7; 32], 8, 600).with_max_bits(14);
        assert_eq!((s.base_bits(), s.max_bits(), s.bits()), (8, 14, 8));
        let before = s.issue_with([20; 16], NOW);
        assert_eq!(before.bits, 8);
        let b = hex::decode(&before.hex).unwrap();
        let cheap = solve(&b, ADDR, 8);
        // A quarter of the budget is used: 2 bits more.
        assert_eq!(s.set_load(25, 100), 10);
        assert_eq!(
            s.verify(&before.hex, ADDR, cheap, NOW),
            Err(StampError::Raised),
            "solved at the old difficulty"
        );
        // The same challenge with its byte of difficulty raised no longer carries its tag.
        let mut lifted = b.clone();
        lifted[BODY_LEN - 1] = 10;
        assert_eq!(
            s.verify(&hex::encode(&lifted), ADDR, cheap, NOW),
            Err(StampError::Unknown)
        );
        // A challenge issued now asks for 10 bits, and a stamp that meets them is accepted.
        let after = s.issue_with([21; 16], NOW);
        assert_eq!(after.bits, 10);
        let a = hex::decode(&after.hex).unwrap();
        let weak = (0..u64::MAX)
            .find(|n| {
                let z = leading_zero_bits(&stamp_hash(&a, ADDR, *n));
                (8..10).contains(&z)
            })
            .unwrap();
        assert_eq!(
            s.verify(&after.hex, ADDR, weak, NOW),
            Err(StampError::TooEasy)
        );
        let nonce = solve(&a, ADDR, 10);
        assert_eq!(s.verify(&after.hex, ADDR, nonce, NOW), Ok(()));
        // Up to the cap, then back to the base as the hour's claims age out; a challenge issued
        // while the faucet was busier is still good (it asked for more work).
        assert_eq!(s.set_load(100, 100), 14);
        let busy = s.issue_with([22; 16], NOW);
        assert_eq!(s.set_load(0, 100), 8);
        let n = solve(&hex::decode(&busy.hex).unwrap(), ADDR, busy.bits);
        assert_eq!(s.verify(&busy.hex, ADDR, n, NOW), Ok(()));
        assert_eq!(s.issue_with([23; 16], NOW).bits, 8);
        // Without with_max_bits the difficulty never moves.
        let fixed = stamps();
        assert_eq!(fixed.set_load(100, 100), 10);
    }

    #[test]
    fn expired_forged_and_malformed_challenges_are_refused() {
        let s = stamps();
        let c = s.issue_with([4; 16], NOW);
        let bytes = hex::decode(&c.hex).unwrap();
        let nonce = solve(&bytes, ADDR, c.bits);
        assert_eq!(
            s.verify(&c.hex, ADDR, nonce, NOW + 601),
            Err(StampError::Expired)
        );
        // At the expiry second it still counts.
        assert_eq!(s.verify(&c.hex, ADDR, nonce, NOW + 600), Ok(()));

        // Another secret (a restart) does not know it.
        let restarted = Stamps::with_secret([8; 32], 10, 600);
        let c2 = s.issue_with([5; 16], NOW);
        let b2 = hex::decode(&c2.hex).unwrap();
        let n2 = solve(&b2, ADDR, c2.bits);
        assert_eq!(
            restarted.verify(&c2.hex, ADDR, n2, NOW),
            Err(StampError::Unknown)
        );
        // A later expiry or an easier difficulty written into it breaks the tag.
        let mut forged = b2.clone();
        forged[RANDOM_LEN] ^= 1;
        assert_eq!(
            s.verify(&hex::encode(&forged), ADDR, n2, NOW),
            Err(StampError::Unknown)
        );
        let mut easier = b2;
        easier[BODY_LEN - 1] = 0;
        assert_eq!(
            s.verify(&hex::encode(&easier), ADDR, 0, NOW),
            Err(StampError::Unknown)
        );
        assert_eq!(s.verify("zz", ADDR, 0, NOW), Err(StampError::Malformed));
        assert_eq!(s.verify("00", ADDR, 0, NOW), Err(StampError::Malformed));
        assert_eq!(
            s.verify(&format!("{}00", c.hex), ADDR, 0, NOW),
            Err(StampError::Malformed)
        );
    }

    #[test]
    fn checked_stamps_count_once_for_an_hour_and_use_up_per_network() {
        let s = stamps().with_max_used_per_network(1);
        let solved = |rand: u8| {
            let issued = s.issue_with([rand; 16], NOW);
            let bytes = hex::decode(&issued.hex).unwrap();
            (issued.hex, solve(&bytes, ADDR, issued.bits))
        };
        let a = solved(30);
        let b = solved(31);
        let ca = s.check(&a.0, ADDR, a.1, NOW).unwrap();
        assert_eq!(s.check(&a.0, ADDR, a.1, NOW + 1), Ok(ca), "not used up yet");
        let cb = s.check(&b.0, ADDR, b.1, NOW + 2).unwrap();
        assert_eq!(s.checked_last_hour(NOW + 2), 2, "each stamp once");
        assert_eq!(s.checked_last_hour(NOW + 3_600), 1, "the first aged out");
        assert_eq!(s.checked_last_hour(NOW + 3_602), 0);
        // One slot per /24 here: a second address of the same /24 is busy, another /24 is not.
        let ip = |a: &str| a.parse::<IpAddr>().unwrap();
        assert_eq!(s.use_up(&ca, ip("10.0.0.1"), NOW), Ok(()));
        assert_eq!(s.use_up(&ca, ip("10.9.0.1"), NOW), Err(StampError::Reused));
        assert_eq!(s.use_up(&cb, ip("10.0.0.2"), NOW), Err(StampError::Busy));
        assert_eq!(s.use_up(&cb, ip("10.0.1.2"), NOW), Ok(()));
        assert_eq!(s.check(&a.0, ADDR, a.1, NOW), Err(StampError::Reused));
        assert_eq!(slot_network(ip("2001:db8:1:2::3")), ip("2001:db8:1::"));
    }

    #[test]
    fn the_used_set_is_bounded_and_forgets_expired_challenges() {
        let stamps = stamps().with_max_used(2);
        let solved = |rand: u8, now: u64| {
            let issued = stamps.issue_with([rand; 16], now);
            let bytes = hex::decode(&issued.hex).unwrap();
            (issued.hex, solve(&bytes, ADDR, issued.bits))
        };
        let first = solved(10, NOW);
        let second = solved(11, NOW);
        let third = solved(12, NOW);
        let later = solved(13, NOW + 700);
        assert_eq!(stamps.verify(&first.0, ADDR, first.1, NOW), Ok(()));
        assert_eq!(stamps.verify(&second.0, ADDR, second.1, NOW), Ok(()));
        assert_eq!(
            stamps.verify(&third.0, ADDR, third.1, NOW),
            Err(StampError::Busy),
            "full of unexpired challenges"
        );
        // Once the first two have expired they are forgotten (they could not be used again
        // anyway).
        assert_eq!(stamps.verify(&later.0, ADDR, later.1, NOW + 700), Ok(()));
    }
}
