//! `saule uninstall`: remove Saule from this machine.
//!
//! The work is the uninstaller's, `www/public/uninstall.sh`
//! (`uninstall.ps1` on Windows), built into this binary so it needs no
//! network and matches this version's layout. It is run as it would be by
//! hand, with `SAULE_HOME` set to the home this saule uses.
//!
//! Windows cannot delete a running `.exe`, so there the script is started
//! on its own and this saule exits at once. The script waits for it
//! (`SAULE_UNINSTALL_WAIT_PID`) before removing anything, and cannot ask
//! on a console it shares with the shell by then, so the question about
//! installed packages is asked here first.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command};

use crate::cli::UninstallArgs;

#[cfg(not(windows))]
const SCRIPT: &str = include_str!("../../../www/public/uninstall.sh");
#[cfg(windows)]
const SCRIPT: &str = include_str!("../../../www/public/uninstall.ps1");

pub(crate) fn cmd_uninstall(args: UninstallArgs) {
    let home = saule_project::home::saule_home();
    let script = write_script().unwrap_or_else(|e| fail(e));
    if cfg!(windows) {
        start_detached(&script, &home, &args);
    } else {
        let code = run(&script, &home, &args);
        let _ = fs::remove_file(&script);
        process::exit(code);
    }
}

/// The script in a file of its own under the system's temporary folder.
fn write_script() -> Result<PathBuf, String> {
    let name = if cfg!(windows) {
        format!("saule-uninstall-{}.ps1", process::id())
    } else {
        format!("saule-uninstall-{}.sh", process::id())
    };
    let path = env::temp_dir().join(name);
    fs::write(&path, SCRIPT).map_err(|e| format!("could not write {}: {e}", path.display()))?;
    Ok(path)
}

/// Run `uninstall.sh` and wait for it. It asks on the terminal itself.
fn run(script: &Path, home: &Path, args: &UninstallArgs) -> i32 {
    let mut cmd = Command::new("sh");
    cmd.arg(script).env("SAULE_HOME", home);
    if args.yes {
        cmd.arg("--yes");
    }
    if args.keep_packages {
        cmd.arg("--keep-packages");
    }
    match cmd.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => fail(format!("could not run sh: {e}")),
    }
}

/// Start `uninstall.ps1` to run once this saule has exited, and exit.
fn start_detached(script: &Path, home: &Path, args: &UninstallArgs) -> ! {
    let remove_packages = args.yes || (!args.keep_packages && ask_about_packages(home));
    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
    ])
    .arg(script)
    .env("SAULE_HOME", home)
    .env("SAULE_UNINSTALL_WAIT_PID", process::id().to_string())
    .env_remove("SAULE_UNINSTALL_YES")
    .env_remove("SAULE_KEEP_PACKAGES");
    if remove_packages {
        cmd.env("SAULE_UNINSTALL_YES", "1");
    } else {
        cmd.env("SAULE_KEEP_PACKAGES", "1");
    }
    if let Err(e) = cmd.spawn() {
        let _ = fs::remove_file(script);
        fail(format!("could not run powershell: {e}"));
    }
    process::exit(0)
}

/// Whether to remove installed packages, asked on the terminal. Nothing
/// installed is nothing to keep; without a terminal, they stay.
fn ask_about_packages(home: &Path) -> bool {
    use std::io::{self, BufRead, IsTerminal, Write};

    let installed = ["packages", "native_packages"]
        .iter()
        .any(|d| fs::read_dir(home.join(d)).is_ok_and(|mut entries| entries.next().is_some()));
    if !installed {
        return true;
    }
    if !io::stdin().is_terminal() {
        println!(
            "saule: keeping installed packages: there is no terminal to ask on, and --yes was not given"
        );
        return false;
    }
    print!(
        "saule: remove the packages installed in {} too? [y/N] ",
        home.display()
    );
    let _ = io::stdout().flush();
    let mut answer = String::new();
    if io::stdin().lock().read_line(&mut answer).is_err() {
        return false;
    }
    matches!(answer.trim(), "y" | "Y" | "yes" | "Yes" | "YES")
}

fn fail(message: impl AsRef<str>) -> ! {
    eprintln!("error: {}", message.as_ref());
    process::exit(2)
}
