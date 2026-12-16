//! What the mining card shows besides "running": the miner's own hash rate and the blocks it found
//! (read from its output lines), the network's hash rate (the explorer's formula over the node's
//! recent headers) and the rules of the network's launch period.
//!
//! Nothing here starts a process or calls the node: the supervisor feeds it lines and headers.

use serde::Serialize;

use crate::config::Network;

/// The most blocks the card lists.
pub const MAX_FOUND: usize = 20;

/// Blocks the network's rate is measured over: the explorer's `HASHRATE_WINDOW`
/// (`bins/ltr-explorer/src/queries.rs`) and `ltr_wallet::work::RATE_WINDOW`.
pub const RATE_WINDOW: u64 = 120;

/// What an `ltr-miner` output line says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The 30-second report: the hash rate in hashes a second, `263H/s` or `1.25 kH/s`.
    Progress {
        /// Hashes a second.
        hashrate: u64,
    },
    /// A block the node accepted.
    Accepted {
        /// Its height.
        height: u64,
        /// Its hash.
        hash: String,
    },
    /// A block the node did not accept (another miner was first, or the node refused it).
    NotAccepted,
}

/// A block this miner found and the node accepted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FoundBlock {
    /// Its height.
    pub height: u64,
    /// Its hash (64 hexadecimal digits), for the explorer's page.
    pub hash: String,
}

/// `text` without terminal colour codes (`ESC [ … m`); the miner writes none into a pipe, but a
/// line must not be read wrongly if one comes.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for d in chars.by_ref() {
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The value of `name=` in `rest` (up to the next space; a value in quotes may hold spaces).
fn field<'a>(rest: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=");
    let mut from = 0;
    while let Some(i) = rest.get(from..)?.find(&key) {
        let at = from + i;
        let boundary = at == 0 || rest.get(..at).is_some_and(|p| p.ends_with(' '));
        let value = rest.get(at + key.len()..)?;
        if boundary {
            return Some(match value.strip_prefix('"') {
                Some(quoted) => quoted.split('"').next().unwrap_or(""),
                None => value.split_whitespace().next().unwrap_or(""),
            });
        }
        from = at + key.len();
    }
    None
}

/// A hash rate as the miner prints it (`bins/ltr-miner`, `si`): `263`, `1.25 k`, `4.00 M` and so on,
/// followed by `H/s`; in hashes a second, rounded down.
pub fn parse_hashrate(text: &str) -> Option<u64> {
    let body = text.trim().strip_suffix("H/s")?.trim_end();
    let (number, factor) = [
        ('k', 1e3),
        ('M', 1e6),
        ('G', 1e9),
        ('T', 1e12),
        ('P', 1e15),
        ('E', 1e18),
    ]
    .iter()
    .find_map(|(unit, factor)| body.strip_suffix(*unit).map(|n| (n, *factor)))
    .unwrap_or((body, 1.0));
    let value: f64 = number.trim().parse().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    // Saturating, as `as` does for a float.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some((value * factor) as u64)
}

/// What one line of the miner's output says, if it says one of the things the card shows.
pub fn parse_line(line: &str) -> Option<Event> {
    let line = plain(line);
    if line.contains("block not accepted") {
        return Some(Event::NotAccepted);
    }
    if let Some(i) = line.find("block accepted") {
        let rest = line.get(i + "block accepted".len()..)?;
        let height = field(rest, "height")?.parse().ok()?;
        let hash = field(rest, "hash")?;
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        return Some(Event::Accepted {
            height,
            hash: hash.to_ascii_lowercase(),
        });
    }
    if let Some(i) = line.find("progress") {
        let rest = line.get(i + "progress".len()..)?;
        let hashrate = parse_hashrate(field(rest, "hashrate")?)?;
        return Some(Event::Progress { hashrate });
    }
    None
}

/// What the supervisor knows from the miner's output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MinerReport {
    /// The last report's hash rate (none before the first, and none while the miner is off).
    pub hashrate: Option<u64>,
    /// The blocks found, newest first, at most [`MAX_FOUND`].
    pub found: Vec<FoundBlock>,
}

impl MinerReport {
    /// Take one line of output.
    pub fn take(&mut self, line: &str) {
        match parse_line(line) {
            Some(Event::Progress { hashrate }) => self.hashrate = Some(hashrate),
            Some(Event::Accepted { height, hash }) => {
                if !self.found.iter().any(|b| b.hash == hash) {
                    self.found.insert(0, FoundBlock { height, hash });
                    self.found.truncate(MAX_FOUND);
                }
            }
            Some(Event::NotAccepted) | None => {}
        }
    }
}

