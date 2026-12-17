//! The private connection between the app's window and the miner (docs/ANDROID.md, "Lataris Miner").
//!
//! On Android the miner lives in a process of its own (`:miner`, where `MiningService` runs), so that closing the app's
//! window never touches it. That process owns the miner's one [`Controller`]: the core, its state and the settings
//! file, which nothing else writes. The window's process owns nothing but the page: it sends each of the page's
//! requests here as an operation name and a JSON body, over a bound connection that only this app can reach
//! (`MinerLink`, a Messenger service with `exported="false"`), and the answer comes back as JSON.
//!
//! The operations:
//!
//! | `op` | body | answer |
//! |---|---|---|
//! | `status` | none | the [`Snapshot`] |
//! | `want` | none | an [`Answer`]: mining is turned on and kept on (the window then starts the service) |
//! | `unwant` | none | an [`Answer`]: mining is turned off and kept off |
//! | `stop_core` | none | an [`Answer`]: the core ends (after the window has stopped the service) |
//! | `attend` | none | an [`Answer`]: the app was opened with mining on, so it may come back unattended from now on |
//! | `refresh` | none | the [`Snapshot`], after the miner's process has read the phone's facts again (as before every request) |
//! | `save` | the [`Settings`] | an [`Answer`] |
//! | `facts` | the phone's [`Facts`] | an [`Answer`] (the miner's process reads them itself) |
//!
//! Anything else, or a body that does not read, answers `{"error": "..."}`.

use std::path::Path;

use serde::Serialize;

use crate::controller::{Controller, Snapshot, StartError};
use crate::device::Facts;
use crate::settings::{AddressProblem, Settings};

/// The page's answer to a command that can fail: the state now, and what went wrong (a code the page words itself).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Answer {
    /// The state now.
    pub snapshot: Snapshot,
    /// What went wrong: `address_empty`, `address_invalid`, `address_wrong_network`, `core` (the miner could not
    /// start) or `service` (the phone would not start the foreground service, or the miner could not be reached).
    pub problem: Option<&'static str>,
}

/// The page's code of an address problem.
pub const fn address_code(p: AddressProblem) -> &'static str {
    match p {
        AddressProblem::Empty => "address_empty",
        AddressProblem::Invalid => "address_invalid",
        AddressProblem::WrongNetwork => "address_wrong_network",
    }
}

fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|e| error(&format!("the answer could not be written: {e}")))
}

/// The answer to a request that could not be carried out.
pub fn error(message: &str) -> String {
    serde_json::json!({ "error": message }).to_string()
}

fn answer(controller: &Controller, problem: Option<&'static str>) -> String {
    json(&Answer {
        snapshot: controller.snapshot(),
        problem,
    })
}

/// Carry out the request `op` with `body` on the miner's controller; the answer as JSON.
pub fn dispatch(controller: &Controller, op: &str, body: &str) -> String {
    match op {
        "status" | "refresh" => json(&controller.snapshot()),
        "attend" => {
            controller.attend();
            answer(controller, None)
        }
        "want" => {
            let problem = match controller.want() {
                Ok(()) => None,
                Err(StartError::Address(p)) => Some(address_code(p)),
                Err(StartError::Core(_)) => Some("core"),
            };
            answer(controller, problem)
        }
        "unwant" => {
            controller.unwant();
            answer(controller, None)
        }
        "stop_core" => {
            controller.stop_core();
            answer(controller, None)
        }
        "save" => match serde_json::from_str::<Settings>(body) {
            Ok(settings) => match controller.save_settings(settings) {
                Ok(snapshot) => json(&Answer {
                    snapshot,
                    problem: None,
                }),
                Err(p) => answer(controller, Some(address_code(p))),
            },
            Err(e) => error(&format!("not settings: {e}")),
        },
        "facts" => match serde_json::from_str::<Facts>(body) {
            Ok(facts) => {
                controller.set_facts(facts);
                answer(controller, None)
            }
            Err(e) => error(&format!("not the phone's facts: {e}")),
        },
        _ => error(&format!("no such request: {op}")),
    }
}

/// Whether the person's Stop is known to hold: the miner's process says mining is off, or (it cannot be reached) the
/// settings file says so. The page shows a Stop as done only then.
pub fn stop_confirmed(answer: Option<&serde_json::Value>, saved: &Snapshot) -> bool {
    match answer
        .and_then(|a| a.get("snapshot").or(Some(a)))
        .and_then(|s| s.get("wanted"))
    {
        Some(serde_json::Value::Bool(wanted)) => !wanted,
        _ => !saved.wanted,
    }
}

