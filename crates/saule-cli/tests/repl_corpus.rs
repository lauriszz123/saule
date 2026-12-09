//! The language's own fixtures, run through `saule repl`.
//!
//! `tests/run` is the corpus of programs that must work, and `tests/errors`
//! the corpus of programs that must fail. A REPL is the same language a line
//! at a time, so both corpora are its test suite too:
//!
//! - every `tests/run` program, `:load`ed as one turn, prints what
//!   `saule run` prints;
//! - every one of them typed in line by line — split into turns where each
//!   statement ends, as it would be at the prompt — prints at least what
//!   `saule run` prints, in order (the REPL adds the value of each
//!   expression line), and reports no error. The few that cannot work a
//!   turn at a time are listed with the reason;
//! - every `tests/errors` program, either way, reports an error, does not
//!   crash, and leaves a session that still answers `1 + 1`.
//!
//! A fixture with a `class Main` entry point has `Main.main()` typed after
//! it, since a REPL runs what it is given rather than looking for one.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

/// `tests/run` fixtures that cannot work typed in a turn at a time, and why.
/// Each is a property of reading a program line by line, not a defect.
const NOT_TURN_BY_TURN: &[(&str, &str)] = &[
    (
        "aliases/alias_of_alias.sau",
        "an alias refers to one declared on a later line",
    ),
    (
        "classes/super_method_later_parent.sau",
        "a class extends one declared on a later line",
    ),
    (
        "generics/generic_bounds.sau",
        "a method calls a function declared on a later line",
    ),
    (
        "nullability/safe_index.sau",
        "a method calls a function declared on a later line",
    ),
    (
        "tables/table_computed_keys.sau",
        "a method calls a function declared on a later line",
    ),
    (
        "functions/when_pipe_generic.sau",
        "a call chain continues on a line starting with `:`, which is a REPL command",
    ),
    (
        "stdlib/os_enum_identity.sau",
        "an expression continues on a line starting with `or`, after a complete statement",
    ),
    (
        "stdlib/os_lib.sau",
        "an expression continues on a line starting with `or`, after a complete statement",
    ),
    (
        "syntax/local_typed_then_statement.sau",
        "an assignment narrows a variable that a later line uses; each turn starts from the \
         declared type",
    ),
];

/// `tests/errors` fixtures that are only an error in a file, checked
/// `:load`ed but not typed in a turn at a time, and why. Each is a rule the
/// REPL deliberately relaxes between turns.
const ONLY_AN_ERROR_IN_A_FILE: &[(&str, &str)] = &[(
    "constants/redeclare_const.sau",
    "a later turn may declare a name again, replacing what an earlier one declared, \
     constant or not",
)];

/// Fixtures that need a Unix userland (`sh`, `stty`, `/dev/zero`), skipped
/// on Windows as `run_tests.sh`'s `platform_skip` skips them. Some Windows
/// machines have a `sh` that runs them part way, which is not a run either
/// suite can judge.
const NOT_ON_WINDOWS: &[&str] = &["run/stdlib/spawn.sau", "run/stdlib/pty.sau"];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixtures(area: &str) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "sau") {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(&repo().join("tests").join(area), &mut out);
    if cfg!(windows) {
        out.retain(|p| {
            let name = format!("{area}/{}", rel(area, p));
            !NOT_ON_WINDOWS.contains(&name.as_str())
        });
    }
    out.sort();
    assert!(!out.is_empty(), "no fixtures under tests/{area}");
    out
}

/// `tests/<area>/` relative name, with `/` on every platform.
fn rel(area: &str, path: &Path) -> String {
    let base = repo().join("tests").join(area);
    path.strip_prefix(&base)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

struct Ran {
    ok: bool,
    stdout: String,
    stderr: String,
}

fn saule(args: &[&str], dir: &Path, stdin: Option<&str>, home: &Path) -> Ran {
    let mut child = Command::new(env!("CARGO_BIN_EXE_saule"))
        .args(args)
        .current_dir(dir)
        .env("SAULE_HOME", home)
        .env("NO_COLOR", "1")
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn saule");
    if let Some(text) = stdin {
        use std::io::Write;
        // A REPL that stopped reading early closes the pipe; what it printed
        // is what the test checks.
        let _ = child.stdin.take().unwrap().write_all(text.as_bytes());
    }
    let out = child.wait_with_output().expect("wait on saule");
    Ran {
        ok: out.status.success(),
        stdout: String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn entry_call(src: &str) -> &'static str {
    if src.contains("class Main") && src.contains("static fn main") {
        "Main.main()\n"
    } else {
        ""
    }
}

/// Run `check` over `items` on a few threads, gathering what it reports.
fn each<T: Sync>(items: &[T], check: impl Fn(&T) -> Option<String> + Sync) -> Vec<String> {
    let failures = Mutex::new(Vec::new());
    let next = Mutex::new(0usize);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let i = {
                        let mut n = next.lock().unwrap();
                        *n += 1;
                        *n - 1
                    };
                    let Some(item) = items.get(i) else { break };
                    if let Some(f) = check(item) {
                        failures.lock().unwrap().push(f);
                    }
                }
            });
        }
    });
    let mut out = failures.into_inner().unwrap();
    out.sort();
    out
}

