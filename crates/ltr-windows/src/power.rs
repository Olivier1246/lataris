//! Whether the computer runs on its battery.

use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

/// `Some(true)` on battery, `Some(false)` on mains (a computer with no battery is), `None` when
/// Windows does not know.
pub fn on_battery() -> Option<bool> {
    let mut status = SYSTEM_POWER_STATUS {
        ACLineStatus: 255,
        BatteryFlag: 255,
        BatteryLifePercent: 255,
        SystemStatusFlag: 0,
        BatteryLifeTime: u32::MAX,
        BatteryFullLifeTime: u32::MAX,
    };
    // SAFETY: `status` is a writable structure of the type the call fills.
    if unsafe { GetSystemPowerStatus(&raw mut status) } == 0 {
        return None;
    }
    of_line(status.ACLineStatus)
}

/// `ACLineStatus`: 0 offline, 1 online, 255 unknown.
fn of_line(status: u8) -> Option<bool> {
    match status {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_is_battery_and_unknown_is_not_guessed() {
        assert_eq!(of_line(0), Some(true));
        assert_eq!(of_line(1), Some(false));
        assert_eq!(of_line(255), None);
        // The call itself answers on any Windows; what it says is the machine's.
        let _ = on_battery();
    }
}
