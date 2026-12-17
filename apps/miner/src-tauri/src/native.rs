//! What the miner's process calls (Kotlin, `NativeMiner`): the foreground service `MiningService`, the private
//! connection `MinerLink` and the boot receiver `BootReceiver`, all in the process `:miner`. The service runs its calls
//! on its own thread, never the UI thread: starting the core takes a while.
//!
//! [`init`] creates the process's one controller over the app's data folder, without Tauri: loading the library starts
//! nothing (it has no `JNI_OnLoad` and no constructor that starts Tauri or a web view; Tauri starts only when the
//! window's activity calls it). The folder is the one Tauri's `app_data_dir()` gives the window on Android, Android's
//! `Context.getDataDir()` (tauri 2.13, `src/path/android.rs` and `PathPlugin.kt`'s `getDataDir`, with no
//! `appDirectoriesOverride` in tauri.conf.json), so the settings of an earlier version are the ones read.
//! [`call`] carries the window's requests ([`crate::link`]); the others are plain numbers.
//!
//! Codes: the pause reasons are [`crate::controller::Pause::from_code`]; a start answers 0 (running), 1 (no usable
//! address), 2 (the core refused), 3 (the app is not ready); a state is 0 stopped, 1 starting, 2 reading headers,
//! 3 mining, 4 held, 5 failed, 6 the phone's clock is wrong.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use crate::controller::{Controller, Pause};

static CONTROLLER: OnceLock<Arc<Controller>> = OnceLock::new();

/// The process's controller. Set once.
pub fn install(controller: Arc<Controller>) {
    let _ = CONTROLLER.set(controller);
}

/// Create the miner process's controller over `data_dir` (the app's data folder), once: a second call changes nothing.
pub fn init(data_dir: &Path) {
    if CONTROLLER.get().is_none() {
        install(crate::controller_over(data_dir));
    }
}

/// Carry out a request of the window ([`crate::link`]); an error answer before [`init`].
pub fn call(op: &str, body: &str) -> String {
    CONTROLLER.get().map_or_else(
        || crate::link::error("the miner is not ready"),
        |c| {
            // A panic is an answer, never an abort of the miner's process.
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::link::dispatch(c, op, body)
            }))
            .unwrap_or_else(|_| crate::link::error("the request failed"))
        },
    )
}

fn with<T>(default: T, f: impl FnOnce(&Controller) -> T) -> T {
    CONTROLLER.get().map_or(default, |c| f(c))
}

/// The service run a call comes from: each run of the service counts up from 1, so a late call of a run that a newer
/// one has replaced (a quick Stop then Start) is told apart from the new run's and changes nothing.
pub type Run = i64;

const fn token(run: Run) -> u64 {
    run.unsigned_abs()
}

/// Start the core with the saved settings; the code of `Controller::start_core`'s result (0 started, 1 address, 2 core, 3 not installed).
pub fn start(run: Run) -> i32 {
    with(3, |c| {
        c.start_core_for(token(run))
            .map_or_else(|e| e.code(), |()| 0)
    })
}

/// End the core of `run`. `by_user`: the user's Stop (the page's or the notification's), which also keeps mining off
/// for the next start of the app.
pub fn stop(run: Run, by_user: bool) {
    with((), |c| c.stop_for(token(run), by_user));
}

/// The phone holds the miner of `run` for a while: its core ends, mining stays on ([`Controller::idle_for`]).
pub fn idle(run: Run) {
    with((), |c| c.idle_for(token(run)));
}

/// The miner's process kept ending unexpectedly: mining off, and the page says why ([`Controller::give_up`]).
pub fn give_up() {
    with((), Controller::give_up);
}

/// Whether the miner may come back unattended (a reboot, an update, Android ending its process).
pub fn resumable() -> bool {
    with(false, Controller::may_resume_unattended)
}

/// The phone holds the miner (a [`Pause`] code) or lets it go (0).
pub fn set_pause(run: Run, code: i32) {
    with((), |c| c.set_pause_for(token(run), Pause::from_code(code)));
}

/// The phase's code.
pub fn state() -> i32 {
    with(0, |c| c.brief().0)
}