/// What the page shows while the miner's process cannot be reached: the saved settings as they are, read and never
/// written (the miner's process is the one writer), with no core. Its phase is "stopped", or "starting" when mining is
/// on (the service is on its way).
pub fn offline_snapshot(files: &Path) -> Snapshot {
    let controller = Controller::new(
        files,
        Facts::default(),
        Box::new(|_| Err("the miner's process is not reachable".to_owned())),
        crate::pinned(),
    );
    // Never fitted to guesses, so never written.
    controller.facts_unread();
    controller.snapshot()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::adapter::{Core, State, Status};
    use crate::settings;

    const MAIN: &str = "lt1pqqqsyqcyq5rqwzqfpg9scrgwpugpzysnzs23v9ccrydpk8qarc0s3um0hy";

    struct Mining;
    impl Core for Mining {
        fn status(&self) -> Status {
            Status {
                state: State::Mining,
                hashrate_hs: 50.0,
                network_hashrate_hs: None,
                height: Some(5),
                peers: 1,
                found: Vec::new(),
                launch: None,
                maturity_blocks: 1_000,
            }
        }
        fn set_threads(&self, _: u32) {}
        fn pause(&self) {}
        fn resume(&self) {}
        fn stop(&self) {}
    }

    fn controller(dir: &Path) -> Controller {
        Controller::new(
            dir,
            Facts {
                big_cores: 4,
                ram_mb: 4_000,
                notifications: true,
                background_allowed: false,
            },
            Box::new(|_| Ok(Arc::new(Mining))),
            None,
        )
    }

    fn value(s: &str) -> serde_json::Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn the_page_saves_starts_and_stops_through_the_link_and_the_wish_is_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let c = controller(dir.path());
        let s = value(&dispatch(&c, "want", ""));
        assert_eq!(s["problem"], "address_empty");
        let settings = Settings {
            payout_address: MAIN.into(),
            ..c.settings()
        };
        let saved = value(&dispatch(
            &c,
            "save",
            &serde_json::to_string(&settings).unwrap(),
        ));
        assert_eq!(saved["problem"], serde_json::Value::Null);
        assert_eq!(saved["snapshot"]["settings"]["payout_address"], MAIN);
        let on = value(&dispatch(&c, "want", ""));
        assert_eq!(on["problem"], serde_json::Value::Null);
        assert_eq!(on["snapshot"]["wanted"], true);
        assert!(
            settings::load(dir.path()).mining_on,
            "the wish survives the process"
        );
        // The service starts the core; the page then sees it mine.
        c.start_core_for(1).unwrap();
        assert_eq!(value(&dispatch(&c, "status", ""))["phase"], "mining");
        let off = value(&dispatch(&c, "unwant", ""));
        assert_eq!(off["snapshot"]["wanted"], false);
        assert!(
            !settings::load(dir.path()).mining_on,
            "a Stop survives the process"
        );
        assert_eq!(
            value(&dispatch(&c, "stop_core", ""))["snapshot"]["phase"],
            "stopped"
        );
    }

    #[test]
    fn a_refused_address_is_named_and_bad_requests_are_errors_not_panics() {
        let dir = tempfile::tempdir().unwrap();
        let c = controller(dir.path());
        let bad = Settings {
            payout_address: "nope".into(),
            ..c.settings()
        };
        let a = value(&dispatch(&c, "save", &serde_json::to_string(&bad).unwrap()));
        assert_eq!(a["problem"], "address_invalid");
        assert!(value(&dispatch(&c, "save", "{not json"))["error"].is_string());
        assert!(value(&dispatch(&c, "facts", "\"x\""))["error"].is_string());
        assert!(value(&dispatch(&c, "launch", ""))["error"].is_string());
    }

    #[test]
    fn the_phones_facts_reach_the_snapshot_through_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let c = controller(dir.path());
        assert_eq!(
            value(&dispatch(&c, "status", ""))["background_allowed"],
            false
        );
        let a = value(&dispatch(
            &c,
            "facts",
            r#"{"bigCores":2,"ramMb":3000,"notifications":false,"backgroundAllowed":true}"#,
        ));
        assert_eq!(a["snapshot"]["background_allowed"], true);
        assert_eq!(a["snapshot"]["notifications"], false);
        assert_eq!(a["snapshot"]["limits"]["max_threads"], 2);
    }

    #[test]
    fn a_stop_counts_as_done_only_when_the_miner_or_the_file_says_mining_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let on = Settings {
            payout_address: MAIN.into(),
            mining_on: true,
            ..Settings::default()
        };
        settings::save(dir.path(), &on).unwrap();
        let saved_on = offline_snapshot(dir.path());
        let off = serde_json::json!({ "snapshot": { "wanted": false }, "problem": null });
        let still = serde_json::json!({ "snapshot": { "wanted": true }, "problem": null });
        assert!(stop_confirmed(Some(&off), &saved_on));
        assert!(!stop_confirmed(Some(&still), &saved_on));
        // The miner's process cannot be reached: the file decides.
        assert!(!stop_confirmed(None, &saved_on));
        settings::save(
            dir.path(),
            &Settings {
                mining_on: false,
                ..on
            },
        )
        .unwrap();
        assert!(stop_confirmed(None, &offline_snapshot(dir.path())));
    }

    #[test]
    fn the_app_opened_with_mining_on_allows_an_unattended_resume_through_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let c = controller(dir.path());
        dispatch(&c, "attend", "");
        assert!(!c.may_resume_unattended(), "mining off: nothing");
        c.save_settings(Settings {
            payout_address: MAIN.into(),
            ..c.settings()
        })
        .unwrap();
        c.want().unwrap();
        c.unwant();
        // As 0.1.1 left it: mining on, never allowed.
        settings::save(
            dir.path(),
            &Settings {
                mining_on: true,
                resume_allowed: false,
                ..c.settings()
            },
        )
        .unwrap();
        let c = controller(dir.path());
        assert!(!c.may_resume_unattended());
        let a = value(&dispatch(&c, "attend", ""));
        assert_eq!(a["snapshot"]["settings"]["resume_allowed"], true);
        assert!(c.may_resume_unattended());
        assert_eq!(value(&dispatch(&c, "refresh", ""))["wanted"], true);
    }

    #[test]
    fn the_settings_file_has_one_writer_and_the_offline_view_only_reads_it() {
        let dir = tempfile::tempdir().unwrap();
        settings::save(
            dir.path(),
            &Settings {
                payout_address: MAIN.into(),
                threads: 6,
                fast_mode: true,
                mining_on: true,
                ..Settings::default()
            },
        )
        .unwrap();
        let before = std::fs::read(dir.path().join(settings::FILE)).unwrap();
        let modified = std::fs::metadata(dir.path().join(settings::FILE))
            .unwrap()
            .modified()
            .unwrap();
        // The window cannot reach the miner's process: it shows the saved settings, as saved (not fitted to a guess of
        // the phone), mining on and on its way, and writes nothing.
        let s = offline_snapshot(dir.path());
        assert_eq!((s.settings.threads, s.settings.fast_mode), (6, true));
        assert!(s.wanted);
        assert_eq!(s.phase, crate::controller::Phase::Starting);
        assert_eq!(
            std::fs::read(dir.path().join(settings::FILE)).unwrap(),
            before
        );
        assert_eq!(
            std::fs::metadata(dir.path().join(settings::FILE))
                .unwrap()
                .modified()
                .unwrap(),
            modified
        );
        // With mining off it says "stopped".
        let dir2 = tempfile::tempdir().unwrap();
        assert_eq!(
            offline_snapshot(dir2.path()).phase,
            crate::controller::Phase::Stopped
        );
        assert!(
            !dir2.path().join(settings::FILE).exists(),
            "nothing written"
        );
    }

    #[test]
    fn two_writers_cannot_lose_a_change_because_every_change_goes_through_the_one_controller() {
        // The page saves settings while the service's thread turns mining on and off: every change is applied under
        // the controller's lock and written whole, so the last file holds all of them.
        let dir = tempfile::tempdir().unwrap();
        let c = Arc::new(controller(dir.path()));
        dispatch(
            &c,
            "save",
            &serde_json::to_string(&Settings {
                payout_address: MAIN.into(),
                ..c.settings()
            })
            .unwrap(),
        );
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let c = Arc::clone(&c);
                std::thread::spawn(move || {
                    if i % 2 == 0 {
                        dispatch(&c, if i % 4 == 0 { "want" } else { "unwant" }, "");
                    } else {
                        let s = Settings {
                            charging_only: false,
                            ..c.settings()
                        };
                        dispatch(&c, "save", &serde_json::to_string(&s).unwrap());
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        // The last state: charging only off (every save said so) and the address kept, whatever the order.
        let on_disk = settings::load(dir.path());
        assert!(!on_disk.charging_only);
        assert_eq!(on_disk.payout_address, MAIN);
        assert_eq!(
            on_disk.mining_on,
            c.wanted(),
            "the file is the controller's state"
        );
    }
}
