//! The tray icon, keeping the app running when its window is closed, and starting at login.
//!
//! The tray icon is always there while the app runs (where the system has a tray). Closing the
//! window quits, unless the person chose "keep running in the background" *and* the tray icon
//! exists: a hidden app with no icon to bring it back would be lost. Started at login the app
//! opens hidden in the tray (`--background`), and shows its window when asked.
//!
//! On Linux the tray icon needs the system's appindicator library, which `tray-icon` loads while the
//! icon is built and stops the program without ([`create`] finds out first). An app that cannot make
//! its tray icon, for that or any other reason, runs without one.

use std::any::Any;
use std::panic::{self, AssertUnwindSafe};

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use crate::native::NativeText;

/// What the app is started with at login, so it can tell that nobody opened it.
pub const BACKGROUND_ARG: &str = "--background";
/// The tray icon's id.
const TRAY_ID: &str = "lataris";
const MENU_SHOW: &str = "show";
const MENU_WALLET: &str = "wallet";
const MENU_QUIT: &str = "quit";

/// What closing the app's window does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseAction {
    /// Hide the window; the app and its programs keep running.
    Hide,
    /// Quit: stop the programs, then exit.
    Quit,
}

/// Closing the window hides it only when the person asked for that and the tray icon is there to
/// bring it back.
pub const fn close_action(keep_running: bool, tray_exists: bool) -> CloseAction {
    if keep_running && tray_exists {
        CloseAction::Hide
    } else {
        CloseAction::Quit
    }
}

/// Whether the app starts with its window hidden: it was started at login (`--background`) and the
/// tray icon is there to open it.
pub fn starts_hidden(args: &[String], tray_exists: bool) -> bool {
    tray_exists && args.iter().skip(1).any(|a| a == BACKGROUND_ARG)
}

/// What to do with the system's start-at-login entry, given what the person wants and what the
/// system has now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Autostart {
    /// Add the entry.
    Enable,
    /// Remove the entry.
    Disable,
    /// Leave it.
    Keep,
}

/// The change that makes the system's entry match the wish.
pub const fn autostart_change(wanted: bool, enabled_now: bool) -> Autostart {
    match (wanted, enabled_now) {
        (true, false) => Autostart::Enable,
        (false, true) => Autostart::Disable,
        _ => Autostart::Keep,
    }
}

/// Bring the app's window forward.
pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(crate::MAIN) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn menu(app: &AppHandle, text: &NativeText) -> tauri::Result<Menu<tauri::Wry>> {
    let show = MenuItem::with_id(app, MENU_SHOW, &text.tray_show, true, None::<&str>)?;
    let wallet = MenuItem::with_id(app, MENU_WALLET, &text.tray_wallet, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, MENU_QUIT, &text.tray_quit, true, None::<&str>)?;
    let line = PredefinedMenuItem::separator(app)?;
    Menu::with_items(app, &[&show, &wallet, &line, &quit])
}

/// The libraries `tray-icon` loads its icon through, in the order `libappindicator-sys` (version 0.10,
/// with its `backcompat` feature, which `Cargo.lock` and the build keep on) tries them: the first that
/// loads is the one used.
#[cfg(target_os = "linux")]
const TRAY_LIBRARIES: [&str; 4] = [
    "libayatana-appindicator3.so.1",
    "libappindicator3.so.1",
    "libayatana-appindicator3.so",
    "libappindicator3.so",
];

/// The first of `names` that `load` accepts, or why each was refused.
#[cfg(any(target_os = "linux", test))]
fn first_loadable<'a>(
    names: &[&'a str],
    mut load: impl FnMut(&str) -> Result<(), String>,
) -> Result<&'a str, String> {
    let mut refused = Vec::new();
    for name in names {
        match load(name) {
            Ok(()) => return Ok(name),
            Err(why) => refused.push(why),
        }
    }
    Err(refused.join("; "))
}