/// The hash rate in hashes a second.
pub fn hashrate() -> f64 {
    with(0.0, |c| c.brief().1)
}

/// Whether the miner holds while the phone is not charging.
pub fn charging_only() -> bool {
    with(true, Controller::charging_only)
}

/// Whether the user has mining on.
pub fn wanted() -> bool {
    with(false, Controller::wanted)
}

/// The JNI names of `org.lataris.miner.NativeMiner`: `JNIEnv*` and `jclass` in, plain values (`jint` is `i32`,
/// `jboolean` is `u8`, `jdouble` is `f64`); the two that take text use the `jni` crate.
#[cfg(target_os = "android")]
mod exports {
    use std::ffi::c_void;

    use ::jni::JNIEnv;
    use ::jni::objects::{JClass, JString};
    use ::jni::sys::jstring;

    fn text(env: &mut JNIEnv<'_>, s: &JString<'_>) -> Option<String> {
        env.get_string(s).ok().map(Into::into)
    }

    /// Create the controller over the data folder `dir` (logging first, so its lines reach logcat).
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_lataris_miner_NativeMiner_nativeInit(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
    ) -> u8 {
        android_logger::init_once(
            android_logger::Config::default()
                .with_max_level(log::LevelFilter::Info)
                .with_tag("lataris-miner"),
        );
        let Some(dir) = text(&mut env, &dir) else {
            return 0;
        };
        super::init(std::path::Path::new(&dir));
        1
    }

    /// A request of the window, answered as JSON (null only if the answer cannot be made into a Java string).
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_lataris_miner_NativeMiner_nativeCall(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        op: JString<'_>,
        body: JString<'_>,
    ) -> jstring {
        let op = text(&mut env, &op).unwrap_or_default();
        let body = text(&mut env, &body).unwrap_or_default();
        let answer = super::call(&op, &body);
        env.new_string(answer)
            .map_or(std::ptr::null_mut(), JString::into_raw)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_lataris_miner_NativeMiner_nativeStart(
        _env: *mut c_void,
        _class: *mut c_void,
        run: i64,
    ) -> i32 {
        super::start(run)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_lataris_miner_NativeMiner_nativeStop(
        _env: *mut c_void,
        _class: *mut c_void,
        run: i64,
        by_user: u8,
    ) {
        super::stop(run, by_user != 0);
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_lataris_miner_NativeMiner_nativeSetPause(
        _env: *mut c_void,
        _class: *mut c_void,
        run: i64,
        code: i32,
    ) {
        super::set_pause(run, code);
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_lataris_miner_NativeMiner_nativeIdle(
        _env: *mut c_void,
        _class: *mut c_void,
        run: i64,
    ) {
        super::idle(run);
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_lataris_miner_NativeMiner_nativeGiveUp(
        _env: *mut c_void,
        _class: *mut c_void,
    ) {
        super::give_up();
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_lataris_miner_NativeMiner_nativeResumable(
        _env: *mut c_void,
        _class: *mut c_void,
    ) -> u8 {
        u8::from(super::resumable())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_lataris_miner_NativeMiner_nativeState(
        _env: *mut c_void,
        _class: *mut c_void,
    ) -> i32 {
        super::state()
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_lataris_miner_NativeMiner_nativeHashrate(
        _env: *mut c_void,
        _class: *mut c_void,
    ) -> f64 {
        super::hashrate()
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_lataris_miner_NativeMiner_nativeChargingOnly(
        _env: *mut c_void,
        _class: *mut c_void,
    ) -> u8 {
        u8::from(super::charging_only())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_lataris_miner_NativeMiner_nativeWanted(
        _env: *mut c_void,
        _class: *mut c_void,
    ) -> u8 {
        u8::from(super::wanted())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn before_the_app_has_started_the_service_gets_safe_answers() {
        // (The controller is installed once per process; this test module never installs one: tests/native_init.rs
        // does, in a process of its own.)
        assert!(call("status", "").contains("not ready"));
        assert_eq!(start(1), 3);
        assert_eq!(state(), 0);
        assert!(charging_only());
        assert!(!wanted());
        assert!(!resumable());
        stop(1, true);
        set_pause(1, 2);
        idle(1);
        give_up();
    }
}
