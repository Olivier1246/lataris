//! What a program with no console and no window of its own yet needs to speak to the person: the
//! system's message box, and the languages Windows shows its own text in.

use std::ptr;

use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW,
};

/// `text` as a NUL-terminated UTF-16 string; a NUL inside it would cut it short, so it goes.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16()
        .filter(|c| *c != 0)
        .chain(Some(0))
        .collect()
}

/// Show `text` in an error box titled `title` and wait until it is closed. The box runs on a thread
/// of its own: the caller may be inside its window's message loop, which must not be entered again
/// from there.
pub fn error_box(title: &str, text: &str) {
    let (title, text) = (wide(title), wide(text));
    let shown = std::thread::Builder::new().spawn(move || {
        // SAFETY: both strings are NUL-terminated and live for the call; no owner window is given.
        unsafe {
            MessageBoxW(
                ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
            );
        }
    });
    if let Ok(t) = shown {
        let _ = t.join();
    }
}

/// The languages Windows shows its own text in for this user, the preferred one first (`de-DE`,
/// `en-US`); empty when the system does not say.
pub fn ui_languages() -> Vec<String> {
    let mut count = 0u32;
    let mut len = 0u32;
    // SAFETY: with a null buffer and a length of 0 the call writes only the two counts.
    let sized = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &raw mut count,
            ptr::null_mut(),
            &raw mut len,
        )
    };
    let Ok(size) = usize::try_from(len) else {
        return Vec::new();
    };
    if sized == 0 || size == 0 {
        return Vec::new();
    }
    let mut names = vec![0u16; size];
    // SAFETY: `names` holds the `len` characters it says it does.
    let read = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &raw mut count,
            names.as_mut_ptr(),
            &raw mut len,
        )
    };
    if read == 0 {
        return Vec::new();
    }
    // Each name ends in a NUL, and an empty one ends the list.
    names
        .split(|c| *c == 0)
        .filter(|n| !n.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_names_a_language() {
        let all = ui_languages();
        assert!(!all.is_empty(), "Windows always has one");
        for l in &all {
            assert!(
                l.len() >= 2 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
                "{all:?}"
            );
        }
    }

    #[test]
    fn a_text_ends_at_its_end() {
        assert_eq!(wide("a\0b"), [97, 98, 0]);
    }
}
