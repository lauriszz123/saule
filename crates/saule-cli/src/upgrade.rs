//! `saule upgrade`: install the newest release over the saule that is running.
//!
//! The work is the installer's, `www/public/install.sh` (`install.ps1` on
//! Windows), fetched from the site and run as it would be by hand. It already
//! knows the channels, which archive fits this machine, and how to check one
//! against the release's SHA256SUMS; a second copy of that in Rust would be a
//! second place for it to go wrong. This module decides *whether* to run it,
//! and where to.
//!
//! - It asks the installer which version it would install
//!   (`SAULE_RESOLVE_ONLY=1`), and compares that with this build.
//! - A saule in `SAULE_HOME/bin` is the installer's own: the installer is run
//!   over it, as a re-run by hand would be.
//! - A saule anywhere else is not: it is replaced only when the user says so.
//!   The installer then installs into a scratch home, and the two binaries
//!   are copied over this one's.
//!
//! `SAULE_INSTALLER` names another installer to run, a path or a URL: a
//! mirror, or the tests' stand-in.

use std::cmp::Ordering;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::cli::UpgradeArgs;

const INSTALLER_URL: &str = if cfg!(windows) {
    "https://lauriszz123.github.io/saule/install.ps1"
} else {
    "https://lauriszz123.github.io/saule/install.sh"
};

/// What the installer must mention to understand `SAULE_RESOLVE_ONLY`. One
/// that does not would take the variable for nothing and install.
const RESOLVE_MARKER: &str = "SAULE_RESOLVE_ONLY";

pub(crate) fn cmd_upgrade(args: UpgradeArgs) {
    let exe = env::current_exe()
        .and_then(|p| p.canonicalize())
        .unwrap_or_else(|e| fail(2, format!("could not tell where this saule is: {e}")));
    let home = saule_project::home::saule_home();
    let managed = is_managed(&exe, &home);

    let scratch = Scratch::new();
    let installer = scratch.fetch_installer();

    let channel = args
        .channel
        .map(|c| c.as_str().to_string())
        .unwrap_or_else(|| remembered_channel(&home));
    let target = match &args.version {
        Some(v) => v.clone(),
        None => installer.resolve(&home, args.channel.map(|c| c.as_str())),
    };
    let wanted = match &args.version {
        Some(v) => format!("{v} (asked for)"),
        None => format!("{target} ({channel} channel)"),
    };
    let asked = args.version.is_some() || args.channel.is_some();
    let plan = plan(
        saule_version::VERSION,
        saule_version::IS_DEV,
        &target,
        asked,
    );

    // The command that would act on this, flags and all.
    let again = match (&args.version, args.channel) {
        (Some(v), _) => format!("saule upgrade --version {v}"),
        (None, Some(c)) => format!("saule upgrade --channel {}", c.as_str()),
        (None, None) => "saule upgrade".to_string(),
    };

    if args.check {
        println!("  installed {}", saule_version::FULL);
        println!("  newest    {wanted}");
        // Behind means there is something newer, not merely something else:
        // an older release asked for by name is a choice, not a lag.
        let behind = match plan {
            Plan::Install(Reason::Newer | Reason::ReplaceDev) => {
                println!("\nRun `{again}` to install it.");
                true
            }
            Plan::Install(Reason::Older) => {
                println!("\nThis saule is newer than {target}. `{again}` installs it anyway.");
                false
            }
            Plan::UpToDate => {
                println!("\nThis saule is up to date.");
                false
            }
            Plan::Ahead => {
                println!("\nThis saule is newer than the newest release.");
                false
            }
        };
        // `process::exit` runs no destructors.
        drop(scratch);
        process::exit(i32::from(behind));
    }

    let reason = match plan {
        Plan::UpToDate => {
            println!(
                "saule {} is the newest release; nothing to do.",
                saule_version::FULL
            );
            return;
        }
        Plan::Ahead => {
            println!(
                "saule {} is newer than the newest {channel} release, {target}; nothing to do.\n\
                 `saule upgrade --version {target}` installs that one anyway.",
                saule_version::FULL
            );
            return;
        }
        Plan::Install(reason) => reason,
    };
    let verb = match reason {
        Reason::Newer => "upgrading",
        Reason::ReplaceDev => "replacing the development build",
        Reason::Older => "going back",
    };
    println!("saule: {verb} {} → {wanted}", saule_version::FULL);

    if managed {
        let status = installer.install(
            &home,
            args.channel.map(|c| c.as_str()),
            args.version.as_deref(),
        );
        drop(scratch);
        process::exit(status);
    }

    let lsp = exe.with_file_name(format!("saule-lsp{}", env::consts::EXE_SUFFIX));
    explain_unmanaged(&exe, &lsp, &home, &target);
    if !args.yes && !confirm() {
        println!("Left as it is.");
        return;
    }

    let fresh = scratch.dir.join("home");
    installer.install_quietly(&fresh, &target);
    let bin = fresh.join("bin");
    let name = |stem: &str| format!("{stem}{}", env::consts::EXE_SUFFIX);
    replace(&bin.join(name("saule")), &exe);
    if lsp.exists() {
        replace(&bin.join(name("saule-lsp")), &lsp);
    }

    let reported = Command::new(&exe)
        .arg("--version")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    if reported != format!("saule {target}") {
        fail(
            1,
            format!(
                "{} now reports `{reported}`, expected `saule {target}`",
                exe.display()
            ),
        );
    }
    println!("saule: {reported} is installed at {}", exe.display());
}

