//! A Lataris fee rate for the light client, which sees no mempool to estimate from: the wallet
//! service's (`ltr-explorer`'s `GET /api/wallet/v1/fees`, docs/EXPLORER.md), bounded and kept for
//! a short while. A swap's claims and refunds have deadlines (docs/ANDROID.md, "Swaps and fee
//! rates"): at the relay floor they could not outbid congestion.
//!
//! - **Bounds.** Every rate is at least the relay floor ([`POLICY_MIN_FEE_RATE`], or the service's
//!   own floor when higher) and at most [`FeePolicy::ceiling`]: by default the wallet's own cap
//!   (`ltr_wallet::DEFAULT_MAX_FEE_RATE`, 100 units/vB, docs/ECONOMICS.md), at which a claim of a
//!   swap's tree leaf (about 1,600 vB) costs at most about 0.0016 LTR. No service can make the
//!   wallet pay more.
//! - **Several services.** Each answer is bounded first; then the highest rate of those that
//!   answered is used, since a rate too low is what puts a swap's deadline at risk, and a rate
//!   too high is held to the ceiling.
//! - **Kept** for [`FeePolicy::fresh_for`] (a minute; the service keeps its own for 30 s).
//! - **No answer** (none reachable, a garbled answer, or none named): `floor × multiplier`
//!   (10 units/vB by default), with a warning; the services are asked again after
//!   [`FeePolicy::retry_after`], not on every call.
//! - **Never waited for** (review F, L2): the services are asked in the background, one refresh
//!   at a time, each given at most [`FeePolicy::timeout`] (5 s); a caller gets the answer held, or
//!   the fallback, at once.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::node::POLICY_MIN_FEE_RATE;

/// What reads a URL: its body, or why not. HTTPS only (the app gives `ltr-swap`'s client).
pub type Fetch = Arc<dyn Fn(&str) -> Result<Vec<u8>, String> + Send + Sync>;

/// The default [`FeePolicy::multiplier`].
pub const DEFAULT_MULTIPLIER: u64 = 10;
/// The default [`FeePolicy::fresh_for`].
pub const DEFAULT_FRESH_FOR: Duration = Duration::from_secs(60);
/// The default [`FeePolicy::retry_after`].
pub const DEFAULT_RETRY_AFTER: Duration = Duration::from_secs(20);
/// The default [`FeePolicy::timeout`].
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

/// The bounds and timings of a [`FeeOracle`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeePolicy {
    /// No rate below this (units/vB).
    pub floor: u64,
    /// No rate above this (units/vB), whatever a service says.
    pub ceiling: u64,
    /// With no service answering, the rate is `floor × multiplier`.
    pub multiplier: u64,
    /// How long a service's answer is used.
    pub fresh_for: Duration,
    /// How long the fallback is used before the services are asked again.
    pub retry_after: Duration,
    /// How long the services are given to answer, together; a later answer is not used.
    pub timeout: Duration,
}