/// What the card needs of a block header to estimate the network's rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// Its time (header field, Unix seconds).
    pub time: u64,
    /// The chain's work up to and including it, as the node writes it, parsed.
    pub chainwork: Work,
}

/// A 256-bit chain work, as two halves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Work {
    hi: u128,
    lo: u128,
}

impl Work {
    /// The work as the node writes it (`chainwork`): 64 hexadecimal digits, big endian.
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(Self {
            hi: u128::from_str_radix(text.get(..32)?, 16).ok()?,
            lo: u128::from_str_radix(text.get(32..)?, 16).ok()?,
        })
    }

    /// `self − base` (none if `base` is more), in hashes, saturating at the largest `u128`.
    fn since(self, base: Self) -> Option<u128> {
        if self < base {
            return None;
        }
        let (lo, borrow) = self.lo.overflowing_sub(base.lo);
        let hi = self.hi - base.hi - u128::from(borrow);
        Some(if hi == 0 { lo } else { u128::MAX })
    }
}

/// The height the rate for a tip at `tip_height` is measured from: [`RATE_WINDOW`] blocks below it,
/// never below block 1 (the genesis block's time is set before launch, not when it was mined).
/// None when there is no block to measure.
pub fn rate_base_height(tip_height: u64) -> Option<u64> {
    let blocks = RATE_WINDOW.min(tip_height.saturating_sub(1));
    (blocks > 0).then(|| tip_height - blocks)
}

/// The network's recent work rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetRate {
    /// Hashes a second, rounded down.
    pub hashes_per_second: u64,
    /// Hashes a block takes on average over the window, rounded down.
    pub hashes_per_block: u64,
}

/// The rate over the blocks from `base` (at `base_height`) to `tip` (at `tip_height`), as the
/// explorer computes it: the work of those blocks over the seconds between their times. None when
/// the window is empty, no time passed, or the headers do not fit together.
pub fn network_rate(
    tip_height: u64,
    tip: &Header,
    base_height: u64,
    base: &Header,
) -> Option<NetRate> {
    let blocks = tip_height.checked_sub(base_height).filter(|b| *b > 0)?;
    let seconds = tip.time.saturating_sub(base.time);
    if seconds == 0 {
        return None;
    }
    let work = tip.chainwork.since(base.chainwork)?;
    let cap = |v: u128| u64::try_from(v).unwrap_or(u64::MAX);
    Some(NetRate {
        hashes_per_second: cap(work / u128::from(seconds)),
        hashes_per_block: cap(work / u128::from(blocks)),
    })
}

/// The rules of a network the card explains, from `crates/ltr-consensus/src/params.rs` (a test here
/// reads that file, so the two cannot drift apart unseen).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Rules {
    /// The target time between blocks, in seconds.
    pub block_seconds: u64,
    /// The last block with no reward (0: the network has no such period).
    pub last_free_height: u64,
    /// Blocks after which a block's reward can be spent.
    pub maturity: u64,
}

/// The rules of `network`.
pub const fn rules(network: Network) -> Rules {
    match network {
        Network::Main => Rules {
            block_seconds: 60,
            last_free_height: 4_320,
            maturity: 1_000,
        },
        Network::Devnet => Rules {
            block_seconds: 30,
            last_free_height: 0,
            maturity: 100,
        },
        Network::Regtest => Rules {
            block_seconds: 600,
            last_free_height: 0,
            maturity: 100,
        },
    }
}

/// The launch period (blocks with no reward), as the card shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Launch {
    /// The last block with no reward.
    pub last_free_height: u64,
    /// The first block with a reward.
    pub first_paid_height: u64,
    /// Blocks with no reward still to be made after the tip (0 once the next block pays).
    pub blocks_left: u64,
    /// About how long until the first block with a reward, at the target block time.
    pub seconds_left: u64,
}