/// Whether `exe` is the installer's: the `saule` in `SAULE_HOME/bin`.
fn is_managed(exe: &Path, home: &Path) -> bool {
    match (home.join("bin").canonicalize(), exe.parent()) {
        (Ok(bin), Some(dir)) => bin == dir,
        _ => false,
    }
}

/// The channel the installer will use when none is given, by its own rule:
/// what `SAULE_HOME/channel` remembers, or `stable`.
pub(crate) fn remembered_channel(home: &Path) -> String {
    match fs::read_to_string(home.join("channel")) {
        Ok(s) if matches!(s.trim(), "stable" | "latest") => s.trim().to_string(),
        _ => "stable".to_string(),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Plan {
    UpToDate,
    /// This build is newer than what would be installed, and nobody asked
    /// for the older one.
    Ahead,
    Install(Reason),
}

#[derive(Debug, PartialEq, Eq)]
enum Reason {
    Newer,
    /// A development build heading for the release that is now out.
    ReplaceDev,
    /// Older than this build, because `--version` or `--channel` asked for it.
    Older,
}

/// What to do, given this build (`current`, and whether it is a development
/// build) and the release the installer would put in its place.
fn plan(current: &str, is_dev: bool, target: &str, asked: bool) -> Plan {
    match saule_version::compare(target, current) {
        Ordering::Greater => Plan::Install(Reason::Newer),
        Ordering::Equal if is_dev => Plan::Install(Reason::ReplaceDev),
        Ordering::Equal => Plan::UpToDate,
        Ordering::Less if asked => Plan::Install(Reason::Older),
        Ordering::Less => Plan::Ahead,
    }
}

fn explain_unmanaged(exe: &Path, lsp: &Path, home: &Path, target: &str) {
    println!();
    println!("This saule is {}.", exe.display());
    println!(
        "The installer did not put it there, so it is not upgraded without asking.\n\
         The installer's copy lives in {}.",
        home.join("bin").display()
    );
    if lsp.exists() {
        println!(
            "Upgrading overwrites this saule and the saule-lsp beside it with Saule {target}."
        );
    } else {
        println!("Upgrading overwrites this saule with Saule {target}.");
    }
    println!();
}

/// Ask on the terminal. Without one there is nobody to ask, and the answer
/// is not assumed.
fn confirm() -> bool {
    if !io::stdin().is_terminal() {
        fail(
            1,
            "there is no terminal to ask on. Pass --yes to overwrite it, or install with the installer instead",
        );
    }
    print!("Overwrite it? [y/N] ");
    let _ = io::stdout().flush();
    let mut answer = String::new();
    if io::stdin().lock().read_line(&mut answer).is_err() {
        return false;
    }
    matches!(answer.trim(), "y" | "Y" | "yes" | "Yes" | "YES")
}

/// Put `new` where `dest` is, the last step a rename within `dest`'s
/// directory so an interruption cannot leave half a binary. Unix lets a
/// running program be renamed over; Windows does not let it be replaced, but
/// does let it be moved aside first.
fn replace(new: &Path, dest: &Path) {
    let dir = dest.parent().unwrap_or(Path::new("."));
    let file = dest
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let staged = dir.join(format!(".{file}.new"));
    if let Err(e) = fs::copy(new, &staged) {
        fail(1, format!("could not write {}: {e}", staged.display()));
    }
    let aside = dir.join(format!("{file}.old"));
    if cfg!(windows) && dest.exists() {
        let _ = fs::remove_file(&aside);
        if let Err(e) = fs::rename(dest, &aside) {
            let _ = fs::remove_file(&staged);
            fail(1, format!("could not move {} aside: {e}", dest.display()));
        }
    }
    if let Err(e) = fs::rename(&staged, dest) {
        let _ = fs::remove_file(&staged);
        fail(1, format!("could not replace {}: {e}", dest.display()));
    }
    // Still running on Windows, so this fails until the next upgrade tries.
    let _ = fs::remove_file(&aside);
}

/// A directory of our own under the system's temporary one, gone when the
/// command ends.
struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new() -> Scratch {
        Self::try_new().unwrap_or_else(|e| fail(2, e))
    }

    fn try_new() -> Result<Self, String> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = env::temp_dir().join(format!("saule-upgrade-{}-{nonce}", process::id()));
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = fs::DirBuilder::new();
            builder.mode(0o700);
            builder
        };
        #[cfg(not(unix))]
        let builder = fs::DirBuilder::new();
        builder
            .create(&dir)
            .map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        Ok(Self { dir })
    }

    fn fetch_installer(&self) -> Installer {
        self.try_fetch_installer(None)
            .unwrap_or_else(|e| fail(2, e))
    }

    /// A path or URL override lets tests exercise the real installer protocol.
    fn try_fetch_installer(&self, deadline: Option<Instant>) -> Result<Installer, String> {
        let source = env::var("SAULE_INSTALLER").unwrap_or_else(|_| INSTALLER_URL.to_string());
        let path = self.dir.join(if cfg!(windows) {
            "install.ps1"
        } else {
            "install.sh"
        });
        if Path::new(&source).is_file() {
            fs::copy(&source, &path)
                .map_err(|e| format!("could not read the installer {source}: {e}"))?;
        } else {
            download(&source, &path, deadline)
                .map_err(|why| format!("could not download the installer from {source}: {why}"))?;
        }
        let text = fs::read_to_string(&path).unwrap_or_default();
        if !text.contains(RESOLVE_MARKER) {
            return Err(format!(
                "the installer at {source} cannot say which version it would install, \
                 so this saule cannot tell whether it is behind. Run the installer by hand"
            ));
        }
        Ok(Installer { path, source })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

struct Installer {
    path: PathBuf,
    source: String,
}

impl Installer {
    /// The command that runs the installer, with no setting of the user's
    /// own `SAULE_*` environment leaking into it.
    fn command(&self) -> Command {
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("powershell");
            c.args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ]);
            c.arg(&self.path);
            c
        } else {
            let mut c = Command::new("sh");
            c.arg(&self.path);
            c
        };
        for var in [
            "SAULE_CHANNEL",
            "SAULE_VERSION",
            "SAULE_HOME",
            "SAULE_NO_MODIFY_PATH",
            "SAULE_RESOLVE_ONLY",
        ] {
            cmd.env_remove(var);
        }
        cmd
    }

    /// The version the installer would install into `home` on `channel`.
    fn resolve_command(&self, home: &Path, channel: Option<&str>) -> Command {
        let mut cmd = self.command();
        cmd.env("SAULE_RESOLVE_ONLY", "1").env("SAULE_HOME", home);
        if let Some(c) = channel {
            cmd.env("SAULE_CHANNEL", c);
        }
        cmd
    }

    fn resolve(&self, home: &Path, channel: Option<&str>) -> String {
        let mut cmd = self.resolve_command(home, channel);
        // The installer's own errors are worded for a person: let them through.
        let out = cmd
            .stderr(Stdio::inherit())
            .output()
            .unwrap_or_else(|e| fail(2, format!("could not run the installer: {e}")));
        if !out.status.success() {
            fail(
                2,
                format!(
                    "the installer from {} could not resolve a version",
                    self.source
                ),
            );
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        match last_version_line(&stdout) {
            Some(v) => v.to_string(),
            None => fail(
                2,
                format!("the installer printed no version: `{}`", stdout.trim()),
            ),
        }
    }

    /// Run the installer over `home`, as running it by hand would, and hand
    /// back its exit status.
    fn install(&self, home: &Path, channel: Option<&str>, version: Option<&str>) -> i32 {
        let mut cmd = self.command();
        cmd.env("SAULE_HOME", home);
        if let Some(c) = channel {
            cmd.env("SAULE_CHANNEL", c);
        }
        if let Some(v) = version {
            cmd.env("SAULE_VERSION", v);
        }
        match cmd.status() {
            Ok(status) => status.code().unwrap_or(1),
            Err(e) => fail(1, format!("could not run the installer: {e}")),
        }
    }

    /// Install `version` into a scratch `home`, showing the installer's
    /// account only if it fails: its advice about PATH is about that scratch
    /// directory, not this saule.
    fn install_quietly(&self, home: &Path, version: &str) {
        let out = self
            .command()
            .env("SAULE_HOME", home)
            .env("SAULE_VERSION", version)
            .env("SAULE_NO_MODIFY_PATH", "1")
            .output()
            .unwrap_or_else(|e| fail(1, format!("could not run the installer: {e}")));
        if !out.status.success() {
            let _ = io::stdout().write_all(&out.stdout);
            let _ = io::stderr().write_all(&out.stderr);
            fail(
                1,
                format!("the installer could not install Saule {version}"),
            );
        }
    }
}

