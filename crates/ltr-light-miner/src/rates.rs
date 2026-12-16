//! Hash rates, for display only (floating point is allowed here and nowhere near consensus).
#![allow(clippy::float_arithmetic, clippy::cast_precision_loss)]

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use ltr_consensus::pow::U256;

/// The window this miner's rate is measured over.
pub(crate) const WINDOW: Duration = Duration::from_secs(10);

/// This miner's hashes per second over the last [`WINDOW`].
#[derive(Debug, Default)]
pub(crate) struct Meter {
    samples: VecDeque<(Instant, u64)>,
}

impl Meter {
    /// `total` hashes were done by `at`.
    pub(crate) fn sample(&mut self, at: Instant, total: u64) {
        self.samples.push_back((at, total));
        while self
            .samples
            .front()
            .is_some_and(|(t, _)| at.saturating_duration_since(*t) > WINDOW)
            && self.samples.len() > 2
        {
            self.samples.pop_front();
        }
    }

    /// The rate over the samples held (0 with fewer than two).
    pub(crate) fn rate(&self) -> f64 {
        let (Some((t0, h0)), Some((t1, h1))) = (self.samples.front(), self.samples.back()) else {
            return 0.0;
        };
        let secs = t1.saturating_duration_since(*t0).as_secs_f64();
        if secs <= 0.0 {
            return 0.0;
        }
        h1.saturating_sub(*h0) as f64 / secs
    }
}

/// The network's hashes per second from `work` done in `seconds` (the explorer's estimate over its
/// last 120 blocks); `None` without time between them.
pub(crate) fn network(work: U256, seconds: u64) -> Option<f64> {
    if seconds == 0 {
        return None;
    }
    let work = u128::try_from(work).unwrap_or(u128::MAX);
    Some(work as f64 / seconds as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates() {
        let mut m = Meter::default();
        assert!(m.rate().abs() < f64::EPSILON);
        let t = Instant::now();
        m.sample(t, 0);
        m.sample(t + Duration::from_secs(2), 100);
        assert!((m.rate() - 50.0).abs() < 1e-9);
        // Old samples leave the window.
        m.sample(t + Duration::from_secs(30), 100);
        m.sample(t + Duration::from_secs(31), 120);
        assert!((m.rate() - 20.0).abs() < 1e-9);
        assert_eq!(network(U256::from(6_000u64), 60), Some(100.0));
        assert_eq!(network(U256::from(1u64), 0), None);
    }
}