impl Default for FeePolicy {
    fn default() -> Self {
        Self {
            floor: POLICY_MIN_FEE_RATE,
            ceiling: ltr_wallet::DEFAULT_MAX_FEE_RATE,
            multiplier: DEFAULT_MULTIPLIER,
            fresh_for: DEFAULT_FRESH_FOR,
            retry_after: DEFAULT_RETRY_AFTER,
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

impl FeePolicy {
    /// `rate` within the floor and the ceiling.
    fn bound(&self, rate: u64) -> u64 {
        rate.max(self.floor).min(self.ceiling.max(self.floor))
    }

    /// The rate while no service answers: `floor × multiplier`, under the ceiling.
    pub fn fallback(&self) -> u64 {
        self.bound(self.floor.saturating_mul(self.multiplier))
    }
}

/// A `GET /fees` answer (units/vB).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServiceFees {
    /// The node had confirmation history to estimate from; otherwise the rates are its
    /// mempool's (the floor while it is empty).
    pub estimated: bool,
    /// The node's least relay fee rate.
    pub floor: u64,
    /// About 2 blocks.
    pub fast: u64,
    /// About 6 blocks.
    pub normal: u64,
    /// About 24 blocks.
    pub slow: u64,
}

impl ServiceFees {
    /// Read an answer: `{estimated, floor, fast, normal, slow}`.
    pub fn parse(body: &[u8]) -> Result<Self, String> {
        let v: Value = serde_json::from_slice(body).map_err(|e| format!("not JSON: {e}"))?;
        let rate = |k: &str| {
            v.get(k)
                .and_then(Value::as_u64)
                .ok_or_else(|| format!("{k} must be a whole number"))
        };
        Ok(Self {
            estimated: v
                .get("estimated")
                .and_then(Value::as_bool)
                .ok_or("estimated must be true or false")?,
            floor: rate("floor")?,
            fast: rate("fast")?,
            normal: rate("normal")?,
            slow: rate("slow")?,
        })
    }

    /// The rate for confirmation within `target` blocks (the wallet's targets are 1, 2, 6 and
    /// 144), as the browser wallet reads the same answer.
    pub fn for_target(&self, target: u32) -> u64 {
        match target {
            0..=2 => self.fast,
            3..=6 => self.normal,
            _ => self.slow,
        }
    }

    /// Within `policy`'s bounds, each rate at least the answer's own floor.
    fn bounded(self, policy: &FeePolicy) -> Self {
        let floor = policy.bound(self.floor);
        let b = |r: u64| policy.bound(r.max(floor));
        Self {
            estimated: self.estimated,
            floor,
            fast: b(self.fast),
            normal: b(self.normal),
            slow: b(self.slow),
        }
    }

    /// The higher of each rate of `self` and `o`.
    fn max(self, o: Self) -> Self {
        Self {
            estimated: self.estimated || o.estimated,
            floor: self.floor.max(o.floor),
            fast: self.fast.max(o.fast),
            normal: self.normal.max(o.normal),
            slow: self.slow.max(o.slow),
        }
    }
}

/// The light client's fee rate: the wallet services' answer, within the policy's bounds, kept
/// for [`FeePolicy::fresh_for`]; `floor × multiplier` while none answers. The services are asked
/// in the background, never under the lock callers take (review F, L2): one refresh at a time,
/// each service in parallel, for at most [`FeePolicy::timeout`]. A caller never waits for a
/// service: it gets the answer held, even one just expired, or the fallback. A clone shares the
/// answer.
#[derive(Clone)]
pub struct FeeOracle {
    inner: Arc<Inner>,
}

struct Inner {
    urls: Vec<String>,
    fetch: Fetch,
    policy: FeePolicy,
    state: Mutex<State>,
    /// Signalled when a refresh ends.
    idle: Condvar,
}

#[derive(Default)]
struct State {
    /// When the services were last asked, and their bounded answer (none: the fallback).
    held: Option<(Instant, Option<ServiceFees>)>,
    /// A refresh is in flight.
    asking: bool,
}

impl FeeOracle {
    /// Ask the wallet services at `urls` (each the service's base, `https://…/api/wallet/v1`)
    /// through `fetch`.
    pub fn new(urls: Vec<String>, fetch: Fetch, policy: FeePolicy) -> Self {
        Self {
            inner: Arc::new(Inner {
                urls,
                fetch,
                policy,
                state: Mutex::new(State::default()),
                idle: Condvar::new(),
            }),
        }
    }

    /// The policy.
    pub fn policy(&self) -> &FeePolicy {
        &self.inner.policy
    }

    /// The rate for confirmation within `target` blocks.
    pub fn rate(&self, target: u32) -> u64 {
        self.rate_at(target, Instant::now())
    }

    /// [`FeeOracle::rate`] at `now`. When the answer held has expired, a refresh starts in the
    /// background (unless one is in flight) and the answer held, or the fallback, is used
    /// meanwhile.
    pub fn rate_at(&self, target: u32, now: Instant) -> u64 {
        let fees = {
            let mut state = self.inner.lock();
            let fresh = state.held.as_ref().is_some_and(|(at, fees)| {
                let keep = if fees.is_some() {
                    self.inner.policy.fresh_for
                } else {
                    self.inner.policy.retry_after
                };
                now.saturating_duration_since(*at) < keep
            });
            if !fresh {
                self.start(&mut state, now);
            }
            state.held.as_ref().and_then(|(_, f)| *f)
        };
        fees.map_or_else(|| self.inner.policy.fallback(), |f| f.for_target(target))
    }

    /// Ask the services now, in the background, unless a refresh is in flight: a host calls it
    /// at start, so the first payment finds an answer.
    pub fn refresh(&self) {
        let mut state = self.inner.lock();
        self.start(&mut state, Instant::now());
    }

    /// Wait at most `max` for a refresh in flight to end: whether none is.
    pub fn wait_idle(&self, max: Duration) -> bool {
        let state = self.inner.lock();
        let (state, _) = self
            .inner
            .idle
            .wait_timeout_while(state, max, |s| s.asking)
            .unwrap_or_else(PoisonError::into_inner);
        !state.asking
    }

    /// Start a refresh asked at `now`, under the lock, unless one is in flight.
    fn start(&self, state: &mut State, now: Instant) {
        if state.asking {
            return;
        }
        if self.inner.urls.is_empty() {
            no_answer(0, &self.inner.policy);
            state.held = Some((now, None));
            return;
        }
        state.asking = true;
        let inner = Arc::clone(&self.inner);
        let spawned = std::thread::Builder::new()
            .name("ltr-fee-rate".into())
            .spawn(move || inner.refresh(now));
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "cannot ask the wallet services for a fee rate");
            state.asking = false;
            state.held = Some((now, None));
        }
    }
}

