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
fn a_failure_in_an_earlier_turn_is_drawn_against_that_turn() {
    let root = scratch("cross_turn_report");
    let out = run_repl(
        &root,
        &[],
        "fn boom() -> integer\n    throw Error(\"kaboom\")\nend\n\
         boom()\n\
         fn deep(n: integer) -> integer\n    return 1 + deep(n + 1)\nend\n\
         deep(0)\n\
         1 + 1\n",
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");
    assert_eq!(stdout, "2\n");
    assert!(!stderr.contains("Failed to read"), "{stderr}");
    // The report is the failure itself, not a "runtime error in <repl:N>"
    // heading around it.
    assert!(!stderr.contains("runtime error in"), "{stderr}");
    assert!(
        stderr.contains("uncaught exception: Error: kaboom"),
        "{stderr}"
    );
    assert!(stderr.contains("throw Error(\"kaboom\")"), "{stderr}");
    assert!(stderr.contains("stack overflow"), "{stderr}");
    assert!(stderr.contains("return 1 + deep(n + 1)"), "{stderr}");
    assert!(stderr.contains("at boom (<repl:1>:2)"), "{stderr}");
}

#[test]
fn an_error_in_an_imported_module_points_into_that_module() {
    let root = scratch("imported_report");
    write(
        &root,
        "lib.sau",
        "-- long enough that its offsets run past the end of a REPL line\n\
         export fn boom() -> integer\n\
         \x20 throw Error(\"kaboom\")\n\
         end\n",
    );
    let out = run_repl(&root, &[], "from \"lib\" import boom\nboom()\n1 + 1\n");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");
    assert_eq!(stdout, "2\n");
    assert!(!stderr.contains("Failed to read"), "{stderr}");
    assert!(stderr.contains("lib.sau"), "{stderr}");
    assert!(stderr.contains("throw Error(\"kaboom\")"), "{stderr}");
}

/// A terminal for a driver program to type into: `saule repl` on a `Pty`,
/// read as a stream. `expect` consumes the output up to and including what
/// it waits for and keeps the rest, so two things that arrive in one read
/// are both seen.
#[cfg(unix)]
const TERMINAL: &str = r#"class Term
	p: Pty
	buf: string

	fn init(p: Pty)
		self.p = p
		self.buf = ""
	end

	fn expect(want: string)
		local deadline = Os.clock() + 30.0
		while Os.clock() < deadline do
			local first, last = String.find(self.buf, want)
			if last != nil then
				self.buf = String.sub(self.buf, last + 1)
				return
			end
			self.buf = self.buf .. (Bytes.toString(self.p.read()) ?? "")
			Os.sleep(0.01)
		end
		assert(false, "never saw `" .. want .. "` in: " .. self.buf)
	end

	fn send(line: string)
		self.p.write(Bytes.fromString(line .. "\r"))
	end

	-- Type a line and wait for the prompt after it: the line editor drops
	-- what arrives while it switches the terminal's mode. The newline
	-- first, because the editor redraws the prompt as each typed key
	-- arrives, and a redraw of the line still being typed is no sign the
	-- line was taken.
	fn enter(line: string, prompt: string)
		self.send(line)
		self.expect("\n")
		self.expect(prompt)
	end

	fn key(code: byte)
		self.p.write(Bytes.of(code))
	end

	-- Wait for the REPL to end, and say how.
	fn ended() -> string
		local deadline = Os.clock() + 30.0
		while self.p.poll() == nil and Os.clock() < deadline do
			self.p.read()
			Os.sleep(0.01)
		end
		return "exit " .. tostring(self.p.poll())
	end
end
"#;

/// Run `main`, a `Main` class driving a `Term` over `saule repl`, and hand
/// back what it printed and the `SAULE_HOME` the REPL ran with.
#[cfg(unix)]
fn drive(name: &str, main: &str) -> (String, PathBuf) {
    let root = scratch(name);
    let home = root.join(".saule-home");
    let driver = write(&root, "driver.sau", &format!("{TERMINAL}\n{main}"));
    let out = Command::new(env!("CARGO_BIN_EXE_saule"))
        .arg("run")
        .arg(&driver)
        .arg(env!("CARGO_BIN_EXE_saule"))
        .current_dir(&root)
        .env("SAULE_HOME", &home)
        .env("NO_COLOR", "1")
        .output()
        .expect("run the terminal driver");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stdout: {stdout}\nstderr: {stderr}");
    (stdout, home)
}

/// Ctrl-C through a real terminal, where it is a signal sent by the
/// terminal and not a key the line editor reads: while a line runs, it stops
/// the line and keeps the session; twice, against a program that cannot be
/// stopped where it is, it ends the REPL as it always did.
#[test]
#[cfg(unix)]
fn at_a_terminal_ctrl_c_stops_the_running_line_and_keeps_the_session() {
    let (stdout, _) = drive(
        "terminal_ctrl_c",
        r#"class Main
	static fn main()
		local t = Term(Os.spawnPty(Os.args()[1], {"repl"})!)
		t.expect("> ")
		t.enter("local kept = 40", "> ")
		-- Each says it has started, in words its own echo does not hold,
		-- so the Ctrl-C lands while it runs and not at the prompt.
		t.enter("fn spin()", ".. ")
		t.enter("    println(\"spin\" .. \"ning\")", ".. ")
		t.enter("    while true do", ".. ")
		t.enter("    end", ".. ")
		t.enter("end", "> ")
		t.send("spin()")
		t.expect("spinning")
		t.key(3)
		t.expect("interrupted")
		t.expect("> ")
		assert(t.p.poll() == nil, "one Ctrl-C ended the REPL")
		t.send("kept + 2")
		t.expect("42")
		t.expect("> ")

		-- Again, so a stop is not a one-off.
		t.send("spin()")
		t.expect("spinning")
		t.key(3)
		t.expect("interrupted")
		t.expect("> ")
		t.send("kept + 3")
		t.expect("43")
		t.expect("> ")

		-- A native the stop cannot reach: one Ctrl-C waits for it, the
		-- second ends the REPL.
		t.enter("fn nap()", ".. ")
		t.enter("    println(\"nap\" .. \"ping\")", ".. ")
		t.enter("    Os.sleep(60.0)", ".. ")
		t.enter("end", "> ")
		t.send("nap()")
		t.expect("napping")
		t.key(3)
		Os.sleep(0.5)
		assert(t.p.poll() == nil, "the first Ctrl-C ended the REPL")
		t.key(3)
		println(t.ended())
	end
end
"#,
    );
    // Ended by the signal, as with no handler at all: 128 + SIGINT.
    assert_eq!(stdout.trim(), "exit 130");
}

#[test]
fn env_lists_every_kind_of_declaration() {
    let root = scratch("env_kinds");
    let out = run_repl(
        &root,
        &[],
        "class P\nend\n\
         enum E\n    A\nend\n\
         interface I\n    fn f() -> integer\nend\n\
         type N = integer\n\
         local x = 1\n\
         fn g() -> integer\n    return 1\nend\n\
         :env\n",
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");
    let lines: Vec<&str> = stdout.lines().collect();
    for want in [
        "class P",
        "enum E",
        "interface I",
        "type N: integer",
        "local x: integer = 1",
        "fn g: fn() -> integer",
    ] {
        assert!(lines.contains(&want), "missing `{want}` in:\n{stdout}");
    }
}

/// The line editor, through a real terminal: a Saule program drives
/// `saule repl` over a `Pty` (input from a pipe takes the plain reader, with
/// no editor and no history). Unix only, as `/bin/sh`-free as it is, because
/// ConPTY's echo and line endings differ enough to need their own test.
#[test]
#[cfg(unix)]
fn at_a_terminal_input_spans_lines_ctrl_c_drops_it_and_history_is_kept() {
    let (stdout, home) = drive(
        "terminal",
        r#"class Main
	static fn main()
		local t = Term(Os.spawnPty(Os.args()[1], {"repl"})!)
		t.expect("> ")
		-- A definition over several lines is one turn.
		t.enter("fn twice(n: integer) -> integer", ".. ")
		t.enter("    return n * 2", ".. ")
		t.enter("end", "> ")
		t.send("twice(21) + 1000")
		t.expect("1042")
		t.expect("> ")
		-- Ctrl-C in the middle of a definition drops what was typed so far.
		t.enter("fn dropped() -> integer", ".. ")
		t.key(3)
		t.expect("^C")
		t.expect("> ")
		t.send(":type twice")
		t.expect("fn(integer) -> integer")
		t.expect("> ")
		t.send("dropped")
		t.expect("undefined name")
		t.expect("> ")
		-- Ctrl-D at an empty prompt ends the session cleanly.
		t.key(4)
		println(t.ended())
	end
end
"#,
    );
    assert_eq!(stdout.trim(), "exit 0");

    let history = std::fs::read_to_string(home.join("repl_history")).unwrap_or_default();
    for entry in ["twice(21) + 1000", ":type twice", "return n * 2"] {
        assert!(
            history.contains(entry),
            "`{entry}` not in history:\n{history}"
        );
    }
    // What Ctrl-C threw away was never entered.
    assert!(!history.contains("fn dropped"), "{history}");
}

#[test]
fn a_loaded_file_shows_only_what_it_prints() {
    // A file is a program: `:load` runs it as `saule run` would, without
    // echoing the value of its last line the way a typed line is echoed.
    let root = scratch("load_echo");
    write(
        &root,
        "prog.sau",
        "println(\"hi\")\nlocal done = true\ndone\n",
    );
    let out = run_repl(&root, &[], ":load prog.sau\ndone\n");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(stdout, "hi\ntrue\n");
}

#[test]
fn a_failed_turn_leaves_later_declarations_their_own_identity() {
    // A file is one turn, so its class and its failure land together.
    let root = scratch("failed_class_turn");
    write(
        &root,
        "fails.sau",
        "class A\n    fn hi() -> string\n        return \"A\"\n    end\nend\n\
         throw Error(\"after A\")\n",
    );
    let out = run_repl(
        &root,
        &[],
        ":load fails.sau\n\
         class B\n    fn hi() -> string\n        return \"B\"\n    end\nend\n\
         B().hi()\n\
         B()\n",
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success());
    assert!(stderr.contains("after A"), "{stderr}");
    assert_eq!(stdout, "\"B\"\nB {}\n");
}

#[test]
fn missing_target_exits_non_zero() {
    let root = scratch("missing");
    let out = run_repl(&root, &["does_not_exist.sau"], "");
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("does not exist"), "stderr: {stderr}");
}
