//! The mining core as the app uses it, in one place.
//!
//! Everything the app knows about the mining core (the crate `ltr-light-miner`) is here: its configuration, its
//! state and its status, and the things it can be asked (start, status, set the threads, pause and resume, stop).
//! The rest of the app speaks these types and the [`Core`] trait only, so the controller ([`crate::controller`]) is
//! tested on the host against a fake core of its own. The real one is [`Light`], the crate `ltr-light-miner` behind
//! [`Core`].

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use ltr_primitives::Network;
use serde::Serialize;

/// How many blocks a mined reward waits before it can be spent on `network`: the consensus value, the same one a
/// running core reports in [`Status::maturity_blocks`], for the screens that show it before any core runs.
pub fn maturity_blocks(network: Network) -> u32 {
    ltr_consensus::params(network).coinbase_maturity
}

/// How the mining core holds the RandomX data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// The 256 MiB cache: every hash is computed from it (slow, any phone).
    Light,
    /// The 2 GiB dataset: several times the hash rate (a phone with 8 GB of memory).
    Fast,
}

/// What the core is told when it starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// The network it mines on.
    pub network: Network,
    /// Where the rewards go: an address of that network (`lt1...` on main, `tlt1...` on the test network).
    pub payout_address: String,
    /// How many threads hash.
    pub threads: u32,
    /// Light or fast.
    pub mode: Mode,
    /// Where it keeps its files.
    pub data_dir: PathBuf,
    /// Connect to these peers only (the emulator test's regtest node); none: the network's own seeds.
    pub peers_override: Option<Vec<SocketAddr>>,
}

/// What the core is doing.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum State {
    /// Starting up.
    Starting,
    /// Reading the headers of the chain.
    SyncingHeaders {
        /// The header height reached.
        height: u32,
        /// The height the peers report.
        target: u32,
    },
    /// Hashing.
    Mining,
    /// Held by the app (see [`crate::controller::Pause`]).
    Paused,
    /// The phone's clock is off the network's, so nothing is hashed until it is set.
    ClockWrong {
        /// The phone's clock minus the network's, in seconds (above 0: ahead).
        offset_secs: i64,
    },
    /// Stopped by a failure.
    Error {
        /// What failed, in English.
        message: String,
    },
}

/// Where a block this phone found is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FoundState {
    /// Sent to the peers, not yet seen in the chain.
    Sent,
    /// In the chain.
    InChain,
    /// Another block took its place.
    Lost,
}

/// A block this phone found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Found {
    /// Its height.
    pub height: u32,
    /// Its hash, 64 lower-case hex digits.
    pub hash: String,
    /// Where it is.
    pub state: FoundState,
}

/// The rewards' start, which the core reads from the network's rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Launch {
    /// The last height whose block pays no reward.
    pub last_free_height: u32,
    /// The first height whose block pays one.
    pub first_paid_height: u32,
    /// How many blocks until then.
    pub blocks_left: u32,
}

/// What the core reports.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Status {
    /// What it is doing.
    pub state: State,
    /// This phone's hash rate.
    pub hashrate_hs: f64,
    /// The network's, when it is known.
    pub network_hashrate_hs: Option<f64>,
    /// The chain's height, when it is known.
    pub height: Option<u32>,
    /// How many peers it is connected to.
    pub peers: u32,
    /// The blocks this phone found.
    pub found: Vec<Found>,
    /// The rewards' start.
    pub launch: Option<Launch>,
    /// How many blocks after a block its reward can be spent.
    pub maturity_blocks: u32,
}

/// A running mining core.
pub trait Core: Send + Sync {
    /// What it reports now.
    fn status(&self) -> Status;
    /// Hash with `n` threads from now on.
    fn set_threads(&self, n: u32);
    /// Stop hashing and keep everything else (the phone is hot, or not charging).
    fn pause(&self);
    /// Hash again.
    fn resume(&self);
    /// End: the threads and the connections close before this returns.
    fn stop(&self);
}

/// Start the mining core. The core checks the payout address itself when it starts (its own check is the last word on
/// it), and a bad one is an error here.
pub fn start(config: &Config) -> Result<Arc<dyn Core>, String> {
    let core = ltr_light_miner::Miner::start(to_core(config)).map_err(|e| e.to_string())?;
    Ok(Arc::new(Light(core)))
}

/// The real core: `ltr-light-miner`'s [`ltr_light_miner::Miner`].
struct Light(ltr_light_miner::Miner);

impl Core for Light {
    fn status(&self) -> Status {
        from_core(self.0.status())
    }
    fn set_threads(&self, n: u32) {
        self.0.set_threads(n as usize);
    }
    fn pause(&self) {
        self.0.pause();
    }
    fn resume(&self) {
        self.0.resume();
    }
    fn stop(&self) {
        self.0.stop();
    }
}

