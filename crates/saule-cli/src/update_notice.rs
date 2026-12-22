//! Opportunistic release notices. Only the worker talks to the network.

use std::cmp::Ordering;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const WORKER: &str = "--internal-update-check";
const INTERVAL: u64 = 24 * 60 * 60;
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default, Deserialize, Serialize)]
struct Cache {
    checked_at: Option<u64>,
    latest: Option<String>,
    announced: Option<String>,
}

impl Cache {
    fn fresh(&self, now: u64) -> bool {
        self.checked_at
            .and_then(|then| now.checked_sub(then))
            .is_some_and(|age| age < INTERVAL)
    }

    /// The release to announce, if the last check found one newer than
    /// `current` and it has not been announced. A check older than a day
    /// still counts: the release it found is out, whatever came since.
    fn notice(&mut self, current: &str) -> Option<&str> {
        let latest = self.latest.as_deref()?;
        let latest = crate::cli::version_arg(latest).ok()?;
        if saule_version::compare(&latest, current) != Ordering::Greater
            || self
                .announced
                .as_deref()
                .is_some_and(|prior| saule_version::compare(&latest, prior) != Ordering::Greater)
        {
            return None;
        }
        self.announced = Some(latest);
        self.announced.as_deref()
    }
}

struct Store {
    path: PathBuf,
    // One lock covers both channel files, which are replaced by rename.
    lock: File,
}

impl Store {
    fn open(home: &Path, channel: &str) -> io::Result<Self> {
        fs::create_dir_all(home)?;
        let path = home.join(format!("update-notice-{channel}.json"));
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(home.join("update-notice.lock"))?;
        Ok(Self { path, lock })
    }

    fn read(&self) -> Cache {
        Self::read_path(&self.path)
    }

