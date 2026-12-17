//! What the maker gives for what the taker locks: a rate in satoshis per LTR, less a spread.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use ltr_primitives::COIN;
use ltr_swap::terms::Direction;
use ltr_swap::{Result, SwapError};

use ltr_swap::eth::terms::EvmDirection;

use crate::config::{EvmPairConfig, PairConfig};

/// The most a rate file's time may lie ahead of the clock (seconds): the feed writes it on this
/// machine, so more means a clock that jumped or a file that is not the feed's.
pub const RATE_CLOCK_TOLERANCE: u64 = 30;

/// The text of the rate file `p`, if it was written at most `max_age` seconds before `now` (and
/// not more than [`RATE_CLOCK_TOLERANCE`] after it). A feed that stopped, a time from the future,
/// or a time that cannot be read means no rate: the maker never quotes at a price it cannot date.
fn fresh_rate_file(p: &Path, now: u64, max_age: u64) -> Result<String> {
    let modified = std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .ok_or_else(|| {
            SwapError::Config(format!(
                "{}: the time it was written is unknown",
                p.display()
            ))
        })?;
    if modified > now.saturating_add(RATE_CLOCK_TOLERANCE) {
        return Err(SwapError::Config(format!(
            "{}: written in the future",
            p.display()
        )));
    }
    if now.saturating_sub(modified) > max_age {
        return Err(SwapError::Config(format!(
            "{}: older than rate_max_age ({max_age} s): no quotes until the feed writes it again",
            p.display()
        )));
    }
    std::fs::read_to_string(p).map_err(|e| SwapError::Config(format!("{}: {e}", p.display())))
}

/// Where the rate comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RateSource {
    /// A fixed rate (the demo maker).
    Fixed(u64),
    /// A file holding the rate, read at every quote (an operator's own price feed).
    File(PathBuf),
}

impl RateSource {
    /// `fixed:<sats per LTR>` or `file:<path>`.
    pub fn parse(s: &str) -> Result<Self> {
        if let Some(n) = s.strip_prefix("fixed:") {
            let n: u64 = n
                .parse()
                .map_err(|_| SwapError::Config(format!("rate_source {s}")))?;
            if n == 0 {
                return Err(SwapError::Config("a rate of 0".into()));
            }
            return Ok(Self::Fixed(n));
        }
        if let Some(p) = s.strip_prefix("file:") {
            return Ok(Self::File(PathBuf::from(p)));
        }
        Err(SwapError::Config(format!(
            "rate_source {s}: fixed:<sats per LTR> or file:<path>"
        )))
    }

    /// The rate at `now`; a file's only while it is at most `max_age` seconds old.
    pub fn rate(&self, now: u64, max_age: u64) -> Result<u64> {
        match self {
            Self::Fixed(n) => Ok(*n),
            Self::File(p) => {
                let s = fresh_rate_file(p, now, max_age)?;
                match s.trim().parse::<u64>() {
                    Ok(n) if n > 0 => Ok(n),
                    _ => Err(SwapError::Config(format!("{}: not a rate", p.display()))),
                }
            }
        }
    }
}

/// The spread for `amount_c1` under `pair`'s tiers.
pub fn spread_bps(pair: &PairConfig, amount_c1: u64) -> u32 {
    pair.tiers
        .iter()
        .filter(|t| amount_c1 <= t.up_to)
        .min_by_key(|t| t.up_to)
        .map_or(pair.spread_bps, |t| t.spread_bps)
}

/// What the maker locks for `amount_c1` from the taker, at `rate` satoshis per LTR less
/// `spread_bps`; `None` when it rounds to nothing.
pub fn amount_c2(direction: Direction, amount_c1: u64, rate: u64, spread_bps: u32) -> Option<u64> {
    let keep = u128::from(10_000u32.checked_sub(spread_bps)?);
    let a = u128::from(amount_c1);
    let gross = match direction {
        // LTR units → satoshis.
        Direction::SellLtrForBtc => a.checked_mul(u128::from(rate))? / u128::from(COIN),
        // Satoshis → LTR units.
        Direction::SellBtcForLtr => a.checked_mul(u128::from(COIN))? / u128::from(rate),
    };
    let net = gross.checked_mul(keep)? / 10_000;
    u64::try_from(net).ok().filter(|v| *v > 0)
}

