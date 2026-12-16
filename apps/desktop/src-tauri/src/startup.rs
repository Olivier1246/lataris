//! What the person sees when the app cannot start, or stops on an error of its own.
//!
//! The installed app has no console, so what it prints is lost: before its window exists, an error
//! would end it without a word ("the app does not open"). Here the reason is written to
//! `lataris-desktop-startup.log` in the app's log folder and, on Windows, shown in the system's message
//! box. Elsewhere a program started from a terminal says it there, and the log has it too.
//!
//! Three ways lead here: Tauri returning an error ([`failed`]); a panic ([`install_hook`]), which is
//! what Tauri makes of an error in the app's set-up, the window's creation included; and no answer at
//! all ([`watch`]): a `WebView2` that cannot use its folder neither creates the window nor fails.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::applog;
use crate::native::NativeText;

/// The file's name. It begins as the app's log files do, which is how the app knows a log folder as
/// its own (`config::datadir_is_ours`).
pub const FILE_NAME: &str = "lataris-desktop-startup.log";
/// The file starts again when it is larger than this: each entry is a few lines.
const MAX_BYTES: u64 = 256 << 10;

/// Whether the app's set-up is done: from then on the window says what goes wrong.
static STARTED: AtomicBool = AtomicBool::new(false);

/// The app's set-up is done.
pub fn started() {
    STARTED.store(true, Ordering::SeqCst);
}

/// Report panics: to the log always, and in a message box when the app's main thread panics, which
/// ends the app. (A panic on another thread leaves the window, which shows what stopped.)
pub fn install_hook() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        let main = std::thread::current().name() == Some("main");
        report(&panic_reason(info), main);
    }));
}

/// How long the set-up, the window's creation included, may take before the person is told. A cold
/// start on a slow disk takes many seconds; a `WebView2` that hangs never ends.
const PATIENCE: Duration = Duration::from_secs(60);

/// Watch the set-up from a thread of its own: when it is not done in time, say so, and once the box is
/// closed end the app, unless the set-up has finished after all. Nothing else runs yet: the node and
/// the wallet service start after the window.
pub fn watch() {
    let _ = std::thread::Builder::new()
        .name("startup-watch".to_owned())
        .spawn(|| {
            std::thread::sleep(PATIENCE);
            if STARTED.load(Ordering::SeqCst) {
                return;
            }
            let file = write_log(
                false,
                "the window was not created in 60 s: WebView2 does not answer",
            );
            let text = NativeText::for_system();
            show_box(&box_text(
                &text,
                false,
                &text.webview_stuck,
                file.as_deref(),
            ));
            if !STARTED.load(Ordering::SeqCst) && cfg!(windows) {
                std::process::exit(1);
            }
        });
}

/// The app cannot start: say why and end.
pub fn failed(why: &str) -> ! {
    #[allow(clippy::print_stderr, reason = "a program started from a terminal")]
    {
        eprintln!("lataris-desktop: cannot start: {why}");
    }
    report(why, true);
    std::process::exit(1);
}

/// What a panic says, with its place in the source.
fn panic_reason(info: &PanicHookInfo<'_>) -> String {
    let text = info.payload_as_str().unwrap_or("unknown error");
    let at = info
        .location()
        .map_or_else(String::new, |l| format!(" ({}:{})", l.file(), l.line()));
    format!("{}{at}", setup_error(text))
}

/// An error of the app's set-up without the words Tauri puts before it.
fn setup_error(text: &str) -> &str {
    text.strip_prefix("Failed to setup app: ").unwrap_or(text)
}

fn report(why: &str, show: bool) {
    let started = STARTED.load(Ordering::SeqCst);
    let file = write_log(started, why);
    if show && !told_by_tauri() {
        show_box(&box_text(
            &NativeText::for_system(),
            started,
            why,
            file.as_deref(),
        ));
    }
}

