//! End-to-end tests for `saule repl` through the compiled binary.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn scratch(name: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("repl")
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create scratch root");
    root
}

fn write(root: &Path, rel: &str, body: &str) -> PathBuf {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, body).unwrap();
    path
}

fn run_repl(dir: &Path, args: &[&str], stdin_data: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_saule"))
        .arg("repl")
        .args(args)
        .current_dir(dir)
        .env("SAULE_HOME", dir.join(".saule-home"))
        .env("NO_COLOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn saule repl");

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(stdin_data.as_bytes())
            .expect("write repl stdin");
    }

    child.wait_with_output().expect("wait on saule repl")
}

#[test]
fn evaluates_expressions_and_persists_state_across_lines() {
    let root = scratch("basic");
    let out = run_repl(
        &root,
        &[],
        "1 + 2 * 3\n\
         local x = 10\n\
         x * 5\n\
         x += 2\n\
         x\n",
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");
    assert!(stderr.is_empty(), "unexpected stderr: {stderr}");
    assert_eq!(stdout, "7\n50\n12\n");
}

#[test]
fn multiline_functions_classes_and_enums_work() {
    let root = scratch("multiline");
    let out = run_repl(
        &root,
        &[],
        "fn fib(n: integer) -> integer\n\
           if n <= 1 then\n\
             return n\n\
           end\n\
           return fib(n - 1) + fib(n - 2)\n\
         end\n\
         fib(8)\n\
         class Counter\n\
           value: integer\n\
           fn init(start: integer)\n\
             self.value = start\n\
           end\n\
           fn bump() -> integer\n\
             self.value += 1\n\
             return self.value\n\
           end\n\
         end\n\
         local c = Counter(10)\n\
         c.bump()\n\
         c.bump()\n",
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");
    assert!(stderr.is_empty(), "unexpected stderr: {stderr}");
    assert_eq!(stdout, "21\n11\n12\n");
}

#[test]
fn meta_commands_inspect_load_reset_and_quit() {
    let root = scratch("meta");
    write(
        &root,
        "helper.sau",
        "local factor = 4\nfn scale(n: integer) -> integer\n  return n * factor\nend\n",
    );

    let out = run_repl(
        &root,
        &[],
        ":help\n\
         local n = 3\n\
         :type n + 1\n\
         :load helper.sau\n\
         scale(n)\n\
         :env\n\
         :reset\n\
         :env\n\
         :quit\n\
         999\n",
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");
    assert!(stderr.is_empty(), "unexpected stderr: {stderr}");
    assert!(stdout.contains(":type <expr>"), "{stdout}");
    assert!(stdout.contains("integer\n"), "{stdout}");
    assert!(stdout.contains("12\n"), "{stdout}");
    assert!(stdout.contains("local n: integer = 3"), "{stdout}");
    assert!(stdout.contains("fn scale:"), "{stdout}");
    assert!(stdout.contains("Session reset."), "{stdout}");
    assert!(stdout.contains("(no bindings in session)"), "{stdout}");
    assert!(
        !stdout.contains("999"),
        ":quit must stop before later input: {stdout}"
    );
}

#[test]
fn errors_are_reported_to_stderr_without_corrupting_the_session() {
    let root = scratch("errors");
    let out = run_repl(
        &root,
        &[],
        "local x = 42\n\
         local =\n\
         x = \"wrong\"\n\
         local zero = 0\n\
         1 / zero\n\
         x\n",
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "REPL should keep running on errors");
    assert_eq!(stdout, "42\n");
    assert!(stderr.contains("division by zero"), "stderr: {stderr}");
}

#[test]
fn target_file_is_preloaded_into_the_session() {
    let root = scratch("preload");
    let script = write(
        &root,
        "seed.sau",
        "local greeting = \"hello\"\n\
         fn greet(who: string) -> string\n\
           return greeting .. \", \" .. who\n\
         end\n",
    );

    let out = run_repl(&root, &[script.to_str().unwrap()], "greet(\"Saule\")\n");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");
    assert!(stderr.is_empty(), "unexpected stderr: {stderr}");
    assert_eq!(stdout, "\"hello, Saule\"\n");
}

#[test]
fn target_directory_picks_up_saule_config_for_imports() {
    let root = scratch("project");
    write(
        &root,
        "saule.config",
        "name: \"demo\"\nversion: \"0.1.0\"\nsrc_dirs: [\"src\"]\n",
    );
    write(
        &root,
        "src/math_extra.sau",
        "export fn cube(n: integer) -> integer\n  return n * n * n\nend\n",
    );

    let out = run_repl(
        &root,
        &[root.to_str().unwrap()],
        "from \"math_extra\" import cube\ncube(3)\n",
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");
    assert!(stderr.is_empty(), "unexpected stderr: {stderr}");
    assert_eq!(stdout, "27\n");
}

#[test]
fn missing_target_exits_non_zero() {
    let root = scratch("missing");
    let out = run_repl(&root, &["does_not_exist.sau"], "");
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("does not exist"), "stderr: {stderr}");
}
