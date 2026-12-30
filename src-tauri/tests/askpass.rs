//! The app answers `ssh` with the secret of a tunnel on Windows, which cannot
//! run a shell script. Run as the built program, as `ssh` would run it.

use std::process::{Command, Stdio};

/// A copy of the app in a folder with a space in its name, as an installed one may be.
fn installed(dir: &std::path::Path) -> std::path::PathBuf {
    let folder = dir.join("Program Files");
    std::fs::create_dir(&folder).unwrap();
    let app = folder.join(format!("recordpro{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(env!("CARGO_BIN_EXE_recordpro"), &app).unwrap();
    app
}

#[test]
fn run_as_askpass_it_prints_the_secret_and_exits() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(installed(dir.path()))
        .env("RECORDPRO_ASKPASS", "1")
        .env("RECORDPRO_SSH_SECRET", "s3cret with spaces")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout), "s3cret with spaces\n");
}

#[test]
fn openssh_takes_a_passphrase_from_it() {
    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("key");
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "correct horse", "-f"])
        .arg(&key)
        .status()
        .unwrap();
    assert!(made.success());
    // Reading the public half needs the passphrase, which only askpass can give.
    let out = Command::new("ssh-keygen")
        .args(["-y", "-f"])
        .arg(&key)
        .stdin(Stdio::null())
        .env("SSH_ASKPASS", installed(dir.path()))
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("DISPLAY", "recordpro")
        .env("RECORDPRO_ASKPASS", "1")
        .env("RECORDPRO_SSH_SECRET", "correct horse")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("ssh-ed25519 "));
}