/// Write the entry where it can be written; the file's path.
fn write_log(started: bool, why: &str) -> Option<PathBuf> {
    log_dirs()
        .iter()
        .find_map(|dir| write_entry(dir, started, why).ok())
}

/// Where the entry goes: the app's log folder, else the system's folder for temporary files.
fn log_dirs() -> Vec<PathBuf> {
    let app = std::env::home_dir().map(|h| crate::config::default_datadir(&h).join("logs"));
    app.into_iter().chain([std::env::temp_dir()]).collect()
}

/// Add an entry to the file in `dir`, and return the file's path.
fn write_entry(dir: &Path, started: bool, why: &str) -> io::Result<PathBuf> {
    applog::create_log_dir(dir)?;
    let path = dir.join(FILE_NAME);
    let full = fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES);
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .append(!full)
        .truncate(full)
        .open(&path)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let what = if started {
        "stopped on an error"
    } else {
        "could not start"
    };
    writeln!(
        file,
        "{} Lataris {} ({} {}) {what}: {why}",
        applog::timestamp(now),
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
    )?;
    Ok(path)
}

/// The message box's text.
fn box_text(text: &NativeText, started: bool, why: &str, file: Option<&Path>) -> String {
    let first = if started {
        &text.app_stopped
    } else {
        &text.start_failed
    };
    let mut out = format!("{first}\n\n{why}");
    if let Some(f) = file {
        out.push_str("\n\n");
        out.push_str(&text.error_log.replace("{path}", &f.display().to_string()));
    }
    out
}

/// Without the `WebView2` runtime Tauri shows a message box of its own, with the address to download
/// it from (release builds): no second one.
fn told_by_tauri() -> bool {
    cfg!(all(windows, not(debug_assertions)))
        && !STARTED.load(Ordering::SeqCst)
        && tauri::webview_version().is_err()
}

#[cfg(windows)]
fn show_box(text: &str) {
    ltr_windows::dialog::error_box("Lataris", text);
}

#[cfg(not(windows))]
fn show_box(_text: &str) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn an_entry_says_when_which_version_and_why_and_the_folder_stays_the_apps_own() {
        let home = TempDir::new("startup-log");
        let datadir = home.path().join("Lataris Desktop");
        let path = write_entry(&datadir.join("logs"), false, "no window").unwrap();
        write_entry(&datadir.join("logs"), true, "a bug").unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(lines[0].contains(concat!("Lataris ", env!("CARGO_PKG_VERSION"))));
        assert!(lines[0].ends_with("could not start: no window"), "{text}");
        assert!(lines[1].ends_with("stopped on an error: a bug"), "{text}");
        // The first-run screen must still take this folder, with the marker and without it.
        assert!(crate::config::datadir_is_ours(&datadir).unwrap());
        fs::remove_file(datadir.join(crate::config::DATADIR_MARKER)).unwrap();
        assert!(crate::config::datadir_is_ours(&datadir).unwrap());
    }

    #[test]
    fn a_large_file_starts_again() {
        let dir = TempDir::new("startup-large");
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, vec![b'x'; usize::try_from(MAX_BYTES).unwrap() + 1]).unwrap();
        write_entry(dir.path(), false, "again").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 1);
    }

    #[test]
    fn the_box_says_what_happened_why_and_where_the_details_are() {
        let en = NativeText::default();
        assert_eq!(
            box_text(&en, false, "no window", Some(Path::new("/l/a.log"))),
            "Lataris could not start.\n\nno window\n\nThe details are in this file: /l/a.log"
        );
        assert_eq!(
            box_text(&en, true, "a bug", None),
            "Lataris stopped because of an error.\n\na bug"
        );
    }

    #[test]
    fn tauris_words_before_a_set_up_error_go() {
        assert_eq!(setup_error("Failed to setup app: error x"), "error x");
        assert_eq!(setup_error("index out of bounds"), "index out of bounds");
    }
}
