//! An PSLT (partially signed transaction) from another machine: binary and base64.
#![no_main]
use libfuzzer_sys::fuzz_target;
use ltr_primitives::encode::{Encode, decode};
use ltr_wallet::Pslt;

/// The byte after the magic `pslt\xff`.
const VERSION_AT: usize = 5;

fuzz_target!(|data: &[u8]| {
    // Version 1 is still read and written as version 2 (pslt.rs, `VERSION`): the byte-exact rule
    // holds for what this version writes, and a version 1 PSLT reaches it in one step, unchanged.
    let read = if data.get(VERSION_AT) == Some(&1) {
        decode::<Pslt>(data).ok().inspect(|f| {
            let again = ltr_fuzz::round_trip::<Pslt>(&f.encode());
            assert_eq!(
                again.as_ref(),
                Some(f),
                "a version 1 PSLT changes when written as version 2"
            );
        })
    } else {
        ltr_fuzz::round_trip::<Pslt>(data)
    };
    if let Some(f) = read {
        assert_eq!(
            Pslt::from_base64(&f.to_base64())
                .ok()
                .map(|g| g.to_base64()),
            Some(f.to_base64())
        );
    }
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = Pslt::from_base64(s);
    }
});
