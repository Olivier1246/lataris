//! The miner's one state: the settings, the core when it runs, and why it is held.
//!
//! The page asks it for a [`Snapshot`] and saves settings through it; the foreground service (Kotlin, through the
//! calls of [`crate::native`]) starts and ends the core and says when the phone's conditions hold it (not charging,
//! too hot, battery saver). The conditions' rules are the service's ([`MiningRules.kt`]); what this module keeps is
//! their result, so the page can say why the miner waits.
//!
//! On Android there is one controller, in the miner's own process (`:miner`, created by [`crate::native::init`] without
//! Tauri), and it is the only writer of the settings file: every change, the page's (through [`crate::link`]) and the
//! service's, is applied under its lock and the file is written whole each time, so no change can be lost.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ltr_primitives::Network;
use serde::Serialize;

use crate::adapter::{Config, Core, Found, Launch, Mode, State, Status};
use crate::device::Facts;
use crate::settings::{self, AddressProblem, Limits, Settings};

/// Why the miner is held while the user has it on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Pause {
    /// "Only while charging" is on and the phone is not charging.
    NotCharging,
    /// The phone is warm: the system's thermal status is moderate or worse, or the battery is at 40 C or more.
    Hot,
    /// The phone's battery saver is on.
    BatterySaver,
}

impl Pause {
    /// The code the service passes (0 is no pause).
    pub const fn from_code(code: i32) -> Option<Self> {
        match code {
            1 => Some(Self::NotCharging),
            2 => Some(Self::Hot),
            3 => Some(Self::BatterySaver),
            _ => None,
        }
    }
}

/// What the page shows first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Not mining, and the user has not asked for it.
    Stopped,
    /// Asked for, and the core is starting.
    Starting,
    /// Reading the chain's headers.
    Syncing,
    /// Hashing.
    Mining,
    /// Held ([`Pause`]).
    Paused,
    /// The phone's clock is off the network's: nothing is hashed until it is set.
    ClockWrong,
    /// The core failed.
    Error,
}

/// The state of a header sync.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct SyncProgress {
    /// The header height reached.
    pub height: u32,
    /// The height the peers report.
    pub target: u32,
}

/// Everything the page shows.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Snapshot {
    /// The phase.
    pub phase: Phase,
    /// The header sync, while that is the phase.
    pub sync: Option<SyncProgress>,
    /// Why it is held, while it is.
    pub pause: Option<Pause>,
    /// What failed, in English, while the phase is an error.
    pub error: Option<String>,
    /// The user has mining on.
    pub wanted: bool,
    /// This phone's hash rate.
    pub hashrate_hs: f64,
    /// The network's.
    pub network_hashrate_hs: Option<f64>,
    /// The chain's height.
    pub height: Option<u32>,
    /// The peers.
    pub peers: u32,
    /// The blocks this phone found, newest first.
    pub found: Vec<Found>,
    /// Where the rewards start.
    pub launch: Option<Launch>,
    /// The blocks after which a reward can be spent.
    pub maturity_blocks: u32,
    /// With [`Phase::ClockWrong`]: the phone's clock minus the network's, in seconds (above 0: ahead).
    pub clock_offset_secs: Option<i64>,
    /// The settings.
    pub settings: Settings,
    /// What the phone allows.
    pub limits: Limits,
    /// The network the miner is on (`main`, `devnet`; `regtest` in the emulator test's build only).
    pub network: &'static str,
    /// The explorer's address on that network (none on regtest).
    pub explorer: Option<&'static str>,
    /// Whether the notification may be shown.
    pub notifications: bool,
    /// Whether the app may run in the background without battery optimisation (Settings, "Allow background use").
    pub background_allowed: bool,
}

/// Why the miner did not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    /// The address is missing or not usable.
    Address(AddressProblem),
    /// The core refused to start.
    Core(String),
}

impl StartError {
    /// The code [`crate::native`] gives the service.
    pub const fn code(&self) -> i32 {
        match self {
            Self::Address(_) => 1,
            Self::Core(_) => 2,
        }
    }
}

/// How a core is started: [`crate::adapter::start`], or another in tests.
pub type Starter = Box<dyn Fn(&Config) -> Result<Arc<dyn Core>, String> + Send + Sync>;

/// A network the miner is pinned to by an emulator test build: its name and its peers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pinned {
    /// The network.
    pub network: Network,
    /// The peers it connects to, and no others.
    pub peers: Vec<std::net::SocketAddr>,
}

struct Running {
    core: Arc<dyn Core>,
    config: Config,
}

struct Inner {
    settings: Settings,
    running: Option<Running>,
    pause: Option<Pause>,
    error: Option<String>,
    /// The newest service run that has spoken (see [`Controller::start_core_for`]); 0 before any.
    run: u64,
    /// Whether that run is still on (its service has not ended): a core is started for a live run only, so a settings
    /// change that restarts the core never leaves one running with no service.
    run_live: bool,
    /// The service has ended the core while the phone holds the miner ([`Controller::idle_for`]): a settings restart
    /// starts no core then (the service starts one when the wait is over).
    idle: bool,
}

impl Inner {
    /// Whether the service run `token` may act: a run older than one that has spoken is gone (its late calls change
    /// nothing); a newer one takes over and starts without its predecessor's pause.
    fn admit(&mut self, token: u64) -> bool {
        if token < self.run {
            return false;
        }
        if token > self.run {
            self.run = token;
            self.pause = None;
            self.run_live = false;
        }
        true
    }
}

/// The miner's state.
pub struct Controller {
    files: PathBuf,
    start: Starter,
    pinned: Option<Pinned>,
    facts: Mutex<Facts>,
    /// Whether `facts` were read from the phone (a failed read leaves them unknown, and nothing is fitted to them).
    facts_known: AtomicBool,
    inner: Mutex<Inner>,
}

/// The explorer of `network`.
pub const fn explorer(network: Network) -> Option<&'static str> {
    match network {
        Network::Main => Some("https://explorer.lataris.com"),
        Network::Devnet => Some("https://testnet-explorer.lataris.com"),
        Network::Regtest => None,
    }
}

/// The page of a block in the explorer: only for a hash of 64 lower-case hex digits.
pub fn block_url(network: Network, hash: &str) -> Option<String> {
    let valid = hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    valid
        .then(|| explorer(network).map(|base| format!("{base}/block/{hash}")))
        .flatten()
}

