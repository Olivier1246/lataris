//! What the foreground service (Kotlin, `MiningService`) calls: JNI functions of `NativeMiner`, all with plain
//! numbers, so no JNI environment is touched. The service runs them on its own thread, never the UI thread: starting
//! the core takes a while.
//!
//! Codes: the pause reasons are [`crate::controller::Pause::from_code`]; a start answers 0 (running), 1 (no usable
//! address), 2 (the core refused), 3 (the app is not ready); a state is 0 stopped, 1 starting, 2 reading headers,
//! 3 mining, 4 held, 5 failed, 6 the phone's clock is wrong.

use std::sync::{Arc, OnceLock};

use crate::controller::{Controller, Pause};

static CONTROLLER: OnceLock<Arc<Controller>> = OnceLock::new();

/// The app's controller, for the service's calls. Set once, when the app starts.
pub fn install(controller: Arc<Controller>) {
    let _ = CONTROLLER.set(controller);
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
/// `jboolean` is `u8`, `jdouble` is `f64`).
#[cfg(target_os = "android")]
mod jni {
    use std::ffi::c_void;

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
        // (The controller is installed once per process; this test module never installs one.)
        assert_eq!(start(1), 3);
        assert_eq!(state(), 0);
        assert!(charging_only());
        assert!(!wanted());
        stop(1, true);
        set_pause(1, 2);
    }
}