fn no_answer(services: usize, policy: &FeePolicy) {
    tracing::warn!(
        services,
        rate = policy.fallback(),
        "no wallet service gave a fee rate: using the fallback rate"
    );
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ask the services and keep their answer as asked at `asked`.
    fn refresh(&self, asked: Instant) {
        let fees = self.ask();
        if fees.is_none() {
            no_answer(self.urls.len(), &self.policy);
        }
        let mut state = self.lock();
        state.held = Some((asked, fees));
        state.asking = false;
        self.idle.notify_all();
    }

    /// Every service's bounded answer within the timeout, combined; none if none answered. Each
    /// service is asked on a thread of its own; one answering late finishes alone (within its
    /// fetch's own timeout), and its answer is dropped.
    fn ask(&self) -> Option<ServiceFees> {
        let (tx, rx) = mpsc::channel();
        for base in &self.urls {
            let url = format!("{}/fees", base.trim_end_matches('/'));
            let (fetch, tx, policy) = (Arc::clone(&self.fetch), tx.clone(), self.policy);
            let asked = std::thread::Builder::new()
                .name("ltr-fee-rate".into())
                .spawn(move || {
                    let answer = match fetch(&url).and_then(|b| ServiceFees::parse(&b)) {
                        Ok(f) => Some(f.bounded(&policy)),
                        Err(e) => {
                            tracing::debug!(%url, error = %e, "a wallet service gave no fee rate");
                            None
                        }
                    };
                    let _ = tx.send(answer);
                });
            if let Err(e) = asked {
                tracing::debug!(error = %e, "cannot ask a wallet service for a fee rate");
            }
        }
        drop(tx);
        let deadline = Instant::now() + self.policy.timeout;
        let mut best: Option<ServiceFees> = None;
        loop {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(answer) => {
                    if let Some(f) = answer {
                        best = Some(best.map_or(f, |b| b.max(f)));
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    tracing::debug!("not every wallet service gave a fee rate in time");
                    break;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const BASE: &str = "https://wallet.example/api/wallet/v1";

    fn policy() -> FeePolicy {
        FeePolicy {
            floor: 1,
            ceiling: 100,
            multiplier: 10,
            fresh_for: Duration::from_secs(60),
            retry_after: Duration::from_secs(20),
            timeout: Duration::from_secs(5),
        }
    }

    fn answer(floor: u64, fast: u64, normal: u64, slow: u64) -> String {
        format!(
            r#"{{"estimated":true,"floor":{floor},"fast":{fast},"normal":{normal},"slow":{slow}}}"#
        )
    }

    /// A fetch answering `body` for every URL (an error when `None`), counting its calls and
    /// keeping the URLs asked.
    fn served(
        body: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> (Fetch, Arc<AtomicUsize>, Arc<Mutex<Vec<String>>>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (c, a) = (Arc::clone(&calls), Arc::clone(&asked));
        let fetch: Fetch = Arc::new(move |url: &str| {
            c.fetch_add(1, Ordering::SeqCst);
            a.lock().unwrap().push(url.to_owned());
            body(url)
                .map(String::into_bytes)
                .ok_or_else(|| "unreachable".to_owned())
        });
        (fetch, calls, asked)
    }

    fn oracle(urls: &[&str], fetch: Fetch) -> FeeOracle {
        FeeOracle::new(
            urls.iter().map(|u| (*u).to_owned()).collect(),
            fetch,
            policy(),
        )
    }

    /// The rate for `target` at `now` once the services asked then have answered.
    fn settled(o: &FeeOracle, target: u32, now: Instant) -> u64 {
        o.rate_at(target, now);
        assert!(
            o.wait_idle(Duration::from_secs(10)),
            "the services' answers"
        );
        o.rate_at(target, now)
    }

    #[test]
    fn the_service_s_answer_is_read() {
        let f = ServiceFees::parse(answer(2, 9, 5, 3).as_bytes()).unwrap();
        assert_eq!(
            f,
            ServiceFees {
                estimated: true,
                floor: 2,
                fast: 9,
                normal: 5,
                slow: 3
            }
        );
        assert_eq!(f.for_target(1), 9);
        assert_eq!(f.for_target(2), 9);
        assert_eq!(f.for_target(6), 5);
        assert_eq!(f.for_target(24), 3);
        assert_eq!(f.for_target(144), 3);
        for bad in [
            "",
            "[]",
            r#"{"estimated":true,"floor":1,"fast":2,"normal":2}"#,
            r#"{"estimated":true,"floor":-1,"fast":2,"normal":2,"slow":2}"#,
            r#"{"estimated":"yes","floor":1,"fast":2,"normal":2,"slow":2}"#,
        ] {
            assert!(ServiceFees::parse(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_rate_is_the_service_s_for_the_target() {
        let (fetch, _, asked) = served(|_| Some(answer(1, 9, 5, 3)));
        let o = oracle(&[BASE], fetch);
        let now = Instant::now();
        assert_eq!(settled(&o, 2, now), 9);
        assert_eq!(o.rate_at(6, now), 5);
        assert_eq!(o.rate_at(144, now), 3);
        assert_eq!(asked.lock().unwrap()[0], format!("{BASE}/fees"));
    }

    #[test]
    fn a_trailing_slash_of_the_base_is_not_doubled() {
        let (fetch, _, asked) = served(|_| Some(answer(1, 9, 5, 3)));
        let o = oracle(&["https://wallet.example/api/wallet/v1/"], fetch);
        settled(&o, 6, Instant::now());
        assert_eq!(asked.lock().unwrap()[0], format!("{BASE}/fees"));
    }

    #[test]
    fn no_rate_goes_above_the_ceiling() {
        let (fetch, _, _) = served(|_| Some(answer(500, 100_000, 7_000, 101)));
        let o = oracle(&[BASE], fetch);
        let now = Instant::now();
        settled(&o, 6, now);
        for target in [1, 6, 144] {
            assert_eq!(o.rate_at(target, now), 100, "target {target}");
        }
    }

    #[test]
    fn no_rate_goes_below_the_relay_floor() {
        let (fetch, _, _) = served(|_| Some(answer(0, 0, 0, 0)));
        let o = oracle(&[BASE], fetch);
        assert_eq!(settled(&o, 6, Instant::now()), 1);
        // The service's own floor, when higher, is kept to as well.
        let (fetch, _, _) = served(|_| Some(answer(4, 9, 2, 1)));
        let o = oracle(&[BASE], fetch);
        let now = Instant::now();
        assert_eq!(settled(&o, 6, now), 4);
        assert_eq!(o.rate_at(144, now), 4);
        assert_eq!(o.rate_at(1, now), 9);
    }

    #[test]
    fn an_answer_is_kept_until_it_expires() {
        let (fetch, calls, _) = served(|_| Some(answer(1, 9, 5, 3)));
        let o = oracle(&[BASE], fetch);
        let t0 = Instant::now();
        assert_eq!(settled(&o, 6, t0), 5);
        assert_eq!(o.rate_at(2, t0 + Duration::from_secs(59)), 9);
        assert_eq!(calls.load(Ordering::SeqCst), 1, "kept for a minute");
        settled(&o, 6, t0 + Duration::from_secs(60));
        assert_eq!(calls.load(Ordering::SeqCst), 2, "asked again once expired");
    }

    #[test]
    fn with_no_service_answering_the_rate_is_the_floor_times_the_multiplier() {
        let (fetch, calls, _) = served(|_| None);
        let o = oracle(&[BASE], fetch);
        let t0 = Instant::now();
        assert_eq!(settled(&o, 6, t0), 10);
        assert_eq!(o.rate_at(1, t0 + Duration::from_secs(19)), 10);
        assert_eq!(calls.load(Ordering::SeqCst), 1, "not asked on every call");
        assert_eq!(settled(&o, 6, t0 + Duration::from_secs(20)), 10);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "asked again after the retry interval"
        );
    }

    #[test]
    fn a_service_comes_back_after_the_retry_interval() {
        let up = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let u = Arc::clone(&up);
        let (fetch, calls, _) =
            served(move |_| u.load(Ordering::SeqCst).then(|| answer(1, 9, 5, 3)));
        let o = oracle(&[BASE], fetch);
        let t0 = Instant::now();
        assert_eq!(settled(&o, 6, t0), 10);
        up.store(true, Ordering::SeqCst);
        assert_eq!(o.rate_at(6, t0 + Duration::from_secs(19)), 10);
        assert_eq!(settled(&o, 6, t0 + Duration::from_secs(20)), 5);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_garbled_answer_counts_as_no_answer() {
        let (fetch, _, _) = served(|_| Some("<html>maintenance</html>".into()));
        assert_eq!(settled(&oracle(&[BASE], fetch), 6, Instant::now()), 10);
    }

    #[test]
    fn with_no_service_named_the_rate_is_the_fallback() {
        let (fetch, calls, _) = served(|_| Some(answer(1, 9, 5, 3)));
        assert_eq!(oracle(&[], fetch).rate(6), 10);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn of_several_services_the_highest_bounded_answer_is_used() {
        let (fetch, _, _) = served(|url| {
            if url.starts_with("https://a.") {
                Some(answer(1, 9, 5, 3))
            } else if url.starts_with("https://b.") {
                Some(answer(1, 50_000, 7, 2))
            } else {
                None
            }
        });
        let o = oracle(
            &[
                "https://a.example/v1",
                "https://b.example/v1",
                "https://c.example/v1",
            ],
            fetch,
        );
        let now = Instant::now();
        // b cannot push the fast rate above the ceiling; c's silence is no fallback while others
        // answer.
        assert_eq!(settled(&o, 1, now), 100);
        assert_eq!(o.rate_at(6, now), 7);
        assert_eq!(o.rate_at(144, now), 3);
    }

    #[test]
    fn the_fallback_itself_stays_under_the_ceiling() {
        let (fetch, _, _) = served(|_| None);
        let o = FeeOracle::new(
            vec![BASE.into()],
            fetch,
            FeePolicy {
                multiplier: 1_000,
                ..policy()
            },
        );
        assert_eq!(settled(&o, 6, Instant::now()), 100);
    }

    #[test]
    fn the_default_policy_is_the_wallet_s_cap_and_ten_times_the_floor() {
        let p = FeePolicy::default();
        assert_eq!(p.floor, POLICY_MIN_FEE_RATE);
        assert_eq!(p.ceiling, ltr_wallet::DEFAULT_MAX_FEE_RATE);
        assert_eq!(p.multiplier, 10);
        assert_eq!(p.fresh_for, Duration::from_secs(60));
        assert_eq!(p.retry_after, Duration::from_secs(20));
        assert_eq!(p.timeout, Duration::from_secs(5));
    }

    /// A fetch that answers `answer(1, 9, 5, 3)` once `release` lets it (at once when `release`
    /// is dropped), counting its calls.
    fn held_back() -> (Fetch, Arc<AtomicUsize>, mpsc::Sender<()>) {
        let (release, wait) = mpsc::channel::<()>();
        let wait = Mutex::new(wait);
        let (fetch, calls, _) = served(move |_| {
            let _ = wait.lock().unwrap().recv_timeout(Duration::from_secs(60));
            Some(answer(1, 9, 5, 3))
        });
        (fetch, calls, release)
    }

    /// Wait at most 10 s for `calls` to reach `n` (a request is counted on its own thread).
    fn until_asked(calls: &AtomicUsize, n: usize) {
        let end = Instant::now() + Duration::from_secs(10);
        while calls.load(Ordering::SeqCst) < n && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Review F, L2: the services are asked outside the lock, one refresh at a time, and given at
    /// most the policy's timeout. A slow service holds up no caller: each gets the rate held, or
    /// the fallback, at once.
    #[test]
    fn a_slow_service_holds_up_no_caller() {
        let (fetch, calls, release) = held_back();
        let o = Arc::new(FeeOracle::new(
            vec![BASE.into()],
            fetch,
            FeePolicy {
                timeout: Duration::from_millis(300),
                ..policy()
            },
        ));
        let t0 = Instant::now();
        let (tx, rx) = mpsc::channel();
        for _ in 0..4 {
            let (o, tx) = (Arc::clone(&o), tx.clone());
            std::thread::spawn(move || tx.send(o.rate_at(6, t0)).unwrap());
        }
        for _ in 0..4 {
            let rate = rx
                .recv_timeout(Duration::from_secs(10))
                .expect("a caller waited for the service");
            assert_eq!(rate, 10, "the fallback while nothing is held");
        }
        // The timeout ends the refresh: no answer, so the fallback until the retry interval. The
        // late answer is not used.
        assert!(o.wait_idle(Duration::from_secs(10)));
        until_asked(&calls, 1);
        assert_eq!(calls.load(Ordering::SeqCst), 1, "one request in flight");
        release.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(o.rate_at(6, t0 + Duration::from_secs(19)), 10);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // The service quick again: asked after the retry interval, its answer used once in.
        drop(release);
        assert_eq!(o.rate_at(6, t0 + Duration::from_secs(20)), 10);
        assert!(o.wait_idle(Duration::from_secs(10)));
        assert_eq!(o.rate_at(6, t0 + Duration::from_secs(20)), 5);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    /// While the services are asked again, the answer held is used, though it has expired.
    #[test]
    fn the_answer_held_is_used_while_the_services_are_asked_again() {
        let (fetch, calls, release) = held_back();
        let o = oracle(&[BASE], fetch);
        let t0 = Instant::now();
        release.send(()).unwrap();
        assert_eq!(settled(&o, 6, t0), 5);
        let (tx, rx) = mpsc::channel();
        let o = Arc::new(o);
        let o2 = Arc::clone(&o);
        std::thread::spawn(move || {
            tx.send(o2.rate_at(1, t0 + Duration::from_secs(61)))
                .unwrap();
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), 9);
        until_asked(&calls, 2);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "asked again, in the background"
        );
        drop(release);
        assert!(o.wait_idle(Duration::from_secs(10)));
    }
}
