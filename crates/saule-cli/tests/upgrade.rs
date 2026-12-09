//! `saule upgrade`, run against a stand-in installer (`SAULE_INSTALLER`), so
//! nothing here reaches the network or touches a real install. The stand-in
//! speaks the installer's protocol: `SAULE_RESOLVE_ONLY=1` prints the version
//! it would install, and otherwise it writes `saule` and `saule-lsp` into
//! `SAULE_HOME/bin` as scripts that report that version.
//!
//! It writes them beside the target and renames them into place, as the real
//! installer does: the `saule` being replaced is the one running, and Linux
//! refuses to open a running program's file for writing ("Text file busy").
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const INSTALLER: &str = r#"#!/bin/sh
set -eu
# Understands SAULE_RESOLVE_ONLY.
version="${SAULE_VERSION:-$FAKE_NEWEST}"
if [ "${SAULE_RESOLVE_ONLY:-}" = "1" ]; then
    printf '%s\n' "$version"
    exit 0
fi
mkdir -p "$SAULE_HOME/bin"
for b in saule saule-lsp; do
    printf '#!/bin/sh\necho "saule %s"\n' "$version" > "$SAULE_HOME/bin/.$b.new"
    chmod +x "$SAULE_HOME/bin/.$b.new"
    mv -f "$SAULE_HOME/bin/.$b.new" "$SAULE_HOME/bin/$b"
done
printf '%s\n' "${SAULE_CHANNEL:-}" > "$SAULE_HOME/installed-with-channel"
echo "saule: installed $version"
"#;

struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new(test: &str) -> Scratch {
        let root =
            std::env::temp_dir().join(format!("saule-upgrade-test-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("home")).unwrap();
        fs::write(root.join("install.sh"), INSTALLER).unwrap();
        Scratch { root }
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    /// A copy of this build's saule at `dir/saule`, to be upgraded.
    fn saule_in(&self, dir: &Path) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let exe = dir.join("saule");
        fs::copy(env!("CARGO_BIN_EXE_saule"), &exe).unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        exe
    }

    fn upgrade(&self, exe: &Path, newest: &str, args: &[&str]) -> Output {
        run(Command::new(exe)
            .arg("upgrade")
            .args(args)
            .env("SAULE_HOME", self.home())
            .env("SAULE_INSTALLER", self.root.join("install.sh"))
            .env("FAKE_NEWEST", newest)
            .stdin(Stdio::null()))
    }
}

/// Run `cmd`, waiting out "Text file busy". On Linux a binary this test just
/// copied can still be open in a process another test is starting, between
/// its fork and its exec, and exec then fails for that instant.
fn run(cmd: &mut Command) -> Output {
    const ETXTBSY: i32 = 26;
    for _ in 0..100 {
        match cmd.output() {
            Err(e) if e.raw_os_error() == Some(ETXTBSY) => {
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            result => return result.expect("run saule"),
        }
    }
    cmd.output().expect("run saule")
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn reports(exe: &Path) -> String {
    let out = run(Command::new(exe).arg("--version"));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// This build's version, as `saule --version` gives it, and whether it is a
/// development build.
fn this_version() -> (String, bool) {
    let full = reports(Path::new(env!("CARGO_BIN_EXE_saule")));
    let full = full.trim_start_matches("saule ").to_string();
    let dev = full.contains("-dev");
    (full.split('-').next().unwrap().to_string(), dev)
}

#[test]
fn check_reports_a_newer_release_and_exits_1() {
    let s = Scratch::new("check-newer");
    let exe = s.saule_in(&s.root.join("elsewhere"));
    let out = s.upgrade(&exe, "99.1", &["--check"]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("99.1 (stable channel)"),
        "{}",
        text(&out)
    );
    // Nothing was installed.
    assert!(!s.home().join("bin").exists());
}

#[test]
fn check_on_a_build_newer_than_the_release_exits_0() {
    let s = Scratch::new("check-ahead");
    let exe = s.saule_in(&s.root.join("elsewhere"));
    let out = s.upgrade(&exe, "1.0", &["--check"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(
        text(&out).contains("newer than the newest release"),
        "{}",
        text(&out)
    );
}

#[test]
fn check_with_a_channel_whose_release_is_older_is_not_behind() {
    let s = Scratch::new("check-older-channel");
    let exe = s.saule_in(&s.root.join("elsewhere"));
    let out = s.upgrade(&exe, "1.0", &["--check", "--channel", "latest"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(
        text(&out).contains("`saule upgrade --channel latest` installs it anyway"),
        "{}",
        text(&out)
    );
}

#[test]
fn the_newest_release_already_installed_is_left_alone() {
    let (version, dev) = this_version();
    let s = Scratch::new("up-to-date");
    let exe = s.saule_in(&s.home().join("bin"));
    let out = s.upgrade(&exe, &version, &[]);
    assert!(out.status.success(), "{}", text(&out));
    if dev {
        // A development build is replaced by the release it was heading for.
        assert_eq!(reports(&exe), format!("saule {version}"));
    } else {
        assert!(text(&out).contains("nothing to do"), "{}", text(&out));
        assert!(!reports(&exe).is_empty());
    }
}

#[test]
fn the_installers_own_copy_is_upgraded_by_the_installer() {
    let s = Scratch::new("managed");
    let exe = s.saule_in(&s.home().join("bin"));
    let out = s.upgrade(&exe, "99.1", &["--channel", "latest"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("saule: installed 99.1"),
        "{}",
        text(&out)
    );
    assert_eq!(reports(&exe), "saule 99.1");
    let channel = fs::read_to_string(s.home().join("installed-with-channel")).unwrap();
    assert_eq!(channel.trim(), "latest");
}

#[test]
fn another_copy_is_not_overwritten_without_a_terminal_to_ask_on() {
    let s = Scratch::new("unmanaged-no");
    let exe = s.saule_in(&s.root.join("elsewhere"));
    let before = reports(&exe);
    let out = s.upgrade(&exe, "99.1", &[]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("The installer did not put it there"),
        "{}",
        text(&out)
    );
    assert!(text(&out).contains("--yes"), "{}", text(&out));
    assert_eq!(reports(&exe), before);
}

#[test]
fn another_copy_and_its_language_server_are_overwritten_with_yes() {
    let s = Scratch::new("unmanaged-yes");
    let dir = s.root.join("elsewhere");
    let exe = s.saule_in(&dir);
    let lsp = dir.join("saule-lsp");
    fs::write(&lsp, "#!/bin/sh\necho old\n").unwrap();
    fs::set_permissions(&lsp, fs::Permissions::from_mode(0o755)).unwrap();

    let out = s.upgrade(&exe, "99.1", &["--yes"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("saule 99.1 is installed at"),
        "{}",
        text(&out)
    );
    assert_eq!(reports(&exe), "saule 99.1");
    assert_eq!(reports(&lsp), "saule 99.1");
    // The installer's scratch home is not this one: nothing landed in SAULE_HOME.
    assert!(!s.home().join("bin").exists());
}

#[test]
fn an_installer_that_cannot_resolve_is_refused_before_it_installs() {
    let s = Scratch::new("old-installer");
    fs::write(s.root.join("install.sh"), "#!/bin/sh\necho installing\n").unwrap();
    let exe = s.saule_in(&s.home().join("bin"));
    let out = s.upgrade(&exe, "99.1", &[]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(
        text(&out).contains("cannot say which version"),
        "{}",
        text(&out)
    );
    assert!(!text(&out).contains("installing"), "{}", text(&out));
}

#[test]
fn a_version_that_is_not_a_release_number_is_refused() {
    let s = Scratch::new("bad-version");
    let exe = s.saule_in(&s.root.join("elsewhere"));
    let out = s.upgrade(&exe, "99.1", &["--version", "latest"]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(
        text(&out).contains("not a Saule release number"),
        "{}",
        text(&out)
    );
}
