//! The app's own preferences: what it does around the node, not how it runs the node.
//!
//! They live in `<config dir>/preferences.json` (mode 0600), apart from `settings.json`, because
//! saving [`Settings`](crate::config::Settings) restarts both programs and these switches must not:
//! keep running in the background, start at login, payment notifications, the update check, and how
//! much of the processor "Mine testnet coins" may use.

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::Network;

/// The file the preferences live in.
pub const PREFS_FILE: &str = "preferences.json";

/// The share of the processor "Mine testnet coins" starts with (percent of the cores).
pub const DEFAULT_MINE_PERCENT: u8 = 25;

const fn yes() -> bool {
    true
}

const fn default_mine_percent() -> u8 {
    DEFAULT_MINE_PERCENT
}

/// The preferences. Every field has a default, so an older file stays valid.
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent switches, each saved by its own name"
)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    /// Closing the window hides it to the tray and the app keeps running. Off by default: closing
    /// the window quits.
    #[serde(default)]
    pub keep_running: bool,
    /// Start the app when this user signs in to the computer.
    #[serde(default)]
    pub start_at_login: bool,
    /// Show a system notification when a payment arrives and when it is confirmed.
    #[serde(default = "yes")]
    pub payment_notifications: bool,
    /// Ask once a day whether a newer version exists. `None`: on only when this build has release
    /// keys ([`crate::update::keys_built_in`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_check: Option<bool>,
    /// The share of the cores "Mine testnet coins" uses, 1 to 100.
    #[serde(default = "default_mine_percent")]
    pub mine_percent: u8,
    /// Mining goes on by itself after a restart of the computer or the app ([`Self::mining_started`]).
    #[serde(default = "yes")]
    pub keep_mining: bool,
    /// The network the person started mining on and has not stopped. The app writes it, never the
    /// screen's switches ([`Self::from_screen`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mining_on: Option<Network>,
    /// Starting mining turned [`Self::start_at_login`] on, so stopping it turns it off again.
    #[serde(default)]
    pub login_for_mining: bool,
    /// The same for [`Self::keep_running`].
    #[serde(default)]
    pub background_for_mining: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            keep_running: false,
            start_at_login: false,
            payment_notifications: true,
            update_check: None,
            mine_percent: DEFAULT_MINE_PERCENT,
            keep_mining: true,
            mining_on: None,
            login_for_mining: false,
            background_for_mining: false,
        }
    }
}

impl Preferences {
    /// Whether the daily update check runs: the choice made, else on only with release keys.
    pub fn update_check_on(&self, keys_built_in: bool) -> bool {
        self.update_check.unwrap_or(keys_built_in)
    }

    /// The person started mining on `network`. With [`Self::keep_mining`] the app also starts at
    /// login and keeps running when its window is closed: without both, mining would end with the
    /// window or the session.
    pub fn mining_started(&mut self, network: Network) {
        self.mining_on = Some(network);
        self.help_mining();
    }

    /// The person stopped mining (or chose another network): the switches mining turned on go back.
    pub fn mining_stopped(&mut self) {
        self.mining_on = None;
        self.help_mining();
    }

    fn help_mining(&mut self) {
        if self.mining_on.is_some() && self.keep_mining {
            self.login_for_mining |= !self.start_at_login;
            self.background_for_mining |= !self.keep_running;
            self.start_at_login = true;
            self.keep_running = true;
        } else {
            self.start_at_login &= !std::mem::take(&mut self.login_for_mining);
            self.keep_running &= !std::mem::take(&mut self.background_for_mining);
        }
    }

    /// The screen's switches applied to what is saved. Whether mining is on is not the screen's to
    /// say, and a switch the person changes is theirs from then on: mining no longer turns it back.
    #[must_use]
    pub fn from_screen(&self, screen: Self) -> Self {
        let mut new = Self {
            mining_on: self.mining_on,
            login_for_mining: self.login_for_mining && screen.start_at_login == self.start_at_login,
            background_for_mining: self.background_for_mining
                && screen.keep_running == self.keep_running,
            ..screen
        };
        if new.keep_mining != self.keep_mining {
            new.help_mining();
        }
        new
    }

    /// The network to go on mining on when the app starts.
    pub fn resume_mining(&self) -> Option<Network> {
        self.mining_on.filter(|_| self.keep_mining)
    }

    /// Refuse values the app cannot use.
    pub fn validate(&self) -> Result<(), String> {
        if (1..=100).contains(&self.mine_percent) {
            Ok(())
        } else {
            Err(
                "the share of the processor for mining must be between 1 and 100 percent"
                    .to_owned(),
            )
        }
    }
}

/// Read the preferences; a missing or unreadable file is the defaults (nothing in it is a secret or
/// matters for safety).
pub fn load(path: &Path) -> Preferences {
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Preferences>(&b).ok())
        .filter(|p| p.validate().is_ok())
        .unwrap_or_default()
}