/// The last non-empty line, if it reads as a release number. A Windows
/// installer may say something about the machine first.
fn last_version_line(stdout: &str) -> Option<&str> {
    let line = stdout.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    let line = line.strip_prefix('v').unwrap_or(line);
    line.starts_with(|c: char| c.is_ascii_digit())
        .then_some(line)
}

/// Fetch `url` into `to` with what the installer itself would use.
fn download(url: &str, to: &Path, deadline: Option<Instant>) -> Result<(), String> {
    let attempts: Vec<(&str, Vec<OsString>)> = if cfg!(windows) {
        vec![(
            "powershell",
            vec![
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                "[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12; \
                 Invoke-WebRequest -UseBasicParsing -Uri $env:SAULE_UPGRADE_URL -OutFile $env:SAULE_UPGRADE_TO"
                    .into(),
            ],
        )]
    } else {
        vec![
            (
                "curl",
                vec!["-fsSL".into(), "-o".into(), to.into(), url.into()],
            ),
            (
                "wget",
                vec!["-q".into(), "-O".into(), to.into(), url.into()],
            ),
        ]
    };
    let mut why = String::from("no downloader found (curl or wget)");
    for (program, args) in attempts {
        let mut cmd = Command::new(program);
        cmd.args(&args)
            .env("SAULE_UPGRADE_URL", url)
            .env("SAULE_UPGRADE_TO", to)
            .stdout(Stdio::null());
        let status = if let Some(deadline) = deadline {
            bounded_status(cmd.stderr(Stdio::null()), deadline)
        } else {
            cmd.status()
        };
        match status {
            Ok(s) if s.success() => return Ok(()),
            Ok(s) => why = format!("{program} exited with {s}"),
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => why = format!("{program}: {e}"),
        }
    }
    Err(why)
}