fn scratch_home(name: &str) -> PathBuf {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("repl_corpus")
        .join(name);
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    home
}

/// Whether every line of `want` appears in `got`, in the same order.
fn in_order(want: &str, got: &str) -> bool {
    let mut got = got.lines();
    want.lines().all(|w| got.any(|g| g == w))
}

#[test]
fn every_program_loaded_as_one_turn_prints_what_saule_run_prints() {
    let home = scratch_home("load");
    let failures = each(&fixtures("run"), |path| {
        let dir = path.parent().unwrap();
        let p = path.to_string_lossy();
        let run = saule(&["run", &p], dir, None, &home);
        if !run.ok {
            return None; // Not this suite's to judge.
        }
        let src = std::fs::read_to_string(path).unwrap();
        let input = format!(":load {p}\n{}", entry_call(&src));
        let repl = saule(&["repl", &dir.to_string_lossy()], dir, Some(&input), &home);
        (!(repl.ok && repl.stderr.trim().is_empty() && repl.stdout == run.stdout)).then(|| {
            format!(
                "{}\n--- saule run\n{}--- saule repl\n{}--- stderr\n{}",
                rel("run", path),
                run.stdout,
                repl.stdout,
                repl.stderr
            )
        })
    });
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn every_program_typed_a_turn_at_a_time_prints_what_saule_run_prints() {
    for (name, _) in NOT_TURN_BY_TURN {
        assert!(
            repo().join("tests/run").join(name).exists(),
            "NOT_TURN_BY_TURN names `{name}`, which is gone"
        );
    }
    for name in NOT_ON_WINDOWS {
        assert!(
            repo().join("tests").join(name).exists(),
            "NOT_ON_WINDOWS names `{name}`, which is gone"
        );
    }
    let home = scratch_home("lines");
    let failures = each(&fixtures("run"), |path| {
        let name = rel("run", path);
        if NOT_TURN_BY_TURN.iter().any(|(n, _)| *n == name) {
            return None;
        }
        let dir = path.parent().unwrap();
        let run = saule(&["run", &path.to_string_lossy()], dir, None, &home);
        if !run.ok {
            return None;
        }
        let src = std::fs::read_to_string(path).unwrap();
        let input = format!("{}\n{}", src.trim_end(), entry_call(&src));
        let repl = saule(&["repl", &dir.to_string_lossy()], dir, Some(&input), &home);
        let ok = repl.ok && repl.stderr.trim().is_empty() && in_order(&run.stdout, &repl.stdout);
        (!ok).then(|| {
            format!(
                "{name}\n--- saule run\n{}--- saule repl\n{}--- stderr\n{}",
                run.stdout, repl.stdout, repl.stderr
            )
        })
    });
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn every_failing_program_leaves_a_working_session_either_way() {
    for (name, _) in ONLY_AN_ERROR_IN_A_FILE {
        assert!(
            repo().join("tests/errors").join(name).exists(),
            "ONLY_AN_ERROR_IN_A_FILE names `{name}`, which is gone"
        );
    }
    let home = scratch_home("errors");
    let failures = each(&fixtures("errors"), |path| {
        let dir = path.parent().unwrap();
        let p = path.to_string_lossy();
        let src = std::fs::read_to_string(path).unwrap();
        let entry = entry_call(&src);
        let loaded = format!(":load {p}\n{entry}1 + 1\n");
        let typed = format!("{}\n{entry}\n1 + 1\n", src.trim_end());
        let mut bad = Vec::new();
        let file_only = ONLY_AN_ERROR_IN_A_FILE
            .iter()
            .any(|(name, _)| rel("errors", path) == *name);
        for (how, input) in [("loaded", loaded), ("typed", typed)] {
            if file_only && how == "typed" {
                continue;
            }
            let repl = saule(&["repl", &dir.to_string_lossy()], dir, Some(&input), &home);
            let last = repl.stdout.trim_end().lines().last().unwrap_or("");
            if !repl.ok
                || repl.stderr.trim().is_empty()
                || repl.stderr.contains("panicked")
                || repl.stderr.contains("Failed to read")
                || last != "2"
            {
                bad.push(format!(
                    "{} ({how})\n--- stdout\n{}--- stderr\n{}",
                    rel("errors", path),
                    repl.stdout,
                    repl.stderr
                ));
            }
        }
        (!bad.is_empty()).then(|| bad.join("\n\n"))
    });
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
