//! Windows: the miner that is not in the installer.
//!
//! Antivirus software quarantines an unsigned CPU miner, so the Windows installer carries none
//! (docs/RELEASE.md, "Windows"). The release has the miner as a file of its own,
//! `lataris-miner-VERSION-x86_64-pc-windows-gnu.zip`, and a build with the `windows-miner` feature
//! knows the SHA-256 of the `ltr-miner.exe` that belongs to it (`LATARIS_WINDOWS_MINER_SHA256`, set
//! when the app is built). The person chooses the downloaded file; the app takes it only if its
//! SHA-256 is that one, copies it into its own `bin` folder, and checks the copy again before every
//! start. A file with any other hash is never copied and never run.
//!
//! The rules here are the same on every system (the functions take the expected hash as a
//! parameter), so they are tested everywhere; only the Windows build ever has a hash.

use std::fmt::Write as _;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};

/// The SHA-256 of the `ltr-miner.exe` of this release, set by the build of a release
/// (`LATARIS_WINDOWS_MINER_SHA256`, 64 hexadecimal digits). Without it the card says the miner is
/// not available in this build.
pub const BUILT_IN_SHA256: Option<&str> = option_env!("LATARIS_WINDOWS_MINER_SHA256");

/// The largest file taken for the miner (the real one is about 3 MiB).
pub const MAX_SIZE: u64 = 64 << 20;

/// The hash this build expects, when it was given a valid one.
pub fn built_in() -> Option<String> {
    BUILT_IN_SHA256.and_then(normalise)
}

/// `hash` as 64 lower-case hexadecimal digits, or none if it is not a SHA-256.
pub fn normalise(hash: &str) -> Option<String> {
    let h = hash.trim().to_ascii_lowercase();
    (h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).then_some(h)
}

/// What a build that has no miner of its own needs: the hash of the one it accepts (none: no
/// miner can be accepted, and the card says so).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guard {
    /// The expected SHA-256 of `ltr-miner.exe`.
    pub expected: Option<String>,
}

/// The guard of this build: the Windows build with the `windows-miner` feature has one (the miner is
/// not in the installer); Linux and macOS builds carry their miner, so they have none.
pub fn guard() -> Option<Guard> {
    (cfg!(windows) && cfg!(feature = "windows-miner")).then(|| Guard {
        expected: built_in(),
    })
}

/// What the screen says about the miner's file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MinerFile {
    /// The miner is there and is the expected one (or the system has its own, unchecked miner).
    #[default]
    Ready,
    /// Not in the app's folder: the person chooses the downloaded file.
    Missing,
    /// This build has no hash to check a miner against.
    NotAvailable,
    /// The chosen file is not the miner of this release.
    WrongFile,
    /// The copy in the app's folder is no longer the file that was accepted.
    Changed,
    /// The copy was there and is gone or cannot be started: antivirus software removed or blocked it.
    Blocked,
    /// The chosen file is the miner, but it could not be copied into the app's folder.
    CopyFailed,
    /// The chosen file cannot be read (on another computer, a folder, too large, no access): not
    /// a judgement of the file, so not "wrong file".
    Unreadable,
}

/// The SHA-256 of `bytes`, as lower-case hexadecimal.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().fold(String::with_capacity(64), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    })
}

/// The file's content, at most [`MAX_SIZE`] bytes of it.
fn read_capped(path: &Path) -> io::Result<Vec<u8>> {
    let file = fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.take(MAX_SIZE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the file is too large to be the miner",
        ));
    }
    Ok(bytes)
}

/// Whether `e` is what Windows answers when antivirus software or a policy has blocked a program:
/// `ERROR_VIRUS_INFECTED` (225), `ERROR_VIRUS_DELETED` (226) or `ERROR_ACCESS_DISABLED_BY_POLICY`
/// (1260, "this program is blocked by group policy", which is how some security products block one).
pub fn antivirus_error(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(225 | 226 | 1260))
}

/// Why a chosen file was not taken.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// It could not be read, or is too large to be the miner.
    Unreadable(String),
    /// Antivirus software or a policy blocked reading it ([`antivirus_error`]).
    Blocked,
    /// Its SHA-256 is not the expected one.
    WrongFile,
    /// It is the right file, but writing the copy failed.
    CopyFailed(String),
}

impl Refusal {
    /// What the screen shows for it.
    pub const fn file(&self) -> MinerFile {
        match self {
            Self::Unreadable(_) => MinerFile::Unreadable,
            Self::Blocked => MinerFile::Blocked,
            Self::WrongFile => MinerFile::WrongFile,
            Self::CopyFailed(_) => MinerFile::CopyFailed,
        }
    }
}