/// Where an Ethereum pair's rate comes from: base units of the asset per LTR (wei, or USDC's
/// millionths).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EvmRate {
    /// A fixed rate.
    Fixed(u128),
    /// A file holding the rate, read at every quote.
    File(PathBuf),
}

impl EvmRate {
    /// `fixed:<units per LTR>` or `file:<path>`.
    pub fn parse(s: &str) -> Result<Self> {
        if let Some(n) = s.strip_prefix("fixed:") {
            let n: u128 = n
                .parse()
                .map_err(|_| SwapError::Config(format!("rate_source {s}")))?;
            if n == 0 {
                return Err(SwapError::Config("a rate of 0".into()));
            }
            return Ok(Self::Fixed(n));
        }
        if let Some(p) = s.strip_prefix("file:") {
            return Ok(Self::File(PathBuf::from(p)));
        }
        Err(SwapError::Config(format!(
            "rate_source {s}: fixed:<units per LTR> or file:<path>"
        )))
    }

    /// The rate at `now`; a file's only while it is at most `max_age` seconds old.
    pub fn rate(&self, now: u64, max_age: u64) -> Result<u128> {
        match self {
            Self::Fixed(n) => Ok(*n),
            Self::File(p) => {
                let s = fresh_rate_file(p, now, max_age)?;
                match s.trim().parse::<u128>() {
                    Ok(n) if n > 0 => Ok(n),
                    _ => Err(SwapError::Config(format!("{}: not a rate", p.display()))),
                }
            }
        }
    }
}

/// The spread for `amount_c1` under an Ethereum pair's tiers.
pub fn evm_spread_bps(pair: &EvmPairConfig, amount_c1: u128) -> u32 {
    pair.tiers
        .iter()
        .filter(|t| amount_c1 <= t.up_to)
        .min_by_key(|t| t.up_to)
        .map_or(pair.spread_bps, |t| t.spread_bps)
}

