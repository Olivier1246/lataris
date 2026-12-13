//! `ltr-maker init --words-file`: the recovery words go to a new owner-only file (the deploy kit shows them once
//! and shreds the file: contrib/deploy/provision.sh), and neither the seed nor the words are ever overwritten.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::process::Command;

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ltr-maker"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn words_file_is_private_json_and_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let pass = d.join("pass");
    std::fs::write(&pass, "a password for this test only\n").unwrap();
    // Paths go into TOML basic strings, where a backslash (Windows' separator) starts an escape.
    let toml = |p: &std::path::Path| p.to_str().unwrap().replace('\\', "\\\\");
    let cfg = ltr_maker::config::EXAMPLE
        .replace("/var/lib/ltr-maker/maker.ltw", &toml(&d.join("maker.ltw")))
        .replace("/var/lib/ltr-maker", &toml(d))
        .replace(
            "/run/credentials/ltr-maker.service/passphrase",
            &toml(&pass),
        );
    let cfg_path = d.join("maker.toml");
    std::fs::write(&cfg_path, cfg).unwrap();
    let (c, w) = (cfg_path.to_str().unwrap(), d.join("words.json"));

    let out = run(&["init", "--config", c, "--words-file", w.to_str().unwrap()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let body = std::fs::read_to_string(&w).unwrap();
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        v["mnemonic"].as_str().unwrap().split_whitespace().count(),
        24
    );
    assert_eq!(v["passphrase"], "");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&w).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(d.join("maker.ltw"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    // The words the file holds are the seed's: the identity is the same from them.
    assert!(run(&["identity", "--config", c]).status.success());

    // Neither the seed nor the words are overwritten.
    let again = run(&["init", "--config", c, "--words-file", w.to_str().unwrap()]);
    assert!(!again.status.success());
    assert_eq!(std::fs::read_to_string(&w).unwrap(), body);
    std::fs::remove_file(d.join("maker.ltw")).unwrap();
    let kept = run(&["init", "--config", c, "--words-file", w.to_str().unwrap()]);
    assert!(
        !kept.status.success(),
        "words not yet taken offline must be kept"
    );
    assert!(
        !d.join("maker.ltw").exists(),
        "no seed is made when its words cannot be written"
    );
    assert_eq!(std::fs::read_to_string(&w).unwrap(), body);
}