fn to_core(c: &Config) -> ltr_light_miner::Config {
    ltr_light_miner::Config {
        network: c.network,
        payout_address: c.payout_address.clone(),
        threads: c.threads as usize,
        mode: match c.mode {
            Mode::Light => ltr_light_miner::Mode::Light,
            Mode::Fast => ltr_light_miner::Mode::Fast,
        },
        data_dir: c.data_dir.clone(),
        peers_override: c.peers_override.clone(),
    }
}

fn from_core(s: ltr_light_miner::Status) -> Status {
    use ltr_light_miner as core;
    Status {
        state: match s.state {
            core::State::Starting => State::Starting,
            core::State::SyncingHeaders { height, target } => {
                State::SyncingHeaders { height, target }
            }
            core::State::Mining => State::Mining,
            core::State::Paused => State::Paused,
            core::State::ClockWrong { offset_secs } => State::ClockWrong { offset_secs },
            core::State::Error(message) => State::Error { message },
        },
        hashrate_hs: s.hashrate_hs,
        network_hashrate_hs: s.network_hashrate_hs,
        height: s.height,
        peers: u32::try_from(s.peers).unwrap_or(u32::MAX),
        found: s
            .found
            .into_iter()
            .map(|f| Found {
                height: f.height,
                hash: f.hash,
                state: match f.state {
                    core::FoundState::Sent => FoundState::Sent,
                    core::FoundState::InChain => FoundState::InChain,
                    core::FoundState::Lost => FoundState::Lost,
                },
            })
            .collect(),
        launch: s.launch.map(|l| Launch {
            last_free_height: l.last_free_height,
            first_paid_height: l.first_paid_height,
            blocks_left: l.blocks_left,
        }),
        maturity_blocks: s.maturity_blocks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cores_status_is_the_apps_status() {
        let s = from_core(ltr_light_miner::Status {
            state: ltr_light_miner::State::SyncingHeaders {
                height: 5,
                target: 9,
            },
            hashrate_hs: 12.5,
            network_hashrate_hs: Some(1_000.0),
            height: Some(5),
            peers: 3,
            threads: 2,
            found: vec![ltr_light_miner::Found {
                height: 4,
                hash: "ab".repeat(32),
                state: ltr_light_miner::FoundState::Lost,
                found_at: 1,
            }],
            launch: Some(ltr_light_miner::Launch {
                last_free_height: 4_320,
                first_paid_height: 4_321,
                blocks_left: 10,
            }),
            maturity_blocks: 1_000,
        });
        assert_eq!(
            s.state,
            State::SyncingHeaders {
                height: 5,
                target: 9
            }
        );
        assert_eq!(s.peers, 3);
        assert_eq!(s.found[0].state, FoundState::Lost);
        assert_eq!(s.found[0].hash.len(), 64);
        assert_eq!(s.launch.map(|l| l.blocks_left), Some(10));
        assert_eq!(s.maturity_blocks, 1_000);
    }

    #[test]
    fn a_stop_is_an_error_state_with_its_message() {
        let s = from_core(ltr_light_miner::Status {
            state: ltr_light_miner::State::Error("stopped".into()),
            hashrate_hs: 0.0,
            network_hashrate_hs: None,
            height: None,
            peers: 0,
            threads: 1,
            found: vec![],
            launch: None,
            maturity_blocks: 100,
        });
        assert_eq!(
            s.state,
            State::Error {
                message: "stopped".into()
            }
        );
    }

    #[test]
    fn a_wrong_clock_keeps_its_offset() {
        let s = from_core(ltr_light_miner::Status {
            state: ltr_light_miner::State::ClockWrong { offset_secs: 9_000 },
            hashrate_hs: 0.0,
            network_hashrate_hs: None,
            height: None,
            peers: 2,
            threads: 1,
            found: vec![],
            launch: None,
            maturity_blocks: 100,
        });
        assert_eq!(s.state, State::ClockWrong { offset_secs: 9_000 });
    }

    #[test]
    fn the_config_goes_to_the_core_as_it_is() {
        let c = to_core(&Config {
            network: Network::Devnet,
            payout_address: "tlt1x".into(),
            threads: 3,
            mode: Mode::Fast,
            data_dir: "/d".into(),
            peers_override: None,
        });
        assert_eq!(c.network, Network::Devnet);
        assert_eq!(c.threads, 3);
        assert_eq!(c.mode, ltr_light_miner::Mode::Fast);
    }

    #[test]
    fn a_bad_address_is_refused_by_the_core_at_start() {
        let dir = tempfile::tempdir().unwrap();
        let r = start(&Config {
            network: Network::Main,
            payout_address: "not an address".into(),
            threads: 1,
            mode: Mode::Light,
            data_dir: dir.path().to_path_buf(),
            peers_override: None,
        });
        assert!(r.is_err());
    }
}
