//! The miner's settings, kept in the app's private storage (`settings.json`), and what the phone allows them.
//!
//! The payout address, the network (main, or the public test network), how many threads, whether to mine only while
//! charging, fast mode, and whether the user has mining on. Nothing else is kept: the app has no wallet and no keys.

use std::path::{Path, PathBuf};

use ltr_primitives::{Address, AddressError, Network};
use serde::{Deserialize, Serialize};

/// The file, in the app's private storage.
pub const FILE: &str = "settings.json";

/// How many threads a new install mines with (or the phone's big cores, if fewer).
pub const DEFAULT_THREADS: u32 = 2;

/// Fast mode needs the 2 GiB dataset beside the cache and the app: offered from this much memory (MiB). A phone sold
/// as "8 GB" reports 7.3 to 7.9 GiB to the system, so the line is 7 GiB.
pub const FAST_MIN_RAM_MB: u64 = 7 * 1024;

/// The networks the screen offers. Regtest is never one (only the emulator test's build names it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkId {
    /// Main, where coins have value.
    Main,
    /// The public test network (`devnet` inside, shown as Testnet).
    Devnet,
}

impl NetworkId {
    /// The core's network.
    pub const fn network(self) -> Network {
        match self {
            Self::Main => Network::Main,
            Self::Devnet => Network::Devnet,
        }
    }
}

/// What the user chose. (Each flag is one plain fact of the saved file, read and written whole.)
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Where the rewards go; empty until the user pastes one.
    pub payout_address: String,
    /// The network.
    pub network: NetworkId,
    /// How many threads hash.
    pub threads: u32,
    /// Mine only while the phone is charging.
    pub charging_only: bool,
    /// Fast mode (2 GiB dataset), where the phone has the memory.
    pub fast_mode: bool,
    /// The user has mining on and has not stopped it: the app starts it again when it is opened.
    pub mining_on: bool,
    /// The miner may come back by itself, unattended (after a reboot, an update, or Android ending its process): set
    /// by the person's Start and by the app opened with mining on, cleared by Stop. Version 0.1.1 (one process, where
    /// closing the app stopped mining but left `mining_on` true, and the text promised that nothing starts by itself)
    /// wrote no such field, so an update from it never starts mining the person has not seen since.
    pub resume_allowed: bool,
    /// Mining was turned off because the miner's process ended unexpectedly several times in a row; the page says so
    /// until the next Start.
    pub gave_up: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            payout_address: String::new(),
            network: NetworkId::Main,
            threads: DEFAULT_THREADS,
            charging_only: true,
            fast_mode: false,
            mining_on: false,
            resume_allowed: false,
            gave_up: false,
        }
    }
}

/// What the phone allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Limits {
    /// The most threads: the number of big cores, at least one.
    pub max_threads: u32,
    /// Whether the phone has the memory for fast mode.
    pub fast_allowed: bool,
    /// The phone's total memory in MiB (0: unknown).
    pub ram_mb: u64,
}

/// Why an address cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AddressProblem {
    /// None given.
    Empty,
    /// Not an address (a typo, a cut-off paste).
    Invalid,
    /// An address of the other network (`lt1` on testnet, `tlt1` on main).
    WrongNetwork,
}

/// Check `address` for `network`: the address as it will be used (trimmed), or why not.
pub fn check_address(address: &str, network: Network) -> Result<String, AddressProblem> {
    let address = address.trim();
    if address.is_empty() {
        return Err(AddressProblem::Empty);
    }
    match Address::parse_for(address, network) {
        Ok(_) => Ok(address.to_owned()),
        Err(AddressError::WrongNetwork { .. }) => Err(AddressProblem::WrongNetwork),
        Err(_) => Err(AddressProblem::Invalid),
    }
}

impl Settings {
    /// These settings as the phone allows them: the threads from 1 to the most, no fast mode where there is not the
    /// memory, the address trimmed. The address is checked for `network` only when not empty (an empty one is "not set
    /// yet").
    pub fn limited(mut self, limits: Limits, network: Network) -> Result<Self, AddressProblem> {
        self.threads = self.threads.clamp(1, limits.max_threads.max(1));
        if !limits.fast_allowed {
            self.fast_mode = false;
        }
        self.payout_address = self.payout_address.trim().to_owned();
        if !self.payout_address.is_empty() {
            check_address(&self.payout_address, network)?;
        }
        Ok(self)
    }
}

fn file(files: &Path) -> PathBuf {
    files.join(FILE)
}

