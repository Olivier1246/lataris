//! The miner's process creates its controller without Tauri, over the app's data folder, and reads the settings an
//! earlier version left there (a process of its own: the controller is installed once per process).
#![allow(clippy::unwrap_used, missing_docs)]

use lataris_miner_lib::{native, settings};

#[test]
fn the_miners_process_reads_the_settings_the_app_left_in_its_data_folder() {
    let dir = tempfile::tempdir().unwrap();
    let address = "lt1pqqqsyqcyq5rqwzqfpg9scrgwpugpzysnzs23v9ccrydpk8qarc0s3um0hy";
    // What the app wrote before (the window's controller of an earlier version, in app_data_dir()).
    settings::save(
        dir.path(),
        &settings::Settings {
            payout_address: address.into(),
            threads: 3,
            charging_only: false,
            mining_on: true,
            ..settings::Settings::default()
        },
    )
    .unwrap();
    assert!(native::call("status", "").contains("not ready"));
    native::init(dir.path());
    // A second init (the boot receiver, then the service, in one process) changes nothing.
    native::init(std::path::Path::new("/nonexistent"));
    let s: serde_json::Value = serde_json::from_str(&native::call("status", "")).unwrap();
    assert_eq!(s["settings"]["payout_address"], address);
    assert_eq!(s["settings"]["threads"], 3);
    assert_eq!(s["settings"]["charging_only"], false);
    assert_eq!(
        s["wanted"], true,
        "the wish survives: the boot receiver and the sticky service read it"
    );
    assert!(native::wanted());
    assert!(!native::charging_only());
    // The person's Stop, from the notification: kept off, on disk.
    native::stop(1, true);
    assert!(!native::wanted());
    assert!(
        !settings::load(dir.path()).mining_on,
        "a Stop survives a reboot"
    );
}