/// Ask exactly the same installer question as `upgrade`, silently and with
/// one time budget for downloading the installer and running it.
pub(crate) fn check_latest(home: &Path, channel: &str, timeout: Duration) -> Option<String> {
    use std::io::Read;

    let deadline = Instant::now() + timeout;
    let scratch = Scratch::try_new().ok()?;
    let installer = scratch.try_fetch_installer(Some(deadline)).ok()?;
    let output = scratch.dir.join("version");
    let mut cmd = installer.resolve_command(home, Some(channel));
    cmd.stdout(fs::File::create(&output).ok()?)
        .stderr(Stdio::null());
    if !bounded_status(&mut cmd, deadline).ok()?.success() {
        return None;
    }
    let mut text = String::new();
    fs::File::open(output)
        .ok()?
        .take(4097)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() <= 4096).then_some(())?;
    let version = last_version_line(&text)?;
    crate::cli::version_arg(version).ok()
}

fn bounded_status(cmd: &mut Command, deadline: Instant) -> io::Result<ExitStatus> {
    let timed_out = || io::Error::new(io::ErrorKind::TimedOut, "update check timed out");
    if Instant::now() >= deadline {
        return Err(timed_out());
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.stdin(Stdio::null()).spawn()?;
    let result = loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(None) => break Err(timed_out()),
            Err(err) => break Err(err),
        }
    };
    // The installer is a shell script; killing only the shell can leave
    // its downloader running past the deadline.
    #[cfg(unix)]
    // SAFETY: the child is unreaped and was spawned as its own group leader.
    unsafe {
        libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &child.id().to_string()])
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
    result
}

