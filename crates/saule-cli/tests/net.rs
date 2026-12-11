//! What `Net.run` writes to stderr, which the fixtures cannot check: every
//! program in `tests/run` must leave stderr empty (`repl_corpus.rs`).

use std::path::PathBuf;
use std::process::Command;

/// Run `source` as a program; its exit status, stdout and stderr.
fn run(test: &str, source: &str) -> (bool, String, String) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("net-tests")
        .join(test);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create the scratch directory");
    let main = dir.join("main.sau");
    std::fs::write(&main, source).expect("write the program");
    let out = Command::new(env!("CARGO_BIN_EXE_saule"))
        .arg("run")
        .arg(&main)
        .output()
        .expect("run saule");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn a_task_that_fails_is_reported_and_the_others_carry_on() {
    let (ok, stdout, stderr) = run(
        "task_fails",
        r#"
Net.spawn(fn()
  Net.sleep(0)
  error("this task breaks")
end)
Net.spawn(fn()
  Net.sleep(0)
  Net.sleep(0)
  println("the other task carried on")
end)
Net.run()
println("run returned")
"#,
    );
    assert!(ok, "the program fails only if `Net.run` does\n{stderr}");
    assert_eq!(stdout, "the other task carried on\nrun returned\n");
    assert_eq!(stderr, "a task failed: this task breaks\n");
}

#[test]
fn a_failure_caught_in_the_task_is_not_reported() {
    let (ok, stdout, stderr) = run(
        "task_catches",
        r#"
Net.spawn(fn()
  try
    error("handled")
  catch e: Error
    println("caught " .. e.message)
  end
end)
Net.run()
"#,
    );
    assert!(ok, "{stderr}");
    assert_eq!(stdout, "caught handled\n");
    assert_eq!(stderr, "");
}