/// Load `name` as `libloading` (which `libappindicator-sys` uses) does: lazily binding, symbols kept
/// to the library. A library that loads stays loaded: `libappindicator-sys` asks for the same one
/// next, and the app needs it until it exits.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn dlopen(name: &str) -> Result<(), String> {
    let c_name = std::ffi::CString::new(name).map_err(|e| e.to_string())?;
    // SAFETY: dlopen(3) with a NUL-terminated name; a library's initialisers run as they do when
    // `libappindicator-sys` loads it a moment later.
    let handle = unsafe { libc::dlopen(c_name.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
    if !handle.is_null() {
        return Ok(());
    }
    // SAFETY: dlerror(3) is either null or a NUL-terminated message valid until this thread's next dl
    // call, copied at once.
    let why = unsafe {
        let msg = libc::dlerror();
        if msg.is_null() {
            String::new()
        } else {
            std::ffi::CStr::from_ptr(msg).to_string_lossy().into_owned()
        }
    };
    Err(if why.is_empty() {
        format!("{name}: cannot be loaded")
    } else {
        why
    })
}

/// Whether the system's tray library can be loaded, and why not. `libappindicator-sys` panics on a
/// library it cannot load (and the panic takes the whole app down), so this asks first, by the same
/// names. Only Linux's tray icon goes through such a library.
#[cfg(target_os = "linux")]
fn library_available() -> Result<(), String> {
    first_loadable(&TRAY_LIBRARIES, dlopen).map(|_| ())
}

/// The text of a panic's payload.
fn panic_text(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic".to_owned())
}

/// Run `f`; a panic in it, which `libappindicator-sys` raises for a library that loads but lacks a
/// function, is an error here and not the end of the app.
fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    panic::catch_unwind(AssertUnwindSafe(f))
        .unwrap_or_else(|payload| Err(format!("panicked: {}", panic_text(&*payload))))
}

/// The line the app's log gets when it runs without a tray icon.
pub fn missing_note(why: &str) -> String {
    format!("no tray icon ({why}): closing the window quits the app")
}

/// Linux: whether the desktop shows tray icons now. The icon can be made where nothing shows it (GNOME
/// without its `AppIndicator` extension): the app must not hide there, least of all while it mines. A
/// desktop that shows them says so on the session bus.
#[cfg(target_os = "linux")]
fn shown() -> bool {
    let ask = || -> zbus::Result<bool> {
        const WATCHER: &str = "org.kde.StatusNotifierWatcher";
        let bus = zbus::blocking::Connection::session()?;
        let watcher = zbus::blocking::Proxy::new(&bus, WATCHER, "/StatusNotifierWatcher", WATCHER)?;
        watcher.get_property("IsStatusNotifierHostRegistered")
    };
    ask().unwrap_or(false)
}

/// Windows and macOS always show them.
#[cfg(not(target_os = "linux"))]
const fn shown() -> bool {
    true
}

/// Whether the tray icon can be seen. At login (`wait`) the desktop may still be starting: it gets ten
/// seconds.
pub fn shown_by_now(wait: bool) -> bool {
    let tries = if wait { 20 } else { 1 };
    (0..tries).any(|n| {
        if n > 0 {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        shown()
    })
}

/// Linux: keep the app's word on the tray current, as the desktop's extensions come and go: closing the
/// window hides it only while the icon can be seen.
pub fn watch(app: &AppHandle) {
    if !cfg!(target_os = "linux") {
        return;
    }
    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("tray-watch".to_owned())
        .spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(5));
                crate::set_tray_seen(&app, shown());
            }
        });
}

/// Make the tray icon. `Err` with the reason where the system gives no tray (the app then quits when
/// its window closes, as it always did); the reason is also printed to the standard error, where the
/// app's own log does not exist yet.
pub fn create(app: &AppHandle, text: &NativeText) -> Result<TrayIcon, String> {
    build(app, text).inspect_err(|why| {
        #[allow(clippy::print_stderr)]
        {
            eprintln!("lataris-desktop: no tray icon: {why}");
        }
    })
}

fn build(app: &AppHandle, text: &NativeText) -> Result<TrayIcon, String> {
    #[cfg(target_os = "linux")]
    library_available()?;
    let icon = app
        .default_window_icon()
        .ok_or("the app has no icon")?
        .clone();
    let menu = menu(app, text).map_err(|e| format!("the tray menu: {e}"))?;
    guarded(|| {
        TrayIconBuilder::with_id(TRAY_ID)
            .icon(icon)
            .tooltip(&text.tray_tooltip)
            .menu(&menu)
            .show_menu_on_left_click(false)
            .on_menu_event(|app, event| match event.id.as_ref() {
                MENU_SHOW => show_main(app),
                MENU_WALLET => crate::open_wallet_from_tray(app),
                MENU_QUIT => crate::begin_quit(app),
                _ => {}
            })
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    show_main(tray.app_handle());
                }
            })
            .build(app)
            .map_err(|e| e.to_string())
    })
}

