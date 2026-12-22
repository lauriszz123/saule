//! `www/public/uninstall.ps1` and `saule uninstall` on Windows, against a
//! scratch `SAULE_HOME`. Its `bin` is on no Path, so the user Path is read
//! and left as it is.
#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn scratch(test: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "saule-uninstall-test-{test}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    let home = root.join("saule");
    fs::create_dir_all(home.join("bin")).unwrap();
    fs::create_dir_all(home.join("native_packages")).unwrap();
    fs::create_dir_all(home.join("packages/github.com/o/r/main")).unwrap();
    fs::write(home.join("channel"), "stable").unwrap();
    root
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../www/public/uninstall.ps1")
}

#[test]
fn the_script_removes_a_saule_home() {
    let root = scratch("script");
    let home = root.join("saule");
    fs::write(home.join("bin/saule.exe"), "").unwrap();
    fs::create_dir(home.join("backup")).unwrap();
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(script())
        .env("SAULE_HOME", &home)
        .env("SAULE_UNINSTALL_YES", "1")
        .env_remove("SAULE_KEEP_PACKAGES")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    assert!(home.join("backup").is_dir(), "{}", text(&out));
    for gone in ["bin", "channel", "packages", "native_packages"] {
        assert!(!home.join(gone).exists(), "{gone}: {}", text(&out));
    }

    // A second run: nothing left to remove.
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(script())
        .env("SAULE_HOME", &home)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("nothing to remove"), "{}", text(&out));
    let _ = fs::remove_dir_all(&root);
}

/// The saule being uninstalled is the one running: the script waits for it
/// to exit, then removes it with the rest.
#[test]
fn saule_uninstall_removes_the_saule_that_ran_it() {
    let root = scratch("command");
    let home = root.join("saule");
    let exe = home.join("bin/saule.exe");
    fs::copy(env!("CARGO_BIN_EXE_saule"), &exe).unwrap();
    let out = Command::new(&exe)
        .args(["uninstall", "--yes"])
        .env("SAULE_HOME", &home)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    let deadline = Instant::now() + Duration::from_secs(60);
    while home.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(250));
    }
    assert!(!home.exists(), "{} is still there", home.display());
    let _ = fs::remove_dir_all(&root);
}