/// What the maker locks for `amount_c1` on an Ethereum pair at `rate` units per LTR less
/// `spread_bps`; `None` when it rounds to nothing or an LTR amount would not fit 64 bits.
pub fn evm_amount_c2(
    direction: EvmDirection,
    amount_c1: u128,
    rate: u128,
    spread_bps: u32,
) -> Option<u128> {
    let keep = u128::from(10_000u32.checked_sub(spread_bps)?);
    let coin = u128::from(COIN);
    let gross = match direction {
        // LTR units → asset units.
        EvmDirection::SellLtr => amount_c1.checked_mul(rate)?.checked_div(coin)?,
        // Asset units → LTR units.
        EvmDirection::BuyLtr => amount_c1.checked_mul(coin)?.checked_div(rate)?,
    };
    let net = gross.checked_mul(keep)?.checked_div(10_000)?;
    if direction == EvmDirection::BuyLtr && u64::try_from(net).is_err() {
        return None;
    }
    Some(net).filter(|v| *v > 0)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::config::Tier;

    #[test]
    fn rates_and_spreads() {
        // 1,000 sats per LTR, 1 %: 10 LTR → 9,900 sats; 10,000 sats → 9.9 LTR.
        assert_eq!(
            amount_c2(Direction::SellLtrForBtc, 10 * COIN, 1_000, 100),
            Some(9_900)
        );
        assert_eq!(
            amount_c2(Direction::SellBtcForLtr, 10_000, 1_000, 100),
            Some(990_000_000)
        );
        assert_eq!(
            amount_c2(Direction::SellLtrForBtc, 1, 1_000, 100),
            None,
            "rounds to nothing"
        );
        assert_eq!(amount_c2(Direction::SellLtrForBtc, 1, 1_000, 10_001), None);
        let pair = PairConfig {
            rate_source: "fixed:1".into(),
            spread_bps: 100,
            min: 1,
            max: 100,
            tiers: vec![
                Tier {
                    up_to: 10,
                    spread_bps: 50,
                },
                Tier {
                    up_to: 50,
                    spread_bps: 70,
                },
            ],
        };
        assert_eq!(spread_bps(&pair, 5), 50);
        assert_eq!(spread_bps(&pair, 20), 70);
        assert_eq!(spread_bps(&pair, 60), 100);
    }

    #[test]
    fn evm_amounts() {
        let wei_per_ltr = 1_000_000_000_000_000u128;
        // 10 LTR at 0.001 ETH each, 1 %: 0.0099 ETH.
        assert_eq!(
            evm_amount_c2(
                EvmDirection::SellLtr,
                u128::from(10 * COIN),
                wei_per_ltr,
                100
            ),
            Some(9_900_000_000_000_000)
        );
        // 0.01 ETH → 10 LTR less 1 %: 9.9 LTR.
        assert_eq!(
            evm_amount_c2(
                EvmDirection::BuyLtr,
                10_000_000_000_000_000,
                wei_per_ltr,
                100
            ),
            Some(990_000_000)
        );
        // USDC: 0.25 USDC (250,000 units) per LTR; 4 USDC buys 16 LTR less 0.5 %.
        assert_eq!(
            evm_amount_c2(EvmDirection::BuyLtr, 4_000_000, 250_000, 50),
            Some(1_592_000_000)
        );
        assert_eq!(
            evm_amount_c2(EvmDirection::SellLtr, 1, 1, 100),
            None,
            "rounds to nothing"
        );
        assert_eq!(
            evm_amount_c2(EvmDirection::BuyLtr, u128::MAX, 1, 0),
            None,
            "an LTR amount above 2^64"
        );
        assert_eq!(
            EvmRate::parse("fixed:1000000000000000000000")
                .unwrap()
                .rate(0, 120)
                .unwrap(),
            1_000_000_000_000_000_000_000
        );
        assert!(EvmRate::parse("fixed:0").is_err());
    }

    /// The wall clock, as the server reads it.
    fn now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    fn set_age(p: &Path, secs: i64) {
        let t = std::time::SystemTime::now();
        let d = std::time::Duration::from_secs(secs.unsigned_abs());
        let at = if secs >= 0 { t - d } else { t + d };
        std::fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(at)
            .unwrap();
    }

    #[test]
    fn sources() {
        assert_eq!(
            RateSource::parse("fixed:5").unwrap().rate(0, 120).unwrap(),
            5
        );
        assert!(RateSource::parse("fixed:0").is_err());
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("rate");
        std::fs::write(&p, "1234\n").unwrap();
        assert_eq!(
            RateSource::parse(&format!("file:{}", p.display()))
                .unwrap()
                .rate(now(), 120)
                .unwrap(),
            1_234
        );
        std::fs::write(&p, "x").unwrap();
        assert!(
            RateSource::parse(&format!("file:{}", p.display()))
                .unwrap()
                .rate(now(), 120)
                .is_err()
        );
    }

    #[test]
    fn an_old_rate_file_gives_no_rate() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("rate");
        std::fs::write(&p, "1234\n").unwrap();
        set_age(&p, 3_600);
        let src = format!("file:{}", p.display());
        let ltr = RateSource::parse(&src).unwrap();
        let evm = EvmRate::parse(&src).unwrap();
        assert!(ltr.rate(now(), 120).is_err(), "an hour old");
        assert!(evm.rate(now(), 120).is_err(), "an hour old");
        // At the bound and inside it: quoted.
        set_age(&p, 100);
        assert_eq!(ltr.rate(now(), 120).unwrap(), 1_234);
        assert_eq!(evm.rate(now(), 120).unwrap(), 1_234);
        set_age(&p, 121);
        assert!(ltr.rate(now(), 120).is_err(), "just past rate_max_age");
        // From the future beyond the tolerance: refused; within it: quoted.
        set_age(&p, -10);
        assert!(ltr.rate(now(), 120).is_ok(), "a clock a few seconds apart");
        set_age(&p, -3_600);
        assert!(ltr.rate(now(), 120).is_err(), "an hour in the future");
        assert!(evm.rate(now(), 120).is_err(), "an hour in the future");
        // A file that cannot be read (gone): no rate.
        std::fs::remove_file(&p).unwrap();
        assert!(ltr.rate(now(), 120).is_err());
    }
}