/// What a failure to read a chosen file is: antivirus software blocking it, or just unreadable.
fn refusal_of(e: io::Error) -> Refusal {
    if antivirus_error(&e) {
        Refusal::Blocked
    } else {
        Refusal::Unreadable(e.to_string())
    }
}

/// A chosen file that was read and is the expected miner: the bytes that were hashed, so the copy is
/// of exactly what was checked.
#[derive(Debug)]
pub struct Accepted(Vec<u8>);

/// Whether `path` names a file on another computer (`\\server\share\...`; on Windows also
/// `//server/share/...`): its bytes could change between the check and the copy, and reading it
/// would send the person's credentials to whoever the name points at.
pub fn is_network_path(path: &str, windows: bool) -> bool {
    path.starts_with("\\\\") || (windows && path.starts_with("//"))
}

/// Look at `chosen`: it must be a regular file on this computer, at most [`MAX_SIZE`] bytes, and its
/// SHA-256 must be `expected`. It is read once and what was read is what was hashed. Nothing is
/// written. This does the reading and hashing, so it runs on the caller's thread, not the
/// supervisor's.
pub fn vet(chosen: &Path, expected: &str) -> Result<Accepted, Refusal> {
    if is_network_path(&chosen.to_string_lossy(), cfg!(windows)) {
        return Err(Refusal::Unreadable(
            "a file on another computer is not taken".to_owned(),
        ));
    }
    let meta = fs::metadata(chosen).map_err(refusal_of)?;
    if !meta.is_file() {
        return Err(Refusal::Unreadable("not a regular file".to_owned()));
    }
    if meta.len() > MAX_SIZE {
        return Err(Refusal::Unreadable(
            "the file is too large to be the miner".to_owned(),
        ));
    }
    let bytes = read_capped(chosen).map_err(refusal_of)?;
    if sha256_hex(&bytes) != expected {
        return Err(Refusal::WrongFile);
    }
    Ok(Accepted(bytes))
}

/// Copy what [`vet`] accepted to `dest` (the app's `bin` folder): write exactly those bytes to
/// `<dest>.part` beside it, flush them to disk and move the copy onto `dest` in one step, so a file
/// named `ltr-miner.exe` there is always complete. A copy that was there is replaced.
pub fn install(accepted: &Accepted, dest: &Path) -> Result<(), Refusal> {
    let part = part_name(dest);
    let write = || -> io::Result<()> {
        if let Some(dir) = dest.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut f = fs::File::create(&part)?;
        f.write_all(&accepted.0)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&part, dest)
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&part);
        Refusal::CopyFailed(e.to_string())
    })
}

/// [`vet`] and [`install`] in one step.
pub fn accept(chosen: &Path, dest: &Path, expected: &str) -> Result<(), Refusal> {
    install(&vet(chosen, expected)?, dest)
}