/// Put new texts on the tray icon's menu and tooltip.
pub fn retext(app: &AppHandle, text: &NativeText) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Ok(m) = menu(app, text) {
            let _ = tray.set_menu(Some(m));
        }
        let _ = tray.set_tooltip(Some(&text.tray_tooltip));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_hides_only_when_asked_and_the_tray_can_bring_it_back() {
        assert_eq!(close_action(true, true), CloseAction::Hide);
        assert_eq!(close_action(true, false), CloseAction::Quit);
        assert_eq!(close_action(false, true), CloseAction::Quit);
        assert_eq!(close_action(false, false), CloseAction::Quit);
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_login_start_is_hidden_only_with_a_tray() {
        assert!(starts_hidden(&args(&["app", "--background"]), true));
        assert!(!starts_hidden(&args(&["app", "--background"]), false));
        assert!(!starts_hidden(&args(&["app"]), true));
        assert!(
            !starts_hidden(&args(&["--background"]), true),
            "the first argument is the program"
        );
        assert!(!starts_hidden(&args(&["app", "lataris:tlt1x"]), true));
        assert!(starts_hidden(
            &args(&["app", "lataris:tlt1x", "--background"]),
            true
        ));
    }

    #[test]
    fn the_first_library_that_loads_is_used_and_the_rest_are_not_tried() {
        let mut tried = Vec::new();
        let got = first_loadable(&["a.so.1", "b.so.1", "c.so"], |n| {
            tried.push(n.to_owned());
            if n == "b.so.1" {
                Ok(())
            } else {
                Err(format!("{n}: no"))
            }
        });
        assert_eq!(got, Ok("b.so.1"));
        assert_eq!(tried, ["a.so.1", "b.so.1"]);
    }

    #[test]
    fn no_library_that_loads_gives_every_reason() {
        let got = first_loadable(&["a.so.1", "b.so.1"], |n| Err(format!("{n}: refused")));
        assert_eq!(got, Err("a.so.1: refused; b.so.1: refused".to_owned()));
        assert!(first_loadable(&[], |_| Ok(())).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_tray_libraries_are_tried_in_libappindicator_sys_order() {
        assert_eq!(
            TRAY_LIBRARIES,
            [
                "libayatana-appindicator3.so.1",
                "libappindicator3.so.1",
                "libayatana-appindicator3.so",
                "libappindicator3.so",
            ]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dlopen_tells_a_library_that_loads_from_one_that_does_not() {
        assert_eq!(dlopen("libc.so.6"), Ok(()));
        let why = dlopen("liblataris-no-such-library.so.9").unwrap_err();
        assert!(why.contains("liblataris-no-such-library.so.9"), "{why}");
        assert_eq!(
            first_loadable(&["liblataris-no-such-library.so.9", "libc.so.6"], dlopen),
            Ok("libc.so.6")
        );
    }

    #[test]
    fn a_panic_while_making_the_icon_is_an_error() {
        assert_eq!(guarded(|| Ok(7)), Ok(7));
        assert_eq!(guarded::<()>(|| Err("no".into())), Err("no".to_owned()));
        let from_str = guarded::<()>(|| panic::panic_any("no library"));
        assert_eq!(from_str, Err("panicked: no library".to_owned()));
        let from_string = guarded::<()>(|| panic::panic_any(String::from("no function")));
        assert_eq!(from_string, Err("panicked: no function".to_owned()));
        let other = guarded::<()>(|| panic::panic_any(5_u8));
        assert_eq!(other, Err("panicked: a panic".to_owned()));
    }

    #[test]
    fn the_login_entry_follows_the_wish() {
        assert_eq!(autostart_change(true, false), Autostart::Enable);
        assert_eq!(autostart_change(false, true), Autostart::Disable);
        assert_eq!(autostart_change(true, true), Autostart::Keep);
        assert_eq!(autostart_change(false, false), Autostart::Keep);
    }
}