impl Controller {
    /// A controller over `files`, with the settings saved there. The phone's facts are not known yet: until
    /// [`Self::set_facts`] says what the phone allows, the settings are as saved.
    pub fn new(files: &Path, facts: Facts, start: Starter, pinned: Option<Pinned>) -> Self {
        Self {
            files: files.to_owned(),
            start,
            pinned,
            facts: Mutex::new(facts),
            facts_known: AtomicBool::new(true),
            inner: Mutex::new(Inner {
                settings: settings::load(files),
                running: None,
                pause: None,
                error: None,
                run: 0,
                run_live: false,
                idle: false,
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the phone is (asked of it at each start of the app). The saved settings are brought to what it allows:
    /// threads up to its big cores, no fast mode without the memory, and an address that does not suit the network
    /// (a hand-edited file) is dropped.
    pub fn set_facts(&self, facts: Facts) {
        *self.facts.lock().unwrap_or_else(PoisonError::into_inner) = facts;
        self.facts_known.store(true, Ordering::SeqCst);
        let mut inner = self.lock();
        let saved = inner.settings.clone();
        let network = self.network_of(&saved);
        // An address that does not belong is dropped, and the rest is fitted all the same.
        let fitted = saved
            .clone()
            .limited(facts.limits(), network)
            .or_else(|_| {
                Settings {
                    payout_address: String::new(),
                    ..saved.clone()
                }
                .limited(facts.limits(), network)
            })
            .unwrap_or_else(|_| saved.clone());
        if fitted != saved {
            inner.settings = fitted;
            if let Err(e) = self.keep(&inner.settings) {
                log::error!("{e}");
            }
        }
    }

    /// The phone's facts could not be read (yet): the settings are left as saved, never fitted to guesses and written
    /// back, until a read succeeds ([`Self::set_facts`]).
    pub fn facts_unread(&self) {
        self.facts_known.store(false, Ordering::SeqCst);
    }

    fn facts(&self) -> Facts {
        *self.facts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The limits now: the phone's, or while they are unknown the saved settings' own (so a page that saves meanwhile
    /// does not write reduced threads or no fast mode for good).
    fn limits(&self) -> Limits {
        if self.facts_known.load(Ordering::SeqCst) {
            return self.facts().limits();
        }
        let s = self.settings();
        Limits {
            max_threads: s.threads.max(self.facts().limits().max_threads),
            fast_allowed: s.fast_mode,
            ram_mb: 0,
        }
    }

    /// The network the miner is on: the emulator test build's, else the settings'.
    fn network_of(&self, settings: &Settings) -> Network {
        self.pinned
            .as_ref()
            .map_or_else(|| settings.network.network(), |p| p.network)
    }

    /// The settings now.
    pub fn settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    fn keep(&self, settings: &Settings) -> Result<(), String> {
        settings::save(&self.files, settings)
            .map_err(|e| format!("the settings could not be kept: {e}"))
    }

    /// The config a core starts with.
    fn config(&self, settings: &Settings) -> Config {
        Config {
            network: self.network_of(settings),
            payout_address: settings.payout_address.clone(),
            threads: settings.threads,
            mode: if settings.fast_mode {
                Mode::Fast
            } else {
                Mode::Light
            },
            data_dir: self
                .files
                .join("miner")
                .join(self.network_of(settings).name()),
            peers_override: self.pinned.as_ref().map(|p| p.peers.clone()),
        }
    }

    /// Whether the settings can start a miner: an address that suits the network.
    fn startable(&self, settings: &Settings) -> Result<(), AddressProblem> {
        settings::check_address(&settings.payout_address, self.network_of(settings)).map(|_| ())
    }

    /// The user turns mining on: check that it can start and keep the choice. The service starts the core.
    pub fn want(&self) -> Result<(), StartError> {
        let mut inner = self.lock();
        self.startable(&inner.settings)
            .map_err(StartError::Address)?;
        inner.settings.mining_on = true;
        inner.settings.resume_allowed = true;
        inner.settings.gave_up = false;
        inner.error = None;
        self.keep(&inner.settings).map_err(StartError::Core)
    }

    /// The user turns mining off (the page's Stop, or the notification's): the choice is kept off, and nothing may
    /// bring it back unattended.
    pub fn unwant(&self) {
        let mut inner = self.lock();
        inner.settings.mining_on = false;
        inner.settings.resume_allowed = false;
        if let Err(e) = self.keep(&inner.settings) {
            log::error!("{e}");
        }
    }

    /// The app was opened with mining on, and the window starts the service: the person has seen it mine in this
    /// version, so it may come back unattended from now on. Nothing changes with mining off.
    pub fn attend(&self) {
        let mut inner = self.lock();
        if inner.settings.mining_on && !inner.settings.resume_allowed {
            inner.settings.resume_allowed = true;
            if let Err(e) = self.keep(&inner.settings) {
                log::error!("{e}");
            }
        }
    }

    /// Whether the miner may come back by itself (a reboot, an update, Android ending its process): mining is on, and
    /// the person started it or opened the app since (see [`Settings::resume_allowed`]).
    pub fn may_resume_unattended(&self) -> bool {
        let s = &self.lock().settings;
        s.mining_on && s.resume_allowed
    }

    /// The miner's process kept ending unexpectedly: mining is turned off (kept off), the page says why until the next
    /// Start, and the core of any run ends.
    pub fn give_up(&self) {
        {
            let mut inner = self.lock();
            inner.settings.mining_on = false;
            inner.settings.resume_allowed = false;
            inner.settings.gave_up = true;
            inner.run_live = false;
            if let Err(e) = self.keep(&inner.settings) {
                log::error!("{e}");
            }
        }
        self.stop_core();
    }

    /// Start the core with the settings (the service, on its own thread). Starting a running one is a no-op.
    pub fn start_core(&self) -> Result<(), StartError> {
        self.start_core_as(None)
    }

    /// [`Self::start_core`] for the service run `token` (the service counts its runs up from 1): a run that a newer
    /// one has replaced starts nothing, and a core that finishes starting after that is stopped again.
    pub fn start_core_for(&self, token: u64) -> Result<(), StartError> {
        self.start_core_as(Some(token))
    }

    fn start_core_as(&self, token: Option<u64>) -> Result<(), StartError> {
        self.start_core_with(token.map(|t| (t, true)))
    }

    /// Start a core. `run`: the service run it is for and whether the service itself asks (which makes the run live);
    /// a restart for new settings names the current run without making it live, and starts nothing for a run that has
    /// ended or with mining off. A core that finishes starting when it is no longer wanted (a newer run, the run ended,
    /// mining off, or another core started meanwhile) is stopped again: no core is ever left without its service.
    fn start_core_with(&self, run: Option<(u64, bool)>) -> Result<(), StartError> {
        let config = {
            let mut inner = self.lock();
            if let Some((t, by_service)) = run {
                if by_service {
                    // Mining off (a Stop that came first): the service ends without a core.
                    if !inner.admit(t) || !inner.settings.mining_on {
                        return Ok(());
                    }
                    inner.run_live = true;
                    inner.idle = false;
                } else if t != inner.run
                    || !inner.run_live
                    || inner.idle
                    || !inner.settings.mining_on
                {
                    return Ok(());
                }
            }
            if inner.running.is_some() {
                return Ok(());
            }
            self.startable(&inner.settings)
                .map_err(StartError::Address)?;
            inner.error = None;
            self.config(&inner.settings)
        };
        // Starting takes a while (the core opens its files): not under the lock, so the page still gets its snapshots.
        // (The line below is how the emulator test sees that no core runs while the phone holds the miner.)
        log::info!(
            "the mining core starts ({:?} mode, {} threads, RandomX)",
            config.mode,
            config.threads
        );
        let started = (self.start)(&config);
        let mut inner = self.lock();
        let unwanted = inner.running.is_some()
            || run.is_some_and(|(t, _)| {
                t != inner.run || !inner.run_live || inner.idle || !inner.settings.mining_on
            });
        if unwanted {
            // Another core started meanwhile, a newer run took over, the run ended, or mining was turned off.
            drop(inner);
            if let Ok(core) = started {
                core.stop();
            }
            return Ok(());
        }
        match started {
            Ok(core) => {
                if inner.pause.is_some() {
                    core.pause();
                }
                inner.running = Some(Running { core, config });
                Ok(())
            }
            Err(e) => {
                log::error!("the miner could not start: {e}");
                inner.error = Some(e.clone());
                Err(StartError::Core(e))
            }
        }
    }

    /// End the core, if one runs, and forget why the phone held it: a run that ends takes its pause with it, so the
    /// next run (the service reads the phone again at its start) never begins with an earlier run's reason.
    pub fn stop_core(&self) {
        self.drop_core();
        self.lock().pause = None;
    }

    /// End the core, if one runs, keeping the phone's pause (a core that starts again with new settings starts held
    /// if the phone still holds the miner).
    fn drop_core(&self) {
        let running = self.lock().running.take();
        if let Some(r) = running {
            log::info!("the mining core ends");
            r.core.stop();
        }
    }

    /// End the core of the service run `token`: a run that a newer one has replaced (its service ends late, after a
    /// quick Stop and Start) stops nothing. `by_user`: the person's Stop (the notification's, or the page's through
    /// the service), which wins over the run check: mining is turned off and kept off at once, and whatever core runs
    /// ends, whichever run it belongs to.
    pub fn stop_for(&self, token: u64, by_user: bool) {
        if by_user {
            self.unwant();
            let mut inner = self.lock();
            let _ = inner.admit(token);
            inner.run_live = false;
        } else {
            let mut inner = self.lock();
            if !inner.admit(token) {
                return;
            }
            if token == inner.run {
                inner.run_live = false;
            }
        }
        // A core that failed for good keeps its reason for the page: ended, it would show "stopped" instead.
        let failure = {
            let core = self.lock().running.as_ref().map(|r| Arc::clone(&r.core));
            core.and_then(|c| match c.status().state {
                State::Error { message } => Some(message),
                _ => None,
            })
        };
        self.stop_core();
        if let Some(message) = failure {
            self.lock().error = Some(message);
        }
    }

    /// The phone holds the miner of the service run `token` for a while (not charging, battery saver, or heat for
    /// minutes): its core ends, to follow the network and hash nothing while it waits, and starts again when the wait is
    /// over. Mining stays on and the pause is kept, so the page and the notification still say why it waits.
    pub fn idle_for(&self, token: u64) {
        {
            let mut inner = self.lock();
            if !inner.admit(token) {
                return;
            }
            // A settings restart that is starting a core now stops it when it finishes.
            inner.idle = true;
        }
        self.drop_core();
    }

    /// [`Self::set_pause`] from the service run `token`; a replaced run changes nothing, and a new run starts with
    /// no pause.
    pub fn set_pause_for(&self, token: u64, pause: Option<Pause>) {
        if self.lock().admit(token) {
            self.set_pause(pause);
        }
    }

    /// The service says why the phone holds the miner (`None`: it does not).
    pub fn set_pause(&self, pause: Option<Pause>) {
        let core = {
            let mut inner = self.lock();
            if inner.pause == pause {
                return;
            }
            inner.pause = pause;
            inner.running.as_ref().map(|r| Arc::clone(&r.core))
        };
        if let Some(core) = core {
            if pause.is_some() {
                core.pause();
            } else {
                core.resume();
            }
        }
    }

    /// Save new settings from the page: as the phone allows them, kept, and applied to a core that runs (the threads
    /// at once; a new address, network or mode by starting the core again).
    pub fn save_settings(&self, new: Settings) -> Result<Snapshot, AddressProblem> {
        let limits = self.limits();
        let network = self.network_of(&new);
        let mut new = new.limited(limits, network)?;
        {
            let mut inner = self.lock();
            // Whether mining is on is not the page's to set here (the start and stop commands do).
            new.mining_on = inner.settings.mining_on;
            new.resume_allowed = inner.settings.resume_allowed;
            new.gave_up = inner.settings.gave_up;
            inner.settings = new.clone();
            if let Err(e) = self.keep(&inner.settings) {
                inner.error = Some(e);
            }
        }
        self.apply(&new);
        Ok(self.snapshot())
    }

    /// Bring a running core to `settings`.
    fn apply(&self, settings: &Settings) {
        let wanted = self.config(settings);
        let (core, same_but_threads) = {
            let inner = self.lock();
            match &inner.running {
                None => return,
                Some(r) => (
                    Arc::clone(&r.core),
                    Config {
                        threads: r.config.threads,
                        ..wanted.clone()
                    } == r.config,
                ),
            }
        };
        if same_but_threads {
            core.set_threads(wanted.threads);
            let mut inner = self.lock();
            if let Some(r) = inner.running.as_mut() {
                r.config.threads = wanted.threads;
            }
            return;
        }
        // A new address, network or mode: the core starts again, for the service run that owns it (none with no live
        // run or with mining off). An address that does not suit the network leaves the core stopped, and the page
        // says so.
        self.drop_core();
        let run = {
            let inner = self.lock();
            (inner.run != 0).then_some((inner.run, false))
        };
        if self.lock().settings.mining_on
            && let Err(e) = self.start_core_with(run)
        {
            log::warn!("the miner did not start again with the new settings: {e:?}");
        }
    }

    /// The page's state.
    pub fn snapshot(&self) -> Snapshot {
        let (settings, core, pause, error) = {
            let inner = self.lock();
            (
                inner.settings.clone(),
                inner.running.as_ref().map(|r| Arc::clone(&r.core)),
                inner.pause,
                inner.error.clone(),
            )
        };
        let facts = self.facts();
        let status = core.as_ref().map(|c| c.status());
        let network = self.network_of(&settings);
        let wanted = settings.mining_on;
        let (phase, sync, error) = phase_of(status.as_ref(), wanted, pause, error);
        let clock_offset_secs = match status.as_ref().map(|s| &s.state) {
            Some(State::ClockWrong { offset_secs }) if phase == Phase::ClockWrong => {
                Some(*offset_secs)
            }
            _ => None,
        };
        let status = status.unwrap_or_else(|| Status {
            state: State::Starting,
            hashrate_hs: 0.0,
            network_hashrate_hs: None,
            height: None,
            peers: 0,
            found: Vec::new(),
            launch: None,
            // No core yet: the consensus value of the network all the same, never 0.
            maturity_blocks: crate::adapter::maturity_blocks(network),
        });
        let mut found = status.found;
        found.sort_by_key(|f| std::cmp::Reverse(f.height));
        Snapshot {
            phase,
            sync,
            pause: pause.filter(|_| phase == Phase::Paused),
            error,
            wanted,
            hashrate_hs: if matches!(phase, Phase::Mining) {
                status.hashrate_hs
            } else {
                0.0
            },
            network_hashrate_hs: status.network_hashrate_hs,
            height: status.height,
            peers: status.peers,
            found,
            launch: status.launch,
            maturity_blocks: status.maturity_blocks,
            clock_offset_secs,
            settings,
            limits: self.limits(),
            network: crate::network_id(network),
            explorer: explorer(network),
            notifications: facts.notifications,
            background_allowed: facts.background_allowed,
        }
    }

    /// The page of `hash` in the explorer of the network the miner is on.
    pub fn block_url(&self, hash: &str) -> Option<String> {
        let settings = self.settings();
        block_url(self.network_of(&settings), hash)
    }

    /// For the notification: the phase's code and the hash rate.
    pub fn brief(&self) -> (i32, f64) {
        let s = self.snapshot();
        let code = match s.phase {
            Phase::Stopped => 0,
            Phase::Starting => 1,
            Phase::Syncing => 2,
            Phase::Mining => 3,
            Phase::Paused => 4,
            Phase::Error => 5,
            Phase::ClockWrong => 6,
        };
        (code, s.hashrate_hs)
    }

    /// Whether the miner holds while the phone is not charging.
    pub fn charging_only(&self) -> bool {
        self.lock().settings.charging_only
    }

    /// Whether the user has mining on.
    pub fn wanted(&self) -> bool {
        self.lock().settings.mining_on
    }
}

/// The phase the page shows, from the core's status (none: no core runs).
fn phase_of(
    status: Option<&Status>,
    wanted: bool,
    pause: Option<Pause>,
    error: Option<String>,
) -> (Phase, Option<SyncProgress>, Option<String>) {
    let Some(status) = status else {
        return match error {
            Some(e) => (Phase::Error, None, Some(e)),
            // Waiting with no core (the service ends it while the phone holds it): still "waiting", and why.
            None if wanted && pause.is_some() => (Phase::Paused, None, None),
            None if wanted => (Phase::Starting, None, None),
            None => (Phase::Stopped, None, None),
        };
    };
    match &status.state {
        State::Error { message } => (Phase::Error, None, Some(message.clone())),
        _ if pause.is_some() => (Phase::Paused, None, None),
        State::Starting => (Phase::Starting, None, None),
        State::SyncingHeaders { height, target } => (
            Phase::Syncing,
            Some(SyncProgress {
                height: *height,
                target: *target,
            }),
            None,
        ),
        State::Mining => (Phase::Mining, None, None),
        State::Paused => (Phase::Paused, None, None),
        State::ClockWrong { .. } => (Phase::ClockWrong, None, None),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;
    use crate::adapter::FoundState;

    const MAIN: &str = "lt1pqqqsyqcyq5rqwzqfpg9scrgwpugpzysnzs23v9ccrydpk8qarc0s3um0hy";
    const TESTNET: &str = "tlt1zqqqsyqcyq5rqwzqfpg9scrgwpugpzysnzs23v9ccrydpk8qarc0sccs8gq";

    /// A core whose state the test sets, counting what it is asked.
    #[derive(Default)]
    struct Fake {
        state: Mutex<Option<State>>,
        threads: AtomicU32,
        pauses: AtomicU32,
        resumes: AtomicU32,
        stops: AtomicU32,
    }
    impl Core for Fake {
        fn status(&self) -> Status {
            Status {
                state: self.state.lock().unwrap().clone().unwrap_or(State::Mining),
                hashrate_hs: 60.0,
                network_hashrate_hs: Some(6_000.0),
                height: Some(10),
                peers: 2,
                found: vec![
                    Found {
                        height: 3,
                        hash: "00".repeat(32),
                        state: FoundState::Sent,
                    },
                    Found {
                        height: 7,
                        hash: "11".repeat(32),
                        state: FoundState::InChain,
                    },
                ],
                launch: None,
                maturity_blocks: 1_000,
            }
        }
        fn set_threads(&self, n: u32) {
            self.threads.store(n, Ordering::SeqCst);
        }
        fn pause(&self) {
            self.pauses.fetch_add(1, Ordering::SeqCst);
        }
        fn resume(&self) {
            self.resumes.fetch_add(1, Ordering::SeqCst);
        }
        fn stop(&self) {
            self.stops.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// The cores started so far, each with the config it was given.
    type Started = Arc<Mutex<Vec<(Config, Arc<Fake>)>>>;

    struct Rig {
        c: Controller,
        cores: Started,
        _dir: tempfile::TempDir,
    }

    fn rig(refuse: bool) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let cores: Started = Arc::default();
        let log = Arc::clone(&cores);
        let start: Starter = Box::new(move |config| {
            if refuse {
                return Err("no room".into());
            }
            let core = Arc::new(Fake::default());
            log.lock()
                .unwrap()
                .push((config.clone(), Arc::clone(&core)));
            Ok(core)
        });
        let facts = Facts {
            big_cores: 4,
            ram_mb: 4_000,
            notifications: true,
            background_allowed: false,
        };
        Rig {
            c: Controller::new(dir.path(), facts, start, None),
            cores,
            _dir: dir,
        }
    }

    fn with_address(r: &Rig) {
        let s = Settings {
            payout_address: MAIN.into(),
            ..r.c.settings()
        };
        r.c.save_settings(s).unwrap();
    }

    #[test]
    fn nothing_starts_without_an_address_that_suits_the_network() {
        let r = rig(false);
        assert_eq!(r.c.want(), Err(StartError::Address(AddressProblem::Empty)));
        assert!(!r.c.wanted());
        let s = Settings {
            payout_address: TESTNET.into(),
            ..r.c.settings()
        };
        assert_eq!(
            r.c.save_settings(s).unwrap_err(),
            AddressProblem::WrongNetwork
        );
        assert_eq!(
            r.c.start_core(),
            Err(StartError::Address(AddressProblem::Empty))
        );
        assert!(r.cores.lock().unwrap().is_empty());
    }

    #[test]
    fn a_new_install_is_stopped_and_turning_it_on_is_kept_until_it_is_turned_off() {
        let r = rig(false);
        with_address(&r);
        assert_eq!(r.c.snapshot().phase, Phase::Stopped);
        r.c.want().unwrap();
        assert_eq!(
            r.c.snapshot().phase,
            Phase::Starting,
            "asked for, the service starts it"
        );
        // The next start of the app reads it.
        let again = settings::load(&r.c.files);
        assert!(again.mining_on);
        r.c.start_core().unwrap();
        assert_eq!(r.c.snapshot().phase, Phase::Mining);
        r.c.unwant();
        r.c.stop_core();
        assert!(!settings::load(&r.c.files).mining_on);
        assert_eq!(r.c.snapshot().phase, Phase::Stopped);
        let cores = r.cores.lock().unwrap();
        assert_eq!(cores[0].1.stops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_core_gets_the_settings_and_a_second_start_changes_nothing() {
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.start_core().unwrap();
        r.c.start_core().unwrap();
        let cores = r.cores.lock().unwrap();
        assert_eq!(cores.len(), 1);
        let config = &cores[0].0;
        assert_eq!(config.network, Network::Main);
        assert_eq!(config.payout_address, MAIN);
        assert_eq!(config.threads, 2);
        assert_eq!(config.mode, Mode::Light);
        assert!(config.data_dir.ends_with("miner/main"));
        assert_eq!(config.peers_override, None);
    }

    #[test]
    fn the_phone_holding_the_miner_pauses_the_core_and_lets_it_go_again() {
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.start_core().unwrap();
        r.c.set_pause(Some(Pause::Hot));
        let s = r.c.snapshot();
        assert_eq!(s.phase, Phase::Paused);
        assert_eq!(s.pause, Some(Pause::Hot));
        assert_eq!(s.hashrate_hs, 0.0);
        // The same reason again is not a second pause.
        r.c.set_pause(Some(Pause::Hot));
        r.c.set_pause(None);
        let core = Arc::clone(&r.cores.lock().unwrap()[0].1);
        assert_eq!(core.pauses.load(Ordering::SeqCst), 1);
        assert_eq!(core.resumes.load(Ordering::SeqCst), 1);
        assert_eq!(r.c.snapshot().phase, Phase::Mining);
    }

    #[test]
    fn a_core_that_starts_while_the_phone_holds_it_starts_paused() {
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.set_pause(Some(Pause::NotCharging));
        r.c.start_core().unwrap();
        let core = Arc::clone(&r.cores.lock().unwrap()[0].1);
        assert_eq!(core.pauses.load(Ordering::SeqCst), 1);
        assert_eq!(r.c.snapshot().pause, Some(Pause::NotCharging));
    }

    #[test]
    fn the_first_screen_knows_how_long_a_reward_waits_before_any_core_runs() {
        let r = rig(false);
        let s = r.c.snapshot();
        assert_eq!(s.phase, Phase::Stopped);
        assert_eq!(s.maturity_blocks, 1_000, "main");
        assert_eq!(
            s.maturity_blocks,
            crate::adapter::maturity_blocks(Network::Main)
        );
        with_address(&r);
        let on_test = Settings {
            network: settings::NetworkId::Devnet,
            payout_address: TESTNET.into(),
            ..r.c.settings()
        };
        assert_eq!(
            r.c.save_settings(on_test).unwrap().maturity_blocks,
            100,
            "the test network"
        );
    }

    #[test]
    fn an_old_service_ending_late_stops_nothing_of_the_new_run() {
        let r = rig(false);
        with_address(&r);
        // Run 1 mines, the person stops and starts at once: run 2 starts its core before run 1's service has ended.
        r.c.want().unwrap();
        r.c.set_pause_for(1, None);
        r.c.start_core_for(1).unwrap();
        r.c.stop_core();
        r.c.want().unwrap();
        r.c.set_pause_for(2, None);
        r.c.start_core_for(2).unwrap();
        // Run 1's service ends now (a normal end, and a late word about heat): neither touches run 2.
        r.c.stop_for(1, false);
        r.c.set_pause_for(1, Some(Pause::Hot));
        assert!(r.c.wanted(), "a late end of run 1 keeps run 2 wanted");
        let s = r.c.snapshot();
        assert_eq!(s.phase, Phase::Mining);
        assert_eq!(s.pause, None);
        let cores = r.cores.lock().unwrap();
        assert_eq!(cores.len(), 2);
        assert_eq!(cores[1].1.stops.load(Ordering::SeqCst), 0);
        drop(cores);
        // Its own stop does stop it.
        r.c.stop_for(2, true);
        assert_eq!(r.c.snapshot().phase, Phase::Stopped);
        assert!(!r.c.wanted());
    }

    #[test]
    fn the_persons_stop_wins_over_the_run_check_so_a_newer_run_cannot_survive_it() {
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.start_core_for(2).unwrap();
        // The person's Stop arrives through a service run older than the one mining (or before its number is known).
        r.c.stop_for(1, true);
        assert!(!r.c.wanted());
        assert!(!settings::load(&r.c.files).mining_on, "kept off at once");
        assert_eq!(r.c.snapshot().phase, Phase::Stopped);
        assert_eq!(r.cores.lock().unwrap()[0].1.stops.load(Ordering::SeqCst), 1);
        // And run 2's service cannot start a core again with mining off.
        r.c.start_core_for(2).unwrap();
        assert_eq!(r.cores.lock().unwrap().len(), 1);
    }

    #[test]
    fn waiting_with_no_core_keeps_mining_on_and_says_why_and_the_core_comes_back_after() {
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.start_core_for(1).unwrap();
        r.c.set_pause_for(1, Some(Pause::NotCharging));
        r.c.idle_for(1);
        let s = r.c.snapshot();
        assert_eq!(
            (s.phase, s.pause, s.wanted),
            (Phase::Paused, Some(Pause::NotCharging), true)
        );
        assert_eq!(r.c.brief().0, 4, "the notification says it waits");
        assert!(settings::load(&r.c.files).mining_on, "mining_on untouched");
        assert_eq!(r.cores.lock().unwrap()[0].1.stops.load(Ordering::SeqCst), 1);
        // A late idle of an older run changes nothing; the charger again: a new core.
        r.c.set_pause_for(1, None);
        r.c.start_core_for(1).unwrap();
        assert_eq!(r.c.snapshot().phase, Phase::Mining);
        assert_eq!(r.cores.lock().unwrap().len(), 2);
    }

    #[test]
    fn an_unattended_resume_needs_a_start_or_an_open_app_in_this_version_and_a_stop_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(settings::FILE),
            format!(
                r#"{{"payout_address":"{MAIN}","network":"main","threads":2,"charging_only":true,"fast_mode":false,"mining_on":true}}"#
            ),
        )
        .unwrap();
        let c = Controller::new(
            dir.path(),
            Facts::default(),
            Box::new(|_| Err("x".into())),
            None,
        );
        assert!(c.wanted());
        assert!(!c.may_resume_unattended(), "0.1.1's file: never by itself");
        c.attend();
        assert!(c.may_resume_unattended(), "the app opened with mining on");
        assert!(settings::load(dir.path()).resume_allowed, "kept");
        c.unwant();
        assert!(!c.may_resume_unattended());
        c.attend();
        assert!(
            !c.may_resume_unattended(),
            "opening the app with mining off allows nothing"
        );
        c.want().unwrap();
        assert!(c.may_resume_unattended());
    }

    #[test]
    fn giving_up_after_repeated_crashes_turns_mining_off_says_why_and_a_start_clears_it() {
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.start_core_for(1).unwrap();
        r.c.give_up();
        let s = r.c.snapshot();
        assert!(!s.wanted && s.settings.gave_up);
        assert_eq!(s.phase, Phase::Stopped);
        let on_disk = settings::load(&r.c.files);
        assert!(!on_disk.mining_on && on_disk.gave_up && !on_disk.resume_allowed);
        // A save from the page keeps the controller's own flags.
        let saved =
            r.c.save_settings(Settings {
                gave_up: false,
                ..r.c.settings()
            })
            .unwrap();
        assert!(saved.settings.gave_up);
        r.c.want().unwrap();
        assert!(!r.c.snapshot().settings.gave_up);
    }

    #[test]
    fn a_save_never_leaves_a_core_with_no_service_or_with_mining_off() {
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.start_core_for(1).unwrap();
        // The service ended (its core with it), then a save with a new network arrives: no core starts.
        r.c.stop_for(1, false);
        let testnet = Settings {
            network: settings::NetworkId::Devnet,
            payout_address: TESTNET.into(),
            ..r.c.settings()
        };
        r.c.save_settings(testnet.clone()).unwrap();
        assert_eq!(r.cores.lock().unwrap().len(), 1, "no core for an ended run");
        // With a live run it restarts on the new network; with mining off it does not.
        r.c.start_core_for(2).unwrap();
        r.c.save_settings(Settings {
            network: settings::NetworkId::Main,
            payout_address: MAIN.into(),
            ..r.c.settings()
        })
        .unwrap();
        assert_eq!(r.cores.lock().unwrap().len(), 3);
        r.c.unwant();
        r.c.save_settings(testnet).unwrap();
        assert_eq!(
            r.cores.lock().unwrap().len(),
            3,
            "mining off: the core is not started again"
        );
    }

    #[test]
    fn a_save_that_restarts_the_core_while_the_service_ends_leaves_no_core() {
        let dir = tempfile::tempdir().unwrap();
        let cores: Started = Arc::default();
        let log = Arc::clone(&cores);
        let start: Starter = Box::new(move |config| {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let core = Arc::new(Fake::default());
            log.lock()
                .unwrap()
                .push((config.clone(), Arc::clone(&core)));
            Ok(core)
        });
        let c = Arc::new(Controller::new(dir.path(), Facts::host(), start, None));
        c.save_settings(Settings {
            payout_address: MAIN.into(),
            ..c.settings()
        })
        .unwrap();
        c.want().unwrap();
        c.start_core_for(1).unwrap();
        // A new network restarts the core (slowly); meanwhile the service ends.
        let saver = {
            let c = Arc::clone(&c);
            std::thread::spawn(move || {
                let s = Settings {
                    network: settings::NetworkId::Devnet,
                    payout_address: TESTNET.into(),
                    ..c.settings()
                };
                c.save_settings(s).unwrap();
            })
        };
        std::thread::sleep(std::time::Duration::from_millis(50));
        c.stop_for(1, false);
        saver.join().unwrap();
        let cores = cores.lock().unwrap();
        let running = cores
            .iter()
            .filter(|(_, k)| k.stops.load(Ordering::SeqCst) == 0)
            .count();
        assert_eq!(
            running,
            0,
            "no core runs once its service has ended ({} started)",
            cores.len()
        );
    }

    #[test]
    fn an_idle_while_a_settings_restart_is_starting_a_core_leaves_no_core() {
        let dir = tempfile::tempdir().unwrap();
        let cores: Started = Arc::default();
        let log = Arc::clone(&cores);
        let start: Starter = Box::new(move |config| {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let core = Arc::new(Fake::default());
            log.lock()
                .unwrap()
                .push((config.clone(), Arc::clone(&core)));
            Ok(core)
        });
        let c = Arc::new(Controller::new(dir.path(), Facts::host(), start, None));
        c.save_settings(Settings {
            payout_address: MAIN.into(),
            ..c.settings()
        })
        .unwrap();
        c.want().unwrap();
        c.start_core_for(1).unwrap();
        let saver = {
            let c = Arc::clone(&c);
            std::thread::spawn(move || {
                let s = Settings {
                    network: settings::NetworkId::Devnet,
                    payout_address: TESTNET.into(),
                    ..c.settings()
                };
                c.save_settings(s).unwrap();
            })
        };
        std::thread::sleep(std::time::Duration::from_millis(50));
        // The phone holds the miner: the service ends the core while the restart is starting one.
        c.set_pause_for(1, Some(Pause::NotCharging));
        c.idle_for(1);
        saver.join().unwrap();
        let cores = cores.lock().unwrap();
        let running = cores
            .iter()
            .filter(|(_, k)| k.stops.load(Ordering::SeqCst) == 0)
            .count();
        assert_eq!(running, 0, "the service thinks the core ended: none runs");
        drop(cores);
        // The wait is over: the service starts a core again, on the new network.
        c.set_pause_for(1, None);
        c.start_core_for(1).unwrap();
        assert_eq!(c.snapshot().phase, Phase::Mining);
        assert_eq!(c.snapshot().network, "devnet");
    }

    #[test]
    fn the_end_of_a_run_after_the_notifications_stop_does_not_undo_a_start_pressed_after_it() {
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.start_core_for(1).unwrap();
        // The notification's Stop: mining off at once (synchronously), the core's end posted for later.
        r.c.unwant();
        // The person presses Start right after it (a new run), then the posted end of run 1 arrives.
        r.c.want().unwrap();
        r.c.start_core_for(2).unwrap();
        r.c.stop_for(1, false);
        assert!(r.c.wanted(), "the Start pressed after the Stop holds");
        assert_eq!(r.c.snapshot().phase, Phase::Mining);
    }

    #[test]
    fn two_starts_at_once_never_leave_an_orphan_core() {
        let dir = tempfile::tempdir().unwrap();
        let cores: Started = Arc::default();
        let log = Arc::clone(&cores);
        let start: Starter = Box::new(move |config| {
            // Slow, so both starts are inside it at once.
            std::thread::sleep(std::time::Duration::from_millis(100));
            let core = Arc::new(Fake::default());
            log.lock()
                .unwrap()
                .push((config.clone(), Arc::clone(&core)));
            Ok(core)
        });
        let c = Arc::new(Controller::new(dir.path(), Facts::host(), start, None));
        c.save_settings(Settings {
            payout_address: MAIN.into(),
            ..c.settings()
        })
        .unwrap();
        c.want().unwrap();
        let a = {
            let c = Arc::clone(&c);
            std::thread::spawn(move || c.start_core_for(1))
        };
        let b = {
            let c = Arc::clone(&c);
            std::thread::spawn(move || c.start_core_for(1))
        };
        a.join().unwrap().unwrap();
        b.join().unwrap().unwrap();
        let cores = cores.lock().unwrap();
        let running = cores
            .iter()
            .filter(|(_, k)| k.stops.load(Ordering::SeqCst) == 0)
            .count();
        assert_eq!(
            running,
            1,
            "{} cores started, one runs, the other was stopped",
            cores.len()
        );
    }

    #[test]
    fn a_core_that_failed_for_good_ends_with_its_reason_kept_for_the_page() {
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.start_core_for(1).unwrap();
        let core = Arc::clone(&r.cores.lock().unwrap()[0].1);
        *core.state.lock().unwrap() = Some(State::Error {
            message: "no disk".into(),
        });
        // The service sees the failure and ends the run as the person's: mining off, the core ended.
        r.c.stop_for(1, true);
        assert_eq!(core.stops.load(Ordering::SeqCst), 1);
        let s = r.c.snapshot();
        assert_eq!(s.phase, Phase::Error);
        assert_eq!(s.error.as_deref(), Some("no disk"));
        assert!(!s.wanted);
        // A new start clears it.
        r.c.want().unwrap();
        assert_eq!(r.c.snapshot().phase, Phase::Starting);
    }

    #[test]
    fn a_new_run_starts_without_the_pause_of_the_run_before_it() {
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.set_pause_for(1, Some(Pause::NotCharging));
        r.c.start_core_for(1).unwrap();
        assert_eq!(r.c.snapshot().phase, Phase::Paused);
        // Run 2 never heard of it: its first word is "no reason".
        r.c.set_pause_for(2, None);
        assert_eq!(r.c.snapshot().pause, None);
    }

    #[test]
    fn a_failed_read_of_the_phones_facts_never_writes_reduced_settings_to_disk() {
        let dir = tempfile::tempdir().unwrap();
        settings::save(
            dir.path(),
            &Settings {
                payout_address: MAIN.into(),
                threads: 6,
                fast_mode: true,
                ..Settings::default()
            },
        )
        .unwrap();
        let c = Controller::new(
            dir.path(),
            Facts::default(),
            Box::new(|_| Err("x".into())),
            None,
        );
        // The read failed: the controller has only the default guess (two threads, no fast mode).
        c.facts_unread();
        let s = c.snapshot().settings;
        assert_eq!((s.threads, s.fast_mode), (6, true));
        // The page saves meanwhile (another change): what it chose is not cut down by the guess.
        let saved = c
            .save_settings(Settings {
                charging_only: false,
                ..c.settings()
            })
            .unwrap();
        assert_eq!(
            (saved.settings.threads, saved.settings.fast_mode),
            (6, true)
        );
        let on_disk = settings::load(dir.path());
        assert_eq!((on_disk.threads, on_disk.fast_mode), (6, true));
        // A later read that works fits them for real.
        c.set_facts(Facts {
            big_cores: 4,
            ram_mb: 3_000,
            notifications: true,
            background_allowed: false,
        });
        let on_disk = settings::load(dir.path());
        assert_eq!((on_disk.threads, on_disk.fast_mode), (4, false));
    }

    #[test]
    fn the_notification_fact_follows_a_new_read_after_the_person_allows_it() {
        let r = rig(false);
        let off = Facts {
            big_cores: 4,
            ram_mb: 4_000,
            notifications: false,
            background_allowed: false,
        };
        r.c.set_facts(off);
        assert!(
            !r.c.snapshot().notifications,
            "the page says the notification is off"
        );
        // The first Start asked, the person allowed: the read after the service started says so.
        r.c.set_facts(Facts {
            notifications: true,
            ..off
        });
        assert!(r.c.snapshot().notifications);
    }

    #[test]
    fn a_wrong_clock_is_a_phase_of_its_own_with_the_offset_and_a_code_for_the_service() {
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.start_core().unwrap();
        let core = Arc::clone(&r.cores.lock().unwrap()[0].1);
        *core.state.lock().unwrap() = Some(State::ClockWrong {
            offset_secs: -7_200,
        });
        let s = r.c.snapshot();
        assert_eq!(
            (s.phase, s.clock_offset_secs),
            (Phase::ClockWrong, Some(-7_200))
        );
        assert_eq!(s.hashrate_hs, 0.0);
        assert_eq!(
            r.c.brief().0,
            6,
            "not 1 to 3: the service holds no wake lock"
        );
        // Right again: no offset is kept.
        *core.state.lock().unwrap() = Some(State::Mining);
        assert_eq!(r.c.snapshot().clock_offset_secs, None);
    }

    #[test]
    fn a_pause_does_not_outlive_its_run() {
        // A run on an unplugged phone, stopped; the next run on the charger starts mining, not held.
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.set_pause(Some(Pause::NotCharging));
        r.c.start_core().unwrap();
        assert_eq!(r.c.snapshot().phase, Phase::Paused);
        r.c.stop_core();
        r.c.want().unwrap();
        r.c.start_core().unwrap();
        let s = r.c.snapshot();
        assert_eq!(s.pause, None);
        assert_eq!(s.phase, Phase::Mining);
        let cores = r.cores.lock().unwrap();
        assert_eq!(
            cores[1].1.pauses.load(Ordering::SeqCst),
            0,
            "the new core is not held"
        );
    }

    #[test]
    fn a_core_restarted_by_new_settings_keeps_the_phones_pause() {
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.set_pause(Some(Pause::Hot));
        r.c.start_core().unwrap();
        let s = Settings {
            network: settings::NetworkId::Devnet,
            payout_address: TESTNET.into(),
            ..r.c.settings()
        };
        r.c.save_settings(s).unwrap();
        let cores = r.cores.lock().unwrap();
        assert_eq!(cores.len(), 2, "a new network starts the core again");
        assert_eq!(cores[1].1.pauses.load(Ordering::SeqCst), 1);
        drop(cores);
        assert_eq!(r.c.snapshot().pause, Some(Pause::Hot));
    }

    #[test]
    fn threads_change_at_once_and_a_new_address_starts_the_core_again() {
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.start_core().unwrap();
        let core = Arc::clone(&r.cores.lock().unwrap()[0].1);
        r.c.save_settings(Settings {
            threads: 3,
            ..r.c.settings()
        })
        .unwrap();
        assert_eq!(core.threads.load(Ordering::SeqCst), 3);
        assert_eq!(r.cores.lock().unwrap().len(), 1, "no restart for threads");
        // A threads value above the big cores is the big cores.
        let s = r.c.save_settings(Settings {
            threads: 40,
            ..r.c.settings()
        });
        assert_eq!(s.unwrap().settings.threads, 4);
        // Another network: the core ends and a new one starts on it (its address must suit it).
        let s = Settings {
            network: settings::NetworkId::Devnet,
            payout_address: TESTNET.into(),
            ..r.c.settings()
        };
        r.c.save_settings(s).unwrap();
        assert_eq!(core.stops.load(Ordering::SeqCst), 1);
        let cores = r.cores.lock().unwrap();
        assert_eq!(cores.len(), 2);
        assert_eq!(cores[1].0.network, Network::Devnet);
        assert!(cores[1].0.data_dir.ends_with("miner/devnet"));
    }

    #[test]
    fn saving_the_settings_never_turns_mining_on_or_off() {
        let r = rig(false);
        with_address(&r);
        let s = Settings {
            mining_on: true,
            ..r.c.settings()
        };
        assert!(!r.c.save_settings(s).unwrap().settings.mining_on);
        r.c.want().unwrap();
        let s = Settings {
            mining_on: false,
            ..r.c.settings()
        };
        assert!(r.c.save_settings(s).unwrap().settings.mining_on);
    }

    #[test]
    fn a_core_that_cannot_start_is_an_error_the_page_can_show() {
        let r = rig(true);
        with_address(&r);
        r.c.want().unwrap();
        assert_eq!(r.c.start_core(), Err(StartError::Core("no room".into())));
        let s = r.c.snapshot();
        assert_eq!(s.phase, Phase::Error);
        assert_eq!(s.error.as_deref(), Some("no room"));
        assert_eq!(StartError::Core(String::new()).code(), 2);
    }

    #[test]
    fn the_core_reading_headers_is_syncing_and_its_failure_is_an_error() {
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.start_core().unwrap();
        let core = Arc::clone(&r.cores.lock().unwrap()[0].1);
        *core.state.lock().unwrap() = Some(State::SyncingHeaders {
            height: 5,
            target: 9,
        });
        let s = r.c.snapshot();
        assert_eq!(s.phase, Phase::Syncing);
        assert_eq!(
            s.sync,
            Some(SyncProgress {
                height: 5,
                target: 9
            })
        );
        assert_eq!(s.hashrate_hs, 0.0, "no rate is shown while not hashing");
        *core.state.lock().unwrap() = Some(State::Error {
            message: "no peers".into(),
        });
        let s = r.c.snapshot();
        assert_eq!(
            (s.phase, s.error.as_deref()),
            (Phase::Error, Some("no peers"))
        );
    }

    #[test]
    fn found_blocks_are_listed_newest_first() {
        let r = rig(false);
        with_address(&r);
        r.c.want().unwrap();
        r.c.start_core().unwrap();
        let heights: Vec<u32> = r.c.snapshot().found.iter().map(|f| f.height).collect();
        assert_eq!(heights, [7, 3]);
    }

    #[test]
    fn a_block_opens_in_the_explorer_of_its_network_by_a_valid_hash_only() {
        let hash = "ab".repeat(32);
        assert_eq!(
            block_url(Network::Main, &hash).unwrap(),
            format!("https://explorer.lataris.com/block/{hash}")
        );
        assert_eq!(
            block_url(Network::Devnet, &hash).unwrap(),
            format!("https://testnet-explorer.lataris.com/block/{hash}")
        );
        assert_eq!(block_url(Network::Regtest, &hash), None);
        for bad in [
            "",
            "ab",
            &"AB".repeat(32),
            &"zz".repeat(32),
            &format!("{hash}/../x"),
        ] {
            assert_eq!(block_url(Network::Main, bad), None, "{bad}");
        }
    }

    #[test]
    fn a_saved_file_that_does_not_fit_the_phone_is_brought_to_it() {
        let dir = tempfile::tempdir().unwrap();
        settings::save(
            dir.path(),
            &Settings {
                threads: 12,
                fast_mode: true,
                payout_address: "garbage".into(),
                ..Settings::default()
            },
        )
        .unwrap();
        let c = Controller::new(
            dir.path(),
            Facts::default(),
            Box::new(|_| Err("x".into())),
            None,
        );
        c.set_facts(Facts {
            big_cores: 2,
            ram_mb: 3_000,
            notifications: true,
            background_allowed: false,
        });
        let s = c.settings();
        assert_eq!(s.threads, 2);
        assert!(!s.fast_mode);
        assert_eq!(s.payout_address, "");
        assert_eq!(settings::load(dir.path()).threads, 2, "kept as fitted");
    }

    #[test]
    fn a_test_build_pinned_to_regtest_mines_there_through_its_peers_and_has_no_explorer() {
        let dir = tempfile::tempdir().unwrap();
        let seen: Arc<Mutex<Option<Config>>> = Arc::default();
        let log = Arc::clone(&seen);
        let start: Starter = Box::new(move |c| {
            *log.lock().unwrap() = Some(c.clone());
            Ok(Arc::new(Fake::default()))
        });
        let pinned = Pinned {
            network: Network::Regtest,
            peers: vec!["10.0.2.2:38601".parse().unwrap()],
        };
        let facts = Facts::host();
        let c = Controller::new(dir.path(), facts, start, Some(pinned));
        let regtest = "rlt1pqurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qursd4f7fz";
        // The page's own check is the pinned network's: a regtest address is the one that suits.
        c.save_settings(Settings {
            payout_address: regtest.into(),
            ..c.settings()
        })
        .unwrap();
        c.want().unwrap();
        c.start_core().unwrap();
        let config = seen.lock().unwrap().clone().unwrap();
        assert_eq!(config.network, Network::Regtest);
        assert_eq!(config.peers_override.unwrap().len(), 1);
        let s = c.snapshot();
        assert_eq!((s.network, s.explorer), ("regtest", None));
    }

    #[test]
    fn the_notification_gets_a_code_and_a_rate() {
        let r = rig(false);
        with_address(&r);
        assert_eq!(r.c.brief(), (0, 0.0));
        r.c.want().unwrap();
        r.c.start_core().unwrap();
        assert_eq!(r.c.brief(), (3, 60.0));
    }
}
