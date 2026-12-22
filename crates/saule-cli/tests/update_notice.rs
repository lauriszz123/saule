//! Terminal-facing update notices, using a local stand-in for the installer.
#![cfg(unix)]

use std::fs::{self, File};
use std::io::{self, Read};
use std::os::fd::FromRawFd;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::{Barrier, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct Scratch(PathBuf);

impl Scratch {
    fn new(test: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("update-notice-{test}-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_saule"));
        cmd.arg("--version")
            .env("SAULE_HOME", &self.0)
            .env("SAULE_INSTALLER", self.0.join("installer.sh"))
            // The tests run a development build, which skips the check
            // without this.
            .env("SAULE_UPDATE_CHECK_IN_DEV", "1")
            .env_remove("CI")
            .env_remove("SAULE_NO_UPDATE_CHECK");
        cmd
    }

    fn seed(&self, version: &str) {
        self.seed_checked(version, 0);
    }

    /// A cache whose last check was `age` seconds ago and found `version`.
    fn seed_checked(&self, version: &str, age: u64) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        fs::write(
            self.0.join("update-notice-stable.json"),
            serde_json::json!({"checked_at": now - age, "latest": version}).to_string(),
        )
        .unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn terminal(cmd: &mut Command) -> (Output, String) {
    // Serialize PTY allocation with child spawn: openpty does not set CLOEXEC.
    static SPAWN: Mutex<()> = Mutex::new(());
    let guard = SPAWN.lock().unwrap();
    let (mut master, mut slave) = (-1, -1);
    // SAFETY: the pointers are writable file descriptor slots; null means
    // defaults for the terminal name, settings, and size.
    assert_eq!(
        unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        },
        0,
        "{}",
        io::Error::last_os_error()
    );
    // SAFETY: successful openpty returned two owned descriptors.
    let (mut master, slave) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) };
    use std::os::fd::AsRawFd;
    for fd in [master.as_raw_fd(), slave.as_raw_fd()] {
        // SAFETY: both file descriptors are live and owned by this function.
        assert_eq!(
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) },
            0
        );
    }
    let child = cmd
        .stderr(Stdio::from(slave))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    drop(guard);
    let out = child.wait_with_output().unwrap();
    // Keep the slave open while draining: macOS can discard unread output
    // on last close. The child has exited, so there are no future writes.
    // SAFETY: this is the live PTY master descriptor.
    assert_eq!(
        unsafe { libc::fcntl(master.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) },
        0
    );
    let mut stderr = Vec::new();
    if let Err(err) = master.read_to_end(&mut stderr) {
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
    }
    cmd.stderr(Stdio::null());
    assert!(out.status.success());
    (out, String::from_utf8(stderr).unwrap())
}

#[test]
fn terminal_only_notices_and_no_repeat() {
    let scratch = Scratch::new("terminal");
    scratch.seed("99.1");
    assert!(scratch.command().output().unwrap().stderr.is_empty());
    assert!(terminal(scratch.command().env("CI", "")).1.is_empty());
    assert!(
        terminal(scratch.command().env("SAULE_NO_UPDATE_CHECK", "1"))
            .1
            .is_empty()
    );
    let (out, stderr) = terminal(&mut scratch.command());
    let installed = String::from_utf8(out.stdout).unwrap();
    assert!(installed.starts_with("saule ") && !installed.contains("notice:"));
    assert!(
        stderr.contains("notice: saule 99.1 is available"),
        "{stderr}"
    );
    assert!(terminal(&mut scratch.command()).1.is_empty());
    scratch.seed("99.2");
    assert!(
        terminal(&mut scratch.command())
            .1
            .contains("saule 99.2 is available")
    );
}

#[test]
fn foreground_does_not_wait_for_the_channel_aware_installer() {
    let scratch = Scratch::new("worker");
    fs::write(scratch.0.join("channel"), "latest\n").unwrap();
    fs::write(
        scratch.0.join("installer.sh"),
        r#"#!/bin/sh
set -eu
[ "$SAULE_RESOLVE_ONLY" = 1 ]
[ "$SAULE_CHANNEL" = latest ]
printf 'check\n' >> "$SAULE_HOME/attempts"
while [ ! -f "$SAULE_HOME/finish-check" ]; do sleep 0.05; done
printf '99.3\n'
"#,
    )
    .unwrap();
    let started = Instant::now();
    let (_, stderr) = terminal(&mut scratch.command());
    assert!(stderr.is_empty());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "foreground waited for installer"
    );
    assert!(terminal(&mut scratch.command()).1.is_empty());
    fs::write(scratch.0.join("finish-check"), "").unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if terminal(&mut scratch.command())
            .1
            .contains("saule 99.3 is available")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "background worker did not cache the release"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(terminal(&mut scratch.command()).1.is_empty());
    assert_eq!(
        fs::read_to_string(scratch.0.join("attempts")).unwrap(),
        "check\n"
    );
}

