//! Shared pieces of the functional tests: the node binary, a hard deadline that stops the nodes
//! it started, and small RPC helpers.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unreachable_pub
)]

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use ltr_functional_tests::Daemon;
use ltr_primitives::{Address, Network, OutputLock};
use serde_json::json;

pub const NET: Network = Network::Regtest;

/// Run a test body with a temporary directory and a hard deadline of `secs`. On timeout the
/// `latarisd` processes started under that directory (found by their command lines, killed by PID)
/// are stopped and the test fails, so a hang never holds the shared build lock.
pub fn deadline(secs: u64, body: impl FnOnce(&Path) + Send + 'static) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_owned();
    let (tx, rx) = mpsc::channel();
    let p = path.clone();
    let handle = std::thread::spawn(move || {
        body(&p);
        let _ = tx.send(());
    });
    match rx.recv_timeout(Duration::from_secs(secs)) {
        Ok(()) => {
            let _ = handle.join();
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => match handle.join() {
            Err(panic) => std::panic::resume_unwind(panic),
            Ok(()) => panic!("the test body ended without finishing"),
        },
        Err(mpsc::RecvTimeoutError::Timeout) => {
            kill_nodes_under(&path);
            panic!("the test timed out after {secs} s");
        }
    }
}

/// Kill (by PID) every `latarisd` whose command line names a path under `dir`.
fn kill_nodes_under(dir: &Path) {
    let needle = dir.display().to_string();
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return;
    };
    for e in procs.flatten() {
        let name = e.file_name();
        let Some(pid) = name
            .to_str()
            .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        let Ok(cmd) = std::fs::read(e.path().join("cmdline")) else {
            continue;
        };
        let cmd = String::from_utf8_lossy(&cmd).replace('\0', " ");
        if cmd.contains("latarisd") && cmd.contains(&needle) {
            let _ = std::process::Command::new("kill")
                .args(["-9", pid])
                .status();
        }
    }
}

/// The `latarisd` binary: `$LATARISD`, or the one Cargo built beside this test.
pub fn latarisd() -> PathBuf {
    if let Some(p) = std::env::var_os("LATARISD") {
        return PathBuf::from(p);
    }
    let name = format!("latarisd{}", std::env::consts::EXE_SUFFIX);
    let exe = std::env::current_exe().unwrap();
    exe.ancestors()
        .map(|d| d.join(&name))
        .find(|b| b.is_file())
        .unwrap_or_else(|| {
            panic!(
                "no {name} above {}: build it first (cargo build -p latarisd) or set LATARISD",
                exe.display()
            )
        })
}

/// A regtest node.
pub fn node(dir: &Path, name: &str) -> Daemon {
    Daemon::start(&latarisd(), &dir.join(name), &[])
}

pub fn address(lock: &OutputLock) -> String {
    Address::from_lock(lock, NET).unwrap().to_string()
}

pub fn mine_to(n: &Daemon, count: u32, lock: &OutputLock) -> Vec<String> {
    n.call("generatetoaddress", json!([count, address(lock)]))
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect()
}

pub fn height(n: &Daemon) -> u32 {
    u32::try_from(n.call("getblockcount", json!([])).as_u64().unwrap()).unwrap()
}

/// Unix seconds now.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}