/// `<dest>.part`: where the copy is written before it is moved.
fn part_name(dest: &Path) -> PathBuf {
    let mut name = dest.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

/// The state of the copy in the app's folder.
#[derive(Debug, PartialEq, Eq)]
pub enum Installed {
    /// It is there and its SHA-256 is the expected one.
    Ready,
    /// It is not there.
    Missing,
    /// It is there with another SHA-256.
    Changed,
    /// It cannot be read: antivirus software blocks it ([`antivirus_error`]).
    Blocked,
    /// It cannot be read for another reason.
    Unreadable(String),
}

/// Check the copy at `path` against `expected`: before every start, so a file that was changed,
/// replaced or removed after it was accepted is never run.
pub fn check(path: &Path, expected: &str) -> Installed {
    match read_capped(path) {
        Ok(bytes) if sha256_hex(&bytes) == expected => Installed::Ready,
        Ok(_) => Installed::Changed,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Installed::Missing,
        Err(e) if antivirus_error(&e) => Installed::Blocked,
        Err(e) => Installed::Unreadable(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    const MINER: &[u8] = b"MZ pretend this is ltr-miner.exe";

    fn expected() -> String {
        sha256_hex(MINER)
    }

    fn chosen(dir: &TempDir, bytes: &[u8]) -> PathBuf {
        let p = dir.path().join("Downloads").join("ltr-miner.exe");
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn sha256_is_the_standard_one() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn a_hash_is_64_hex_digits_in_lower_case() {
        let h = expected();
        assert_eq!(normalise(&h), Some(h.clone()));
        assert_eq!(
            normalise(&format!(" {}\n", h.to_ascii_uppercase())),
            Some(h)
        );
        assert_eq!(normalise(""), None);
        assert_eq!(normalise("abc"), None);
        assert_eq!(normalise(&"g".repeat(64)), None);
        assert_eq!(normalise(&"a".repeat(65)), None);
    }

    #[test]
    fn the_right_file_is_copied_into_the_app_folder() {
        let dir = TempDir::new("miner-accept");
        let src = chosen(&dir, MINER);
        let dest = dir.path().join("app").join("bin").join("ltr-miner.exe");
        accept(&src, &dest, &expected()).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), MINER);
        assert!(!part_name(&dest).exists(), "no half-written file is left");
        assert_eq!(check(&dest, &expected()), Installed::Ready);
        // The chosen file itself is untouched.
        assert_eq!(fs::read(&src).unwrap(), MINER);
    }

    #[test]
    fn another_file_is_refused_and_nothing_is_copied() {
        let dir = TempDir::new("miner-wrong");
        let dest = dir.path().join("bin").join("ltr-miner.exe");
        for bytes in [&b"something else"[..], b"", &MINER[..MINER.len() - 1]] {
            let src = chosen(&dir, bytes);
            assert_eq!(accept(&src, &dest, &expected()), Err(Refusal::WrongFile));
            assert!(!dest.exists());
            assert!(!part_name(&dest).exists());
        }
        // A file that is not there, and a folder.
        let missing = dir.path().join("none.exe");
        assert!(matches!(
            accept(&missing, &dest, &expected()),
            Err(Refusal::Unreadable(_))
        ));
        assert!(matches!(
            accept(dir.path(), &dest, &expected()),
            Err(Refusal::Unreadable(_))
        ));
        assert!(!dest.exists());
        assert_eq!(Refusal::WrongFile.file(), MinerFile::WrongFile);
        // Not being able to read a file is not a verdict on it: its own card text, not "wrong file".
        assert_eq!(
            Refusal::Unreadable(String::new()).file(),
            MinerFile::Unreadable
        );
        assert_eq!(Refusal::Blocked.file(), MinerFile::Blocked);
    }

    #[test]
    fn a_file_that_is_too_large_is_refused_unread() {
        let dir = TempDir::new("miner-large");
        let src = dir.path().join("big.exe");
        let f = fs::File::create(&src).unwrap();
        f.set_len(MAX_SIZE + 1).unwrap();
        drop(f);
        let dest = dir.path().join("bin").join("ltr-miner.exe");
        assert!(matches!(
            accept(&src, &dest, &expected()),
            Err(Refusal::Unreadable(_))
        ));
        assert!(!dest.exists());
    }

    #[test]
    fn a_file_on_another_computer_is_refused_before_it_is_opened() {
        for p in [
            "\\\\server\\share\\ltr-miner.exe",
            "\\\\?\\UNC\\server\\share\\ltr-miner.exe",
            "\\\\localhost\\c$\\ltr-miner.exe",
        ] {
            assert!(is_network_path(p, false), "{p}");
            assert!(is_network_path(p, true), "{p}");
        }
        assert!(is_network_path("//server/share/ltr-miner.exe", true));
        // On Unix `//x` is an ordinary path.
        assert!(!is_network_path("//server/share/ltr-miner.exe", false));
        for p in [
            "C:\\Users\\you\\ltr-miner.exe",
            "/home/you/ltr-miner.exe",
            "D:/ltr-miner.exe",
        ] {
            assert!(!is_network_path(p, true), "{p}");
        }
    }

    #[test]
    fn what_cannot_be_read_is_blocked_by_antivirus_or_unreadable_never_a_wrong_file() {
        for code in [225, 226, 1260] {
            assert_eq!(
                refusal_of(io::Error::from_raw_os_error(code)),
                Refusal::Blocked,
                "{code}"
            );
        }
        for e in [
            io::Error::from_raw_os_error(5),
            io::Error::from(io::ErrorKind::NotFound),
            io::Error::new(
                io::ErrorKind::InvalidData,
                "the file is too large to be the miner",
            ),
        ] {
            let r = refusal_of(e);
            assert!(matches!(r, Refusal::Unreadable(_)), "{r:?}");
            assert_eq!(r.file(), MinerFile::Unreadable);
        }
        // A network path, a folder and a file that is not there are all "could not be read".
        let dir = TempDir::new("miner-unreadable");
        for p in [
            PathBuf::from("\\\\server\\share\\ltr-miner.exe"),
            dir.path().to_path_buf(),
            dir.path().join("none.exe"),
        ] {
            assert_eq!(
                vet(&p, &expected()).unwrap_err().file(),
                MinerFile::Unreadable
            );
        }
    }

    #[test]
    fn vetting_writes_nothing_and_a_folder_or_a_big_file_is_not_read() {
        let dir = TempDir::new("miner-vet");
        let good = chosen(&dir, MINER);
        assert!(vet(&good, &expected()).is_ok());
        assert!(matches!(
            vet(dir.path(), &expected()),
            Err(Refusal::Unreadable(_))
        ));
        let big = dir.path().join("big.exe");
        fs::File::create(&big)
            .unwrap()
            .set_len(MAX_SIZE + 1)
            .unwrap();
        let e = vet(&big, &expected()).unwrap_err();
        assert_eq!(
            e,
            Refusal::Unreadable("the file is too large to be the miner".to_owned())
        );
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            2,
            "only the two files made here"
        );
    }

    #[test]
    fn a_copy_that_was_there_is_replaced_whole_or_not_at_all() {
        let dir = TempDir::new("miner-replace");
        let dest = dir.path().join("bin").join("ltr-miner.exe");
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(&dest, b"an older copy").unwrap();
        assert_eq!(check(&dest, &expected()), Installed::Changed);
        // A wrong file leaves the old copy as it was.
        let wrong = chosen(&dir, b"wrong");
        assert_eq!(accept(&wrong, &dest, &expected()), Err(Refusal::WrongFile));
        assert_eq!(fs::read(&dest).unwrap(), b"an older copy");
        // The right one replaces it.
        let src = chosen(&dir, MINER);
        accept(&src, &dest, &expected()).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), MINER);
    }

    #[test]
    fn a_failed_copy_leaves_no_part_file_and_says_so() {
        let dir = TempDir::new("miner-copy-fails");
        let src = chosen(&dir, MINER);
        // The destination is a folder: the move onto it fails after the copy was written.
        let dest = dir.path().join("bin").join("ltr-miner.exe");
        fs::create_dir_all(&dest).unwrap();
        let r = accept(&src, &dest, &expected());
        assert!(matches!(r, Err(Refusal::CopyFailed(_))), "{r:?}");
        assert_eq!(r.unwrap_err().file(), MinerFile::CopyFailed);
        assert!(!part_name(&dest).exists());
        // The folder cannot be made: a file stands where it should be.
        let blocked = dir.path().join("file");
        fs::write(&blocked, b"x").unwrap();
        let r = accept(
            &src,
            &blocked.join("bin").join("ltr-miner.exe"),
            &expected(),
        );
        assert!(matches!(r, Err(Refusal::CopyFailed(_))), "{r:?}");
    }

    #[test]
    fn the_copy_is_checked_again_before_a_start() {
        let dir = TempDir::new("miner-check");
        let dest = dir.path().join("bin").join("ltr-miner.exe");
        assert_eq!(check(&dest, &expected()), Installed::Missing);
        accept(&chosen(&dir, MINER), &dest, &expected()).unwrap();
        assert_eq!(check(&dest, &expected()), Installed::Ready);
        // Changed after it was accepted (another program wrote to it).
        fs::write(&dest, b"MZ something else").unwrap();
        assert_eq!(check(&dest, &expected()), Installed::Changed);
        // Removed (antivirus software).
        fs::remove_file(&dest).unwrap();
        assert_eq!(check(&dest, &expected()), Installed::Missing);
        // A folder where the file should be cannot be read as one.
        fs::create_dir_all(&dest).unwrap();
        assert!(matches!(
            check(&dest, &expected()),
            Installed::Unreadable(_)
        ));
    }

    #[test]
    fn windows_says_antivirus_with_errors_225_226_and_1260() {
        assert!(antivirus_error(&io::Error::from_raw_os_error(225)));
        assert!(antivirus_error(&io::Error::from_raw_os_error(226)));
        assert!(antivirus_error(&io::Error::from_raw_os_error(1260)));
        assert!(!antivirus_error(&io::Error::from_raw_os_error(2)));
        assert!(!antivirus_error(&io::Error::from_raw_os_error(5)));
        assert!(!antivirus_error(&io::Error::other("no code")));
    }

    #[test]
    fn this_build_has_a_hash_only_when_the_release_gave_it_one() {
        // `cargo test` sets none; a release build sets 64 hex digits.
        assert_eq!(
            built_in().is_some(),
            BUILT_IN_SHA256.is_some_and(|h| normalise(h).is_some())
        );
    }
}