/// Write the preferences atomically, readable only by this user.
pub fn save(path: &Path, prefs: &Preferences) -> io::Result<()> {
    crate::config::write_private(
        path,
        &serde_json::to_vec_pretty(prefs).map_err(io::Error::other)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn mining_turns_on_what_it_needs_and_stopping_turns_only_that_off_again() {
        let mut p = Preferences::default();
        p.mining_started(Network::Main);
        assert!(p.start_at_login && p.keep_running);
        assert_eq!(p.resume_mining(), Some(Network::Main));
        // Started twice (the app's restart resumes it) changes nothing.
        p.mining_started(Network::Main);
        p.mining_stopped();
        assert_eq!(p, Preferences::default());

        // What the person had on before stays on.
        let mut p = Preferences {
            start_at_login: true,
            ..Preferences::default()
        };
        p.mining_started(Network::Devnet);
        p.mining_stopped();
        assert!(p.start_at_login && !p.keep_running);
    }

    #[test]
    fn a_switch_the_person_changes_is_theirs() {
        let mut saved = Preferences::default();
        saved.mining_started(Network::Main);
        // The screen cannot say whether mining is on.
        let forged = Preferences {
            mining_on: None,
            ..saved.clone()
        };
        assert_eq!(saved.from_screen(forged), saved);
        // Start at login off while mining: it stays off, and off after Stop.
        let mut p = saved.from_screen(Preferences {
            start_at_login: false,
            ..saved.clone()
        });
        assert!(!p.start_at_login && p.keep_running);
        p.mining_stopped();
        assert!(!p.start_at_login && !p.keep_running);
        // Off and on again by hand: it is the person's, and stays on after Stop.
        let off = saved.from_screen(Preferences {
            start_at_login: false,
            ..saved.clone()
        });
        let mut p = off.from_screen(Preferences {
            start_at_login: true,
            ..off.clone()
        });
        p.mining_stopped();
        assert!(p.start_at_login && !p.keep_running);
    }

    #[test]
    fn without_keep_mining_nothing_resumes_and_nothing_else_is_turned_on() {
        let mut p = Preferences {
            keep_mining: false,
            ..Preferences::default()
        };
        p.mining_started(Network::Main);
        assert!(!p.start_at_login && !p.keep_running);
        assert_eq!(p.resume_mining(), None);
        // Switched on and off while mining: what it needs follows.
        let on = p.from_screen(Preferences {
            keep_mining: true,
            ..p.clone()
        });
        assert!(on.start_at_login && on.keep_running);
        assert_eq!(on.resume_mining(), Some(Network::Main));
        let off = on.from_screen(Preferences {
            keep_mining: false,
            ..on.clone()
        });
        assert!(!off.start_at_login && !off.keep_running);
        assert_eq!(off.resume_mining(), None);
    }

    #[test]
    fn the_defaults_keep_the_app_quiet_and_the_notifications_on() {
        let p = Preferences::default();
        assert!(!p.keep_running && !p.start_at_login);
        assert!(p.payment_notifications);
        assert_eq!(p.update_check, None);
        assert_eq!(p.mine_percent, 25);
        // Nothing chosen: the update check follows the release keys.
        assert!(!p.update_check_on(false));
        assert!(p.update_check_on(true));
        let off = Preferences {
            update_check: Some(false),
            ..Preferences::default()
        };
        assert!(!off.update_check_on(true));
        let on = Preferences {
            update_check: Some(true),
            ..Preferences::default()
        };
        assert!(on.update_check_on(false));
    }

    #[test]
    fn preferences_round_trip_privately_and_a_bad_file_is_the_defaults() {
        let dir = TempDir::new("prefs");
        let path = dir.path().join(PREFS_FILE);
        assert_eq!(load(&path), Preferences::default());
        let p = Preferences {
            keep_running: true,
            start_at_login: true,
            payment_notifications: false,
            update_check: Some(true),
            mine_percent: 50,
            keep_mining: false,
            mining_on: Some(Network::Main),
            login_for_mining: true,
            background_for_mining: true,
        };
        save(&path, &p).unwrap();
        assert_eq!(load(&path), p);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        for bad in [
            "not json",
            r#"{"keep_running":true,"surprise":1}"#,
            r#"{"mine_percent":0}"#,
            r#"{"mine_percent":101}"#,
        ] {
            fs::write(&path, bad).unwrap();
            assert_eq!(load(&path), Preferences::default(), "{bad}");
        }
        // An older, shorter file is read with the defaults for what it lacks.
        fs::write(&path, r#"{"keep_running":true}"#).unwrap();
        let older = load(&path);
        assert!(older.keep_running && older.payment_notifications);
    }
}