/// The saved settings; the defaults for a new install or for a file that cannot be read.
pub fn load(files: &Path) -> Settings {
    std::fs::read(file(files))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Keep `settings` (written aside and renamed, so a crash leaves the old file whole).
pub fn save(files: &Path, settings: &Settings) -> std::io::Result<()> {
    std::fs::create_dir_all(files)?;
    let body = serde_json::to_vec(settings).map_err(std::io::Error::other)?;
    let tmp = files.join(format!("{FILE}.tmp"));
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, file(files))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        max_threads: 4,
        fast_allowed: false,
        ram_mb: 4096,
    };

    #[test]
    fn a_new_install_mines_on_main_with_two_threads_only_while_charging_and_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let s = load(dir.path());
        assert_eq!(s.network, NetworkId::Main);
        assert_eq!(s.threads, 2);
        assert!(s.charging_only);
        assert!(!s.fast_mode);
        assert!(!s.mining_on);
        assert_eq!(s.payout_address, "");
    }

    #[test]
    fn settings_are_kept_and_an_unreadable_file_gives_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let s = Settings {
            threads: 3,
            charging_only: false,
            mining_on: true,
            ..Settings::default()
        };
        save(dir.path(), &s).unwrap();
        assert_eq!(load(dir.path()), s);
        assert!(!dir.path().join("settings.json.tmp").exists());
        std::fs::write(dir.path().join(FILE), "not json").unwrap();
        assert_eq!(load(dir.path()), Settings::default());
    }

    #[test]
    fn the_file_of_version_0_1_1_with_mining_left_on_never_allows_an_unattended_resume() {
        let dir = tempfile::tempdir().unwrap();
        // Byte for byte what 0.1.1 writes (serde's field order of its Settings) for a person who swiped the app away.
        let published = r#"{"payout_address":"lt1pqqqsyqcyq5rqwzqfpg9scrgwpugpzysnzs23v9ccrydpk8qarc0s3um0hy","network":"main","threads":2,"charging_only":true,"fast_mode":false,"mining_on":true}"#;
        std::fs::write(dir.path().join(FILE), published).unwrap();
        let s = load(dir.path());
        assert!(s.mining_on);
        assert!(
            !s.resume_allowed,
            "only a Start or the app opened in this version allows it"
        );
        assert!(!s.gave_up);
    }

    #[test]
    fn a_file_from_an_older_version_that_lacks_a_setting_takes_its_default() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), r#"{"network":"devnet"}"#).unwrap();
        let s = load(dir.path());
        assert_eq!(s.network, NetworkId::Devnet);
        assert!(s.charging_only);
    }

    #[test]
    fn threads_stay_between_one_and_the_big_cores_and_fast_needs_the_memory() {
        let s = Settings {
            threads: 9,
            fast_mode: true,
            ..Settings::default()
        };
        let s = s.limited(LIMITS, Network::Main).unwrap();
        assert_eq!(s.threads, 4);
        assert!(!s.fast_mode);
        let zero = Settings {
            threads: 0,
            ..Settings::default()
        };
        assert_eq!(zero.limited(LIMITS, Network::Main).unwrap().threads, 1);
        let fast = Settings {
            fast_mode: true,
            ..Settings::default()
        };
        let big = Limits {
            fast_allowed: true,
            ..LIMITS
        };
        assert!(fast.limited(big, Network::Main).unwrap().fast_mode);
    }

    #[test]
    fn an_empty_address_is_not_set_yet_and_a_bad_one_is_refused() {
        assert_eq!(
            check_address("  ", Network::Main),
            Err(AddressProblem::Empty)
        );
        assert_eq!(
            check_address("lt1notanaddress", Network::Main),
            Err(AddressProblem::Invalid)
        );
        let blank = Settings::default().limited(LIMITS, Network::Main).unwrap();
        assert_eq!(blank.payout_address, "");
        let bad = Settings {
            payout_address: "hello".into(),
            ..Settings::default()
        };
        assert_eq!(
            bad.limited(LIMITS, Network::Main),
            Err(AddressProblem::Invalid)
        );
    }

    /// Reference addresses of the primitives' own tests (a main one and a testnet one).
    const MAIN: &str = "lt1pqqqsyqcyq5rqwzqfpg9scrgwpugpzysnzs23v9ccrydpk8qarc0s3um0hy";
    const TESTNET: &str = "tlt1zqqqsyqcyq5rqwzqfpg9scrgwpugpzysnzs23v9ccrydpk8qarc0sccs8gq";

    #[test]
    fn an_address_of_the_other_network_is_named_as_such() {
        assert_eq!(
            check_address(&format!(" {MAIN}\n"), Network::Main),
            Ok(MAIN.to_owned())
        );
        assert_eq!(
            check_address(MAIN, Network::Devnet),
            Err(AddressProblem::WrongNetwork)
        );
        assert_eq!(
            check_address(TESTNET, Network::Main),
            Err(AddressProblem::WrongNetwork)
        );
        // A testnet address is a testnet address only whole: one letter off is not an address.
        let broken = format!("{}q", &MAIN[..MAIN.len() - 1]);
        assert_eq!(
            check_address(&broken, Network::Main),
            Err(AddressProblem::Invalid)
        );
    }

    #[test]
    fn the_screen_offers_main_and_testnet_and_never_regtest() {
        assert_eq!(NetworkId::Main.network(), Network::Main);
        assert_eq!(NetworkId::Devnet.network(), Network::Devnet);
        assert!(serde_json::from_str::<NetworkId>("\"regtest\"").is_err());
    }
}