fn fail(code: i32, message: impl AsRef<str>) -> ! {
    eprintln!("error: {}", message.as_ref());
    process::exit(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn background_command_has_a_deadline() {
        let start = Instant::now();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 10 & wait"]);
        let err = bounded_status(&mut cmd, start + Duration::from_millis(100)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_newer_release_is_installed() {
        assert_eq!(
            plan("26.35", false, "26.36", false),
            Plan::Install(Reason::Newer)
        );
        assert_eq!(
            plan("26.9", false, "26.10", false),
            Plan::Install(Reason::Newer)
        );
    }

    #[test]
    fn the_same_release_is_up_to_date_unless_this_is_a_development_build() {
        assert_eq!(plan("26.35", false, "26.35", false), Plan::UpToDate);
        assert_eq!(plan("26.35", false, "26.35", true), Plan::UpToDate);
        assert_eq!(
            plan("26.36", true, "26.36", false),
            Plan::Install(Reason::ReplaceDev)
        );
    }

    #[test]
    fn an_older_release_is_installed_only_when_asked_for() {
        assert_eq!(plan("26.36", true, "26.35", false), Plan::Ahead);
        assert_eq!(
            plan("26.35", false, "26.34", true),
            Plan::Install(Reason::Older)
        );
    }

    #[test]
    fn the_version_is_the_last_line_the_installer_prints() {
        assert_eq!(last_version_line("26.36\n"), Some("26.36"));
        assert_eq!(
            last_version_line("saule: no native ARM64 build yet\r\nv26.36\r\n\r\n"),
            Some("26.36")
        );
        assert_eq!(last_version_line("saule: error\n"), None);
        assert_eq!(last_version_line(""), None);
    }

    #[test]
    fn the_channel_is_the_remembered_one_or_stable() {
        let dir = env::temp_dir().join(format!("saule-upgrade-channel-{}", process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(remembered_channel(&dir), "stable");
        fs::write(dir.join("channel"), "latest\n").unwrap();
        assert_eq!(remembered_channel(&dir), "latest");
        fs::write(dir.join("channel"), "nightly\n").unwrap();
        assert_eq!(remembered_channel(&dir), "stable");
        fs::remove_dir_all(&dir).ok();
    }
}