/// The launch period of `network` at a tip of `height`: none for a network without one.
pub fn launch(network: Network, height: u64) -> Option<Launch> {
    let r = rules(network);
    (r.last_free_height > 0).then(|| Launch {
        last_free_height: r.last_free_height,
        first_paid_height: r.last_free_height + 1,
        blocks_left: r.last_free_height.saturating_sub(height),
        seconds_left: (r.last_free_height + 1).saturating_sub(height) * r.block_seconds,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(n: u128) -> Work {
        Work { hi: 0, lo: n }
    }

    fn header(time: u64, n: u128) -> Header {
        Header {
            time,
            chainwork: work(n),
        }
    }

    #[test]
    fn the_miners_own_lines_are_read() {
        // As `tracing_subscriber` writes them to a pipe (no colours), the message first.
        let progress = "2026-12-16T10:00:30.123456Z  INFO ltr_miner::miner: progress hashrate=\"263H/s\" accepted=0 rejected=0";
        assert_eq!(
            parse_line(progress),
            Some(Event::Progress { hashrate: 263 })
        );
        let hash = "ab".repeat(32);
        let line = format!(
            "2026-12-16T10:01:00Z  INFO ltr_miner::miner: block accepted height=4321 hash={hash}"
        );
        assert_eq!(
            parse_line(&line),
            Some(Event::Accepted {
                height: 4_321,
                hash: hash.clone()
            })
        );
        let line = format!(
            "2026-12-16T10:01:00Z  WARN ltr_miner::miner: block not accepted height=4322 hash={hash} result=\"duplicate\""
        );
        assert_eq!(parse_line(&line), Some(Event::NotAccepted));
        // Without the timestamp, as a test miner prints them; and with colour codes.
        assert_eq!(
            parse_line("progress hashrate=\"1.25 kH/s\" accepted=1 rejected=0"),
            Some(Event::Progress { hashrate: 1_250 })
        );
        assert_eq!(
            parse_line(
                "\u{1b}[2m2026\u{1b}[0m \u{1b}[32m INFO\u{1b}[0m progress hashrate=\"4.50 MH/s\" accepted=0 rejected=0"
            ),
            Some(Event::Progress {
                hashrate: 4_500_000
            })
        );
        // Anything else is not a report.
        assert_eq!(parse_line("mining cpu_threads=2"), None);
        assert_eq!(parse_line("no block template; retrying"), None);
        assert_eq!(parse_line("progress"), None);
        assert_eq!(parse_line("progress hashrate=\"fast\""), None);
        assert_eq!(parse_line("block accepted height=x hash=ab"), None);
        assert_eq!(
            parse_line("block accepted height=5 hash=short"),
            None,
            "a hash that is not a hash"
        );
    }

    #[test]
    fn hash_rates_in_the_miners_units() {
        assert_eq!(parse_hashrate("0H/s"), Some(0));
        assert_eq!(parse_hashrate("263H/s"), Some(263));
        assert_eq!(parse_hashrate("1.50 kH/s"), Some(1_500));
        assert_eq!(parse_hashrate("12.34 MH/s"), Some(12_340_000));
        assert_eq!(parse_hashrate("2.00 GH/s"), Some(2_000_000_000));
        assert_eq!(parse_hashrate("263"), None);
        assert_eq!(parse_hashrate("-4H/s"), None);
        assert_eq!(parse_hashrate("H/s"), None);
    }

    #[test]
    fn the_report_keeps_the_newest_blocks_once_each() {
        let mut r = MinerReport::default();
        r.take("progress hashrate=\"100H/s\" accepted=0 rejected=0");
        assert_eq!(r.hashrate, Some(100));
        for h in 1..=25u64 {
            r.take(&format!(
                "block accepted height={h} hash={:064x}",
                u128::from(h)
            ));
        }
        // The same block twice is one block.
        r.take(&format!("block accepted height=25 hash={:064x}", 25u128));
        r.take("block not accepted height=26 hash=x");
        assert_eq!(r.found.len(), MAX_FOUND);
        assert_eq!(r.found.first().map(|b| b.height), Some(25));
        assert_eq!(r.found.last().map(|b| b.height), Some(6));
    }

    #[test]
    fn the_network_rate_is_the_explorers() {
        // The explorer's test chain (ltr-wallet `work.rs`): blocks of 2 hashes each, 600 s apart,
        // tip 102, the window the 101 blocks after block 1: 202 hashes in 60,600 s.
        let g = 1_700_000_000;
        let tip = header(g + 600 * 102, 2 * 103);
        let base_height = rate_base_height(102).unwrap();
        assert_eq!(
            base_height, 1,
            "the window is 120 but the chain has 101 after block 1"
        );
        let base = header(g + 600, 2 * 2);
        let r = network_rate(102, &tip, base_height, &base).unwrap();
        assert_eq!(
            r.hashes_per_second, 0,
            "202 hashes in 60,600 s, rounded down"
        );
        assert_eq!(r.hashes_per_block, 2);
        // A real window: 120 blocks, 6,000 work each, a minute apart: 100 H/s.
        let tip = header(10_000 + 60 * 500, 6_000 * 501);
        let base_height = rate_base_height(500).unwrap();
        assert_eq!(base_height, 380);
        let base = header(10_000 + 60 * 380, 6_000 * 381);
        let r = network_rate(500, &tip, base_height, &base).unwrap();
        assert_eq!(r.hashes_per_second, 100);
        assert_eq!(r.hashes_per_block, 6_000);
    }

    #[test]
    fn no_rate_without_a_window_or_time() {
        assert_eq!(rate_base_height(0), None);
        assert_eq!(rate_base_height(1), None);
        assert_eq!(rate_base_height(2), Some(1));
        assert_eq!(rate_base_height(121), Some(1));
        assert_eq!(rate_base_height(122), Some(2));
        let a = header(100, 10);
        // No time between the two.
        assert_eq!(network_rate(5, &a, 3, &a), None);
        // The base above the tip, or less work than the base.
        assert_eq!(network_rate(3, &header(200, 20), 5, &a), None);
        assert_eq!(network_rate(5, &header(200, 5), 3, &a), None);
    }

    #[test]
    fn chain_work_is_read_and_subtracted_across_the_halves() {
        let hex = |hi: u128, lo: u128| format!("{hi:032x}{lo:032x}");
        let a = Work::parse(&hex(1, 5)).unwrap();
        let b = Work::parse(&hex(0, u128::MAX - 2)).unwrap();
        // 2^128 + 5 − (2^128 − 3) = 8, across the carry.
        assert_eq!(a.since(b), Some(8));
        assert_eq!(b.since(a), None);
        // Too large for 128 bits: saturates.
        let huge = Work::parse(&hex(2, 0)).unwrap();
        assert_eq!(huge.since(Work::default()), Some(u128::MAX));
        assert_eq!(Work::parse("12"), None);
        assert_eq!(Work::parse(&"z".repeat(64)), None);
    }

    #[test]
    fn the_launch_period_counts_down_to_the_first_paid_block() {
        let l = launch(Network::Main, 0).unwrap();
        assert_eq!((l.last_free_height, l.first_paid_height), (4_320, 4_321));
        assert_eq!(l.blocks_left, 4_320);
        assert_eq!(l.seconds_left, 4_321 * 60);
        let l = launch(Network::Main, 4_000).unwrap();
        assert_eq!((l.blocks_left, l.seconds_left), (320, 321 * 60));
        // At 4,320 the next block pays.
        let l = launch(Network::Main, 4_320).unwrap();
        assert_eq!((l.blocks_left, l.seconds_left), (0, 60));
        let l = launch(Network::Main, 9_000).unwrap();
        assert_eq!((l.blocks_left, l.seconds_left), (0, 0));
        assert_eq!(launch(Network::Devnet, 10), None);
    }

    /// The rules above are the consensus parameters'. The desktop app is its own workspace and
    /// does not link `ltr-consensus`, so this reads the source of the parameters.
    #[test]
    fn the_rules_are_the_consensus_parameters() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../crates/ltr-consensus/src/params.rs");
        let Ok(text) = std::fs::read_to_string(&path) else {
            // A source tree without the repository around it (a packaged copy): nothing to read.
            return;
        };
        let section = |from: &str, to: &str| {
            let a = text.find(from).expect(from);
            let b = text[a..].find(to).expect(to) + a;
            text[a..b].to_owned()
        };
        let value = |section: &str, name: &str| -> u64 {
            let at = section
                .find(&format!("{name}: "))
                .unwrap_or_else(|| panic!("{name}"));
            let rest = &section[at + name.len() + 2..];
            let digits: String = rest
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '_')
                .filter(char::is_ascii_digit)
                .collect();
            digits.parse().unwrap()
        };
        for (network, from, to) in [
            (
                Network::Main,
                "Network::Main => NetDef {",
                "Network::Devnet => NetDef {",
            ),
            (
                Network::Devnet,
                "Network::Devnet => NetDef {",
                "Network::Regtest => NetDef {",
            ),
            (
                Network::Regtest,
                "Network::Regtest => NetDef {",
                "minimum_chain_work: [0; 4],\n        },\n    }",
            ),
        ] {
            let s = section(from, to);
            let r = rules(network);
            assert_eq!(r.block_seconds, value(&s, "spacing"), "{network:?} spacing");
            assert_eq!(
                r.last_free_height,
                value(&s, "launch_free_blocks"),
                "{network:?} launch_free_blocks"
            );
            assert_eq!(
                r.maturity,
                value(&s, "coinbase_maturity"),
                "{network:?} maturity"
            );
        }
    }
}
