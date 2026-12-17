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
    /// screen ([`Change`] has no such field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mining_on: Option<Network>,
    /// Starting mining turned [`Self::start_at_login`] on, so stopping it turns it off again.
    #[serde(default)]
    pub login_for_mining: bool,
    /// The same for [`Self::keep_running`].
    #[serde(default)]
    pub background_for_mining: bool,
}

/// What the screen changed: only the switches it names, so a screen that has not heard of another change
/// yet cannot undo it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Change {
    /// [`Preferences::keep_running`].
    pub keep_running: Option<bool>,
    /// [`Preferences::start_at_login`].
    pub start_at_login: Option<bool>,
    /// [`Preferences::payment_notifications`].
    pub payment_notifications: Option<bool>,
    /// [`Preferences::update_check`].
    pub update_check: Option<bool>,
    /// [`Preferences::mine_percent`].
    pub mine_percent: Option<u8>,
    /// [`Preferences::keep_mining`].
    pub keep_mining: Option<bool>,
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

    /// The switches the person changed, applied to what is saved. One they change is theirs from then
    /// on: mining no longer turns it back.
    #[must_use]
    pub fn changed(&self, change: Change) -> Self {
        let mut new = self.clone();
        if let Some(on) = change.keep_running {
            new.keep_running = on;
            new.background_for_mining = false;
        }
        if let Some(on) = change.start_at_login {
            new.start_at_login = on;
            new.login_for_mining = false;
        }
        if let Some(on) = change.payment_notifications {
            new.payment_notifications = on;
        }
        if let Some(on) = change.update_check {
            new.update_check = Some(on);
        }
        if let Some(percent) = change.mine_percent {
            new.mine_percent = percent;
        }
        if let Some(on) = change.keep_mining
            && on != self.keep_mining
        {
            new.keep_mining = on;
            new.help_mining();
        }
        new
    }

    /// When the app starts, `at_login` being whether the system starts it at login: mining that was on
    /// without [`Self::keep_mining`] ended with the last run, so that turning the switch on later never
    /// brings it back; and a login entry that is gone (an uninstall, the system's own settings) is not
    /// shown as on.
    #[must_use]
    pub fn at_launch(&self, at_login: bool) -> Self {
        let mut new = self.clone();
        if !new.keep_mining {
            new.mining_stopped();
        }
        if !at_login {
            new.start_at_login = false;
            new.login_for_mining = false;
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
        let login = |on| Change {
            start_at_login: Some(on),
            ..Change::default()
        };
        // Another change, from a screen that knows nothing of mining yet, undoes nothing.
        let share = saved.changed(Change {
            mine_percent: Some(50),
            ..Change::default()
        });
        assert_eq!(
            share,
            Preferences {
                mine_percent: 50,
                ..saved.clone()
            }
        );
        // Start at login off while mining: it stays off, and off after Stop.
        let mut p = saved.changed(login(false));
        assert!(!p.start_at_login && p.keep_running && p.mining_on.is_some());
        p.mining_stopped();
        assert!(!p.start_at_login && !p.keep_running);
        // Off and on again by hand: it is the person's, and stays on after Stop.
        let mut p = saved.changed(login(false)).changed(login(true));
        p.mining_stopped();
        assert!(p.start_at_login && !p.keep_running);
        // The screen cannot say that mining is on.
        assert!(serde_json::from_str::<Change>(r#"{"mining_on":"main"}"#).is_err());
    }

    #[test]
    fn without_keep_mining_nothing_resumes_and_nothing_else_is_turned_on() {
        let keep = |on| Change {
            keep_mining: Some(on),
            ..Change::default()
        };
        let mut p = Preferences::default().changed(keep(false));
        p.mining_started(Network::Main);
        assert!(!p.start_at_login && !p.keep_running);
        assert_eq!(p.resume_mining(), None);
        // Switched on and off while mining: what it needs follows.
        let on = p.changed(keep(true));
        assert!(on.start_at_login && on.keep_running);
        assert_eq!(on.resume_mining(), Some(Network::Main));
        let off = on.changed(keep(false));
        assert!(!off.start_at_login && !off.keep_running);
        assert_eq!(off.resume_mining(), None);
        // The app ended without Stop, and weeks later the switch is turned on: nothing comes back.
        let later = off.at_launch(false).changed(keep(true));
        assert_eq!(later.resume_mining(), None);
        assert!(!later.start_at_login && !later.keep_running);
    }

    #[test]
    fn a_login_entry_that_is_gone_is_not_shown_as_on() {
        let mut p = Preferences::default();
        p.mining_started(Network::Main);
        assert_eq!(p.at_launch(true), p);
        let gone = p.at_launch(false);
        assert!(!gone.start_at_login && gone.keep_running);
        assert_eq!(
            gone.resume_mining(),
            Some(Network::Main),
            "Stop was never pressed"
        );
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