    fn read_path(path: &Path) -> Cache {
        let mut bytes = Vec::new();
        if File::open(path)
            .and_then(|file| file.take(4097).read_to_end(&mut bytes))
            .is_err()
            || bytes.len() > 4096
        {
            return Cache::default();
        }
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    fn write(&self, cache: &Cache) -> io::Result<()> {
        let temp = self.path.with_extension("tmp");
        // A crash can leave a temporary file. Unlink it before using
        // create_new so we never follow an existing symlink here.
        match fs::remove_file(&temp) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        File::create_new(&temp)?.write_all(&serde_json::to_vec(cache)?)?;
        fs::rename(temp, &self.path)
    }
}

fn timestamp() -> Option<u64> {
    Some(SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs())
}

fn enabled(is_dev: bool, terminal: bool, ci: bool, opted_out: bool) -> bool {
    !is_dev && terminal && !ci && !opted_out
}

/// A development build skips the check, except a debug build with
/// `SAULE_UPDATE_CHECK_IN_DEV=1`: the tests run one and need the check on.
/// A release build ignores the variable.
fn is_dev() -> bool {
    saule_version::IS_DEV
        && !(cfg!(debug_assertions)
            && env::var_os("SAULE_UPDATE_CHECK_IN_DEV").is_some_and(|value| value == "1"))
}

fn ci() -> bool {
    env::var_os("CI").is_some()
}

fn opted_out() -> bool {
    env::var_os("SAULE_NO_UPDATE_CHECK").is_some_and(|value| value == "1")
}

pub(crate) fn maybe_notice() {
    if enabled(is_dev(), io::stderr().is_terminal(), ci(), opted_out()) {
        let _ = foreground();
    }
}

fn foreground() -> Option<()> {
    let now = timestamp()?;
    let home = saule_project::home::saule_home();
    let channel = crate::upgrade::remembered_channel(&home);
    let store = Store::open(&home, &channel).ok()?;
    // Never wait behind another invocation or behind the worker.
    store.lock.try_lock().ok()?;
    let mut cache = store.read();
    if let Some(version) = cache.notice(saule_version::VERSION).map(str::to_owned) {
        // Persist first so concurrent invocations cannot repeat a notice.
        store.write(&cache).ok()?;
        let other = if channel == "stable" {
            "latest"
        } else {
            "stable"
        };
        let other = Store::read_path(&home.join(format!("update-notice-{other}.json")));
        if other.announced.as_deref() != Some(version.as_str()) {
            let _ = writeln!(
                io::stderr(),
                "notice: saule {version} is available (you have {}). Run `saule upgrade` to install it.",
                saule_version::VERSION
            );
        }
    }
    if cache.fresh(now) {
        return Some(());
    }

    // Claim the day's attempt before spawning. A failed lookup (or spawn)
    // is throttled too, so offline shells don't launch a worker every time.
    // The release found last stays until the new check finds one.
    cache.checked_at = Some(now);
    store.write(&cache).ok()?;
    drop(store);
    spawn_worker(&channel, now).ok()
}

fn spawn_worker(channel: &str, attempt: u64) -> io::Result<()> {
    let mut cmd = Command::new(env::current_exe()?);
    cmd.args([WORKER, channel, &attempt.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn()?;
    // Reap the worker even if the foreground command is a long-lived REPL.
    // The main thread never joins this thread.
    let _ = std::thread::Builder::new()
        .name("update-check-reaper".into())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(())
}

/// Called before normal argument parsing; do not start another worker or
/// require a terminal here (the parent deliberately redirected all handles).
pub(crate) fn run_worker_if_requested() -> bool {
    let mut args = env::args_os().skip(1);
    if !args.next().is_some_and(|arg| arg == WORKER) {
        return false;
    }
    if !enabled(is_dev(), true, ci(), opted_out()) {
        return true;
    }
    if let (Some(channel), Some(attempt), None) = (args.next(), args.next(), args.next())
        && let Some(channel @ ("stable" | "latest")) = channel.to_str()
        && let Some(attempt) = attempt.to_str().and_then(|s| s.parse().ok())
    {
        let home = saule_project::home::saule_home();
        let _ = refresh(&home, channel, attempt);
    }
    true
}

fn refresh(home: &Path, channel: &str, attempt: u64) -> Option<()> {
    let store = Store::open(home, channel).ok()?;
    store.lock.lock().ok()?;
    if store.read().checked_at != Some(attempt) {
        return None;
    }
    store.lock.unlock().ok()?;

    let latest = crate::upgrade::check_latest(home, channel, TIMEOUT)?;
    store.lock.lock().ok()?;
    let mut cache = store.read();
    if cache.checked_at == Some(attempt) {
        cache.latest = Some(latest);
        store.write(&cache).ok()?;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opts_out_for_dev_pipes_ci_and_explicit_disable() {
        assert!(enabled(false, true, false, false));
        assert!(!enabled(true, true, false, false));
        assert!(!enabled(false, false, false, false));
        assert!(!enabled(false, true, true, false));
        assert!(!enabled(false, true, false, true));
    }

    #[test]
    fn announces_once_then_announces_the_next_release() {
        let mut cache = Cache {
            checked_at: Some(100),
            latest: Some("26.10".into()),
            announced: None,
        };
        assert_eq!(cache.notice("26.9"), Some("26.10"));
        assert_eq!(cache.notice("26.9"), None);
        cache.latest = Some("26.11".into());
        assert_eq!(cache.notice("26.11"), None);
        assert_eq!(cache.notice("26.10"), Some("26.11"));
    }

    #[test]
    fn ignores_missing_and_malformed_releases() {
        let mut cache = Cache {
            checked_at: Some(100),
            latest: None,
            announced: None,
        };
        assert_eq!(cache.notice("26.9"), None);
        cache.latest = Some("26.12\nextra output".into());
        assert_eq!(cache.notice("26.9"), None);
    }

    #[test]
    fn a_check_older_than_a_day_still_announces_what_it_found() {
        let mut cache = Cache {
            checked_at: Some(100),
            latest: Some("26.11".into()),
            announced: None,
        };
        assert!(!cache.fresh(100 + INTERVAL));
        assert_eq!(cache.notice("26.9"), Some("26.11"));
    }
}
