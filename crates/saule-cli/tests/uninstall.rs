//! `www/public/uninstall.sh` and `saule uninstall`, against a scratch `HOME`
//! that the installer's own code filled: its `write_env_file` and
//! `add_to_rc`, taken out of `install.sh`, so a change to what the installer
//! writes is a change these tests see. Nothing here touches a real install.
//!
//! Every script runs in a session of its own, with no controlling
//! terminal, so the question about installed packages cannot wait on one.
#![cfg(unix)]

use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn public(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../www/public")
        .join(file)
}

/// The installer's steps that write files, run as `main` runs them, with a
/// stand-in for the two binaries and an installed package.
const FILL: &str = r#"set -eu
eval "$(sed -n '/^say() /p; /^write_env_file() {/,/^}/p; /^add_to_rc() {/,/^}/p' "$INSTALLER")"
saule_home="${SAULE_HOME:-$HOME/.saule}"
mkdir -p "$saule_home/bin" "$saule_home/native_packages" "$saule_home/tmp"
printf '#!/bin/sh\n' > "$saule_home/bin/saule"
printf '#!/bin/sh\n' > "$saule_home/bin/saule-lsp"
printf 'stable\n' > "$saule_home/channel"
mkdir -p "$saule_home/packages/github.com/o/r/main" "$saule_home/installed/github.com/o"
printf 'kind: source\n' > "$saule_home/installed/github.com/o/r"
printf '{}' > "$saule_home/update-notice-stable.json"
write_env_file "$saule_home"
line=". \"$saule_home/env\""
add_to_rc "$HOME/.zshrc"   "$line"
add_to_rc "$HOME/.bashrc"  "$line"
add_to_rc "$HOME/.profile" "$line"
if [ -d "$HOME/.config/fish" ]; then
    mkdir -p "$HOME/.config/fish/conf.d"
    printf 'fish_add_path -g %s/bin\n' "$saule_home" > "$HOME/.config/fish/conf.d/saule.fish"
fi
"#;

const ZSHRC: &str = "export EDITOR=vi\nalias ll='ls -l'\n";
const BASHRC: &str = "# bash\n\nexport A=1\n\n";

struct Scratch {
    root: PathBuf,
}

impl Scratch {
    /// A `HOME` with a .zshrc, a .bashrc and fish, and Saule installed in
    /// it as the installer would.
    fn installed(test: &str) -> Scratch {
        let root = std::env::temp_dir().join(format!(
            "saule-uninstall-test-{test}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("home/.config/fish")).unwrap();
        fs::write(root.join("home/.zshrc"), ZSHRC).unwrap();
        fs::write(root.join("home/.bashrc"), BASHRC).unwrap();
        let s = Scratch { root };
        let out = s.detached(
            s.command("sh")
                .args(["-c", FILL])
                .env("INSTALLER", public("install.sh")),
        );
        assert!(out.status.success(), "{}", text(&out));
        assert!(s.saule_home().join("env").is_file());
        assert!(read(&s.home().join(".zshrc")).contains("/.saule/env\""));
        s
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn saule_home(&self) -> PathBuf {
        self.home().join(".saule")
    }

    /// `program` with this `HOME` and none of the uninstaller's settings
    /// from the environment the tests run in.
    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut cmd = Command::new(program);
        cmd.env("HOME", self.home())
            .env_remove("SAULE_HOME")
            .env_remove("SAULE_UNINSTALL_YES")
            .env_remove("SAULE_KEEP_PACKAGES")
            .stdin(Stdio::null());
        cmd
    }

    /// `cmd`'s output, run in a session of its own.
    fn detached(&self, cmd: &mut Command) -> Output {
        // SAFETY: setsid is async-signal-safe and touches no memory.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        cmd.output().unwrap()
    }

    fn uninstall(&self, args: &[&str]) -> Output {
        self.detached(self.command("sh").arg(public("uninstall.sh")).args(args))
    }

    /// The rc files, as the test wrote them before the install.
    fn assert_profiles_restored(&self) {
        assert_eq!(read(&self.home().join(".zshrc")), ZSHRC);
        assert_eq!(read(&self.home().join(".bashrc")), BASHRC);
        assert!(!self.home().join(".profile").exists());
        assert!(!self.home().join(".config/fish/conf.d/saule.fish").exists());
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn yes_removes_everything_the_installer_wrote() {
    let s = Scratch::installed("yes");
    let out = s.uninstall(&["--yes"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(!s.saule_home().exists(), "{}", text(&out));
    s.assert_profiles_restored();
}

#[test]
fn a_second_run_finds_nothing_and_changes_nothing() {
    let s = Scratch::installed("twice");
    assert!(s.uninstall(&["--yes"]).status.success());
    let out = s.uninstall(&["--yes"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("nothing to remove"), "{}", text(&out));
    s.assert_profiles_restored();
}

#[test]
fn without_a_terminal_installed_packages_stay() {
    let s = Scratch::installed("no-terminal");
    let out = s.uninstall(&[]);
    assert!(out.status.success(), "{}", text(&out));
    let home = s.saule_home();
    assert!(home.join("packages/github.com/o/r/main").is_dir());
    assert!(home.join("installed/github.com/o/r").is_file());
    for gone in ["bin", "env", "channel", "tmp", "update-notice-stable.json"] {
        assert!(!home.join(gone).exists(), "{gone} is still there");
    }
    s.assert_profiles_restored();
}

#[test]
fn keep_packages_keeps_them_and_what_is_not_saules() {
    let s = Scratch::installed("keep");
    fs::create_dir(s.saule_home().join("backup")).unwrap();
    let out = s.uninstall(&["--keep-packages", "--yes"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(s.saule_home().join("packages").is_dir());
    assert!(s.saule_home().join("backup").is_dir());
    assert!(!s.saule_home().join("bin").exists());
}

#[test]
fn a_home_folder_is_never_taken_for_saule_home() {
    let s = Scratch::installed("refuse");
    let out = s.detached(
        s.command("sh")
            .arg(public("uninstall.sh"))
            .arg("--yes")
            .env("SAULE_HOME", s.home()),
    );
    assert!(!out.status.success(), "{}", text(&out));
    assert!(s.saule_home().join("bin/saule").is_file());
    assert!(read(&s.home().join(".zshrc")).contains("/.saule/env\""));
}

#[test]
fn a_folder_without_saule_is_left_alone() {
    let s = Scratch::installed("not-saule");
    let other = s.root.join("other");
    fs::create_dir_all(other.join("bin")).unwrap();
    fs::create_dir_all(other.join("tmp")).unwrap();
    fs::write(other.join("bin/tool"), "").unwrap();
    let out = s.detached(
        s.command("sh")
            .arg(public("uninstall.sh"))
            .arg("--yes")
            .env("SAULE_HOME", &other),
    );
    assert!(out.status.success(), "{}", text(&out));
    assert!(other.join("bin/tool").is_file());
    assert!(other.join("tmp").is_dir());
    assert!(s.saule_home().join("bin/saule").is_file());
}

#[test]
fn saule_uninstall_runs_the_same_steps() {
    let s = Scratch::installed("command");
    let out = s.detached(
        s.command(env!("CARGO_BIN_EXE_saule"))
            .args(["uninstall", "--yes"]),
    );
    assert!(out.status.success(), "{}", text(&out));
    assert!(!s.saule_home().exists(), "{}", text(&out));
    s.assert_profiles_restored();
}