#[test]
fn failed_checks_stay_silent_and_are_throttled() {
    let scratch = Scratch::new("offline");
    fs::write(
        scratch.0.join("installer.sh"),
        r#"#!/bin/sh
[ "$SAULE_RESOLVE_ONLY" = 1 ] || exit 2
printf 'check\n' >> "$SAULE_HOME/attempts"
echo 'network unavailable' >&2
exit 1
"#,
    )
    .unwrap();
    let (_, stderr) = terminal(&mut scratch.command());
    assert!(stderr.is_empty());
    let deadline = Instant::now() + Duration::from_secs(8);
    while !scratch.0.join("attempts").exists() {
        assert!(Instant::now() < deadline, "worker never ran");
        std::thread::sleep(Duration::from_millis(50));
    }
    for _ in 0..3 {
        assert!(terminal(&mut scratch.command()).1.is_empty());
    }
    assert_eq!(
        fs::read_to_string(scratch.0.join("attempts")).unwrap(),
        "check\n"
    );
}

fn parallel_invocations(scratch: &Scratch) -> Vec<String> {
    const COUNT: usize = 24;
    let barrier = Barrier::new(COUNT);
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..COUNT)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    terminal(&mut scratch.command()).1
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .collect()
    })
}

#[test]
fn twenty_four_concurrent_commands_announce_exactly_once() {
    let scratch = Scratch::new("concurrent-notice");
    scratch.seed("99.1");
    let notices = parallel_invocations(&scratch);
    assert_eq!(
        notices
            .iter()
            .filter(|s| s.contains("saule 99.1 is available"))
            .count(),
        1
    );
    assert!(terminal(&mut scratch.command()).1.is_empty());
}

#[test]
fn concurrent_cold_cache_recovers_from_corruption_with_one_worker() {
    let scratch = Scratch::new("concurrent-refresh");
    fs::write(scratch.0.join("update-notice-stable.json"), b"{broken json").unwrap();
    fs::write(
        scratch.0.join("installer.sh"),
        r#"#!/bin/sh
set -eu
[ "$SAULE_RESOLVE_ONLY" = 1 ]
[ "$SAULE_CHANNEL" = stable ]
printf 'check\n' >> "$SAULE_HOME/attempts"
while [ ! -f "$SAULE_HOME/finish-check" ]; do sleep 0.05; done
printf '99.4\n'
"#,
    )
    .unwrap();
    assert!(parallel_invocations(&scratch).iter().all(String::is_empty));
    fs::write(scratch.0.join("finish-check"), "").unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if terminal(&mut scratch.command())
            .1
            .contains("saule 99.4 is available")
        {
            break;
        }
        assert!(Instant::now() < deadline, "corrupt cache did not recover");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        fs::read_to_string(scratch.0.join("attempts")).unwrap(),
        "check\n"
    );
}

#[test]
fn switching_channels_does_not_repeat_a_release() {
    let scratch = Scratch::new("channels");
    scratch.seed("99.1");
    fs::copy(
        scratch.0.join("update-notice-stable.json"),
        scratch.0.join("update-notice-latest.json"),
    )
    .unwrap();
    assert!(
        terminal(&mut scratch.command())
            .1
            .contains("99.1 is available")
    );
    fs::write(scratch.0.join("channel"), "latest\n").unwrap();
    assert!(terminal(&mut scratch.command()).1.is_empty());
    fs::write(scratch.0.join("channel"), "stable\n").unwrap();
    assert!(terminal(&mut scratch.command()).1.is_empty());
}

#[test]
fn a_check_older_than_a_day_still_announces_and_checks_again() {
    let scratch = Scratch::new("stale");
    fs::write(
        scratch.0.join("installer.sh"),
        "#!/bin/sh\n[ \"$SAULE_RESOLVE_ONLY\" = 1 ] || exit 2\nprintf 'check\\n' >> \"$SAULE_HOME/attempts\"\nexit 1\n",
    )
    .unwrap();
    scratch.seed_checked("99.1", 25 * 60 * 60);
    assert!(
        terminal(&mut scratch.command())
            .1
            .contains("saule 99.1 is available")
    );
    let deadline = Instant::now() + Duration::from_secs(8);
    while !scratch.0.join("attempts").exists() {
        assert!(Instant::now() < deadline, "no new check was started");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(terminal(&mut scratch.command()).1.is_empty());
}

#[test]
fn a_development_build_does_not_check_unless_the_tests_ask() {
    let scratch = Scratch::new("dev");
    let installed = scratch.command().output().unwrap().stdout;
    if !String::from_utf8(installed).unwrap().contains("-dev") {
        return; // a release build, as when CI publishes
    }
    scratch.seed_checked("99.1", 25 * 60 * 60);
    let cache = scratch.0.join("update-notice-stable.json");
    let before = fs::read(&cache).unwrap();
    let (_, stderr) = terminal(scratch.command().env_remove("SAULE_UPDATE_CHECK_IN_DEV"));
    assert!(stderr.is_empty());
    // Neither announced nor claimed a new check.
    assert_eq!(fs::read(&cache).unwrap(), before);
}
