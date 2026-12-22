//! `saule` command-line driver — dispatch only. The actual work lives in:
//!
//! * [`cli`] — the `clap` command surface
//! * [`init`] — project scaffolding
//! * [`project`] — `saule.config` parsing and project-mode bootstrap
//! * [`run`] — file execution pipeline (lex → parse → typecheck → run → `Main`)

use std::path::Path;

use clap::{CommandFactory, Parser};

use cli::{Cli, Command, RunArgs};

mod bundle;
mod check;
mod cli;
mod disasm;
mod fmt;
mod init;
mod licenses;
mod pkg;
mod project;
mod repl;
mod run;
mod test;
mod uninstall;
mod update_notice;
mod upgrade;

/// Stack reserved for the thread the toolchain actually runs on, on every
/// platform except macOS (see [`main`] for why macOS stays on the first
/// thread and how it gets its stack instead).
///
/// A Saule call made inside one VM is a frame push and costs no native
/// stack, but a *re-entrant* one does: a native that calls back into
/// bytecode — `Table.sort`'s comparator, an operator overload, a
/// `toString` — runs a fresh VM on the native stack, several large Rust
/// frames per level. A comparator that sorts with itself nests like that
/// without bound, and on the default 8 MiB stack the abort is an
/// uncatchable `SIGABRT` rather than an error.
///
/// Reserving a large stack here is what makes
/// [`saule_runtime::call::MAX_CALL_DEPTH`] the binding limit instead of
/// the OS, so deep-but-bounded nesting runs and unbounded nesting gets a
/// real diagnostic. Its pages are faulted in only as the stack actually
/// grows. rustc does the same thing for the same reason.
///
/// The most it reserves, that is: see [`run_stack_size`].
const RUN_STACK_SIZE: usize = 1024 * 1024 * 1024;

/// The stack to reserve here: [`RUN_STACK_SIZE`], or half of the machine's
/// memory where that is less.
///
/// Linux does not treat a thread's stack as address space only. The C
/// library maps it as ordinary private memory, and under the kernel's
/// default overcommit rules a single mapping larger than the machine's
/// memory is refused outright. On a 1 GB netbook every Saule program asked
/// for 1 GiB, the kernel logged `__vm_enough_memory: … not enough memory`,
/// the spawn failed, and the program fell back to the main thread's 8 MiB
/// — losing the very headroom the large stack is there for. Half the
/// memory is granted, and still carries deep nesting comfortably.
fn run_stack_size() -> usize {
    stack_for_memory(physical_memory())
}

/// [`run_stack_size`] for a machine with `memory` bytes, or with an
/// unknown amount, which keeps the full reservation.
fn stack_for_memory(memory: Option<u64>) -> usize {
    match memory {
        Some(bytes) => {
            let half = usize::try_from(bytes / 2).unwrap_or(usize::MAX);
            RUN_STACK_SIZE.min(half).max(DEFAULT_MAIN_STACK_SIZE)
        }
        None => RUN_STACK_SIZE,
    }
}

/// The machine's memory in bytes: `MemTotal` from `/proc/meminfo` on Linux,
/// where it matters (see [`run_stack_size`]); unknown elsewhere.
fn physical_memory() -> Option<u64> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = info.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    kb.checked_mul(1024)
}

fn main() {
    // macOS: stay on the process's first thread. AppKit refuses window and
    // menu work from anywhere else — `Window.create` on a spawned thread dies
    // in `-[NSApplication setMainMenu:]` with an uncatchable
    // `NSInternalInconsistencyException` — and minifb pumps the event queue
    // from whichever thread opened the window, so the whole program has to
    // run here. The stack this thread gets is set by the linker in
    // `build.rs`, because a thread's stack cannot be resized after exec.
    if cfg!(target_os = "macos") {
        real_main(MACOS_MAIN_STACK_SIZE);
        return;
    }

    // Everything runs on the big-stack thread; `main` only joins it and
    // forwards the exit code. Nothing below should call `std::process::exit`
    // expecting to bypass this.
    let stack = run_stack_size();
    let spawned = std::thread::Builder::new()
        .name("saule-main".into())
        .stack_size(stack)
        .spawn(move || real_main(stack));

    match spawned {
        // A panic in the child has already printed its message; propagate it
        // as a non-zero exit rather than a second panic message from `main`.
        Ok(child) => {
            if child.join().is_err() {
                std::process::exit(101);
            }
        }
        // A platform that won't give us the reservation (32-bit address
        // space, a restrictive ulimit) still runs — just with whatever the
        // main thread has, which is what the conservative figure here says.
        // Nesting then reports a stack overflow much sooner, which is the
        // honest answer: the stack really is that small.
        Err(_) => real_main(DEFAULT_MAIN_STACK_SIZE),
    }
}

/// What the linker gives the macOS main thread — see `build.rs`, which must
/// say the same number.
const MACOS_MAIN_STACK_SIZE: usize = 512 * 1024 * 1024;

/// What a main thread has when we could not spawn our own: the usual 8 MiB
/// default, assumed rather than measured, and deliberately not generous.
const DEFAULT_MAIN_STACK_SIZE: usize = 8 * 1024 * 1024;

fn real_main(stack_size: usize) {
    // How much stack nested calls may spend before the runtime reports a
    // stack overflow instead of walking off the end of it. Only this
    // function knows the answer: it is the thread `main` just arranged.
    saule_runtime::call::set_stack_budget(stack_size);

    // An executable `saule build` made: run the program packed into it, and
    // never read the command line as saule's own.
    if let Some(code) = bundle::run_embedded() {
        std::process::exit(code);
    }
    if update_notice::run_worker_if_requested() {
        return;
    }
    // `saule run FILE …` with a built program for FILE: the first line of
    // one built with `--shared` asks for exactly this. Everything after
    // the file is the program's.
    if let Some(code) = bundle::run_given() {
        std::process::exit(code);
    }

    let cli = Cli::parse();
    // `saule upgrade` finds the newest release itself, and a saule being
    // uninstalled has no use for one.
    if !matches!(
        cli.command,
        Some(Command::Upgrade(_) | Command::Uninstall(_))
    ) {
        update_notice::maybe_notice();
    }

    if cli.version {
        // The long form: a development build says so, and says which commit,
        // because "saule 26.7" in a bug report should only ever mean the
        // released 26.7.
        println!("saule {}", saule_version::FULL);
        return;
    }

    // Bare `saule`: print help and exit 0, matching the pre-clap behaviour.
    let Some(command) = cli.command else {
        let _ = Cli::command().print_help();
        println!();
        return;
    };

    match command {
        Command::Run(args) => cmd_run(args),
        Command::Repl(args) => repl::cmd_repl(args),
        Command::Build(args) => bundle::cmd_build(args),
        Command::Check(args) => check::cmd_check(args.target, args.dump_type_coverage, args.json),
        Command::Fmt(args) => fmt::cmd_fmt(&args),
        Command::Init(args) => init::cmd_init(&args.name, args.lib, args.license.as_deref()),
        Command::Install(args) => pkg::cmd_install(args.package, args.alias, args.offline),
        Command::Update(args) => pkg::cmd_update(args.package, args.check),
        Command::Remove(args) => pkg::cmd_remove(&args.package, args.purge),
        Command::List(args) => pkg::cmd_list(args.global),
        Command::Upgrade(args) => upgrade::cmd_upgrade(args),
        Command::Uninstall(args) => uninstall::cmd_uninstall(args),
        Command::Disasm(args) => disasm::cmd_disasm(args.target, args.deps),
        Command::Test(args) => test::cmd_test(
            args.target,
            args.filter,
            args.update_snapshots,
            args.exact,
            args.list,
            if args.json { test::Format::Json } else { test::Format::Text },
        ),
        Command::Publish(args) => pkg::publish::cmd_publish(args),
    }
}

/// Route `saule run` to project or single-file mode.
///
/// The only question asked is whether the target is a directory. Nothing
/// sniffs file extensions and nothing probes for a `saule.config` to guess
/// the user's intent: the first positional is the target and every one
/// after it is script argv, so there is nothing left to disambiguate.
fn cmd_run(args: RunArgs) {
    if args.profile_bytecode {
        if !saule_vm::profile::SUPPORTED {
            eprintln!(
                "error: this build cannot profile bytecode — the counting dispatch loop is \n\
                 behind a feature, because merely compiling it costs 2-3% on the benchmarks.\n\
                 Rebuild with:  cargo build --release --features profile -p saule-cli"
            );
            std::process::exit(1);
        }
        saule_vm::profile::enable();
    }
    saule_runtime::stdlib::os::set_script_args(args.script_args());

    match args.profile.as_deref() {
        Some("-") => saule_vm::sampling::start(None),
        Some(file) => saule_vm::sampling::start(Some(file.into())),
        None => saule_vm::sampling::start_from_env(),
    }

    match args.target {
        None => project::run_project(Path::new(".")),
        Some(target) if target.is_dir() => project::run_project(&target),
        Some(target) => run::run_file(target, false),
    }

    // Only on a clean finish: a failing run exits from inside, and a
    // partial histogram of a program that died is not something to reason
    // about optimisations from.
    if let Some(report) = saule_vm::profile::take() {
        eprint!("\n{}", report.render(PROFILE_ROWS));
    }
    saule_vm::sampling::finish();
}

/// Rows per table in a `--profile-bytecode` report. The tail of a bytecode
/// histogram is long and flat; the top of it is the whole question.
const PROFILE_ROWS: usize = 20;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const GIB: u64 = 1024 * 1024 * 1024;

    /// The HP Mini 210: 1 GB, of which the kernel reports a little less. A
    /// 1 GiB stack was refused there; half of what it has is granted.
    #[test]
    fn a_small_machine_reserves_half_its_memory() {
        let netbook = 1_013_000 * 1024;
        assert_eq!(stack_for_memory(Some(netbook)), (netbook / 2) as usize);
    }

    #[test]
    fn a_machine_with_room_reserves_the_full_stack() {
        assert_eq!(stack_for_memory(Some(16 * GIB)), RUN_STACK_SIZE);
        assert_eq!(stack_for_memory(Some(2 * GIB)), RUN_STACK_SIZE);
    }

    #[test]
    fn unknown_memory_reserves_the_full_stack() {
        assert_eq!(stack_for_memory(None), RUN_STACK_SIZE);
    }

    /// However little there is, never less than a main thread would have:
    /// the spawned thread is no worse than falling back.
    #[test]
    fn a_tiny_machine_still_gets_the_default_stack() {
        assert_eq!(
            stack_for_memory(Some(4 * 1024 * 1024)),
            DEFAULT_MAIN_STACK_SIZE
        );
    }

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from(args).expect("args should parse")
    }

    fn run_args(args: &[&str]) -> RunArgs {
        match parse(args).command {
            Some(Command::Run(r)) => r,
            other => panic!("expected a run command, got {other:?}"),
        }
    }

    #[test]
    fn bare_run_is_the_current_directory() {
        let parsed = run_args(&["saule", "run"]);
        assert_eq!(parsed.target, None);
        assert!(parsed.args.is_empty());
    }

    #[test]
    fn target_is_taken_verbatim_whatever_its_shape() {
        // No extension sniffing: a directory, a `.sau` file and an
        // extensionless path all arrive as the same plain target, and the
        // directory check happens later against the filesystem.
        for target in ["src/main.sau", "examples/bf", "somescript"] {
            let parsed = run_args(&["saule", "run", target]);
            assert_eq!(parsed.target, Some(PathBuf::from(target)));
            assert!(parsed.args.is_empty());
        }
    }

    #[test]
    fn a_windows_escaped_trailing_quote_is_stripped_from_a_path() {
        // `saule run ".\examples\UI Project\"` reaches the program as
        // `.\examples\UI Project"`: the shell quotes the argument because it
        // has a space, and the trailing `\` escapes the closing `"` under
        // the MSVC rules Rust's argument parsing follows. Tab completion
        // produces exactly that, so it is the ordinary way to name such a
        // directory — and it used to fail with `file '...UI Project"' does
        // not exist`, naming a quote the user never typed.
        let parsed = run_args(&["saule", "run", r#".\examples\UI Project""#]);
        let want = if cfg!(windows) {
            r".\examples\UI Project"
        } else {
            // On Unix `"` is an ordinary filename character, so the argument
            // is a real path and must survive untouched.
            r#".\examples\UI Project""#
        };
        assert_eq!(parsed.target, Some(PathBuf::from(want)));
    }

    #[test]
    fn only_a_trailing_quote_is_stripped() {
        // A quote anywhere but the end is left alone even on Windows: the
        // fix-up exists for one specific escaping artefact, not to sanitise
        // paths in general.
        for target in [r#"a"b"#, r#""quoted"#, "plain"] {
            let parsed = run_args(&["saule", "run", target]);
            assert_eq!(parsed.target, Some(PathBuf::from(target)), "{target}");
        }
    }

    #[test]
    fn separator_alone_means_project_mode_with_argv() {
        // The case the old extension-sniffing existed to handle: a project
        // that takes a filename of its own must not have it parsed as Saule.
        let parsed = run_args(&["saule", "run", "--", "input.bf"]);
        assert_eq!(parsed.target, None);
        assert_eq!(parsed.script_args(), vec!["input.bf"]);
    }

    #[test]
    fn target_and_argv_can_both_be_given() {
        let parsed = run_args(&["saule", "run", "f.sau", "--", "a", "b"]);
        assert_eq!(parsed.target, Some(PathBuf::from("f.sau")));
        assert_eq!(parsed.args, vec!["a", "b"]);
    }

    #[test]
    fn script_args_may_look_like_flags() {
        let parsed = run_args(&["saule", "run", "--", "-v", "--help", "-"]);
        assert_eq!(parsed.target, None);
        assert_eq!(parsed.args, vec!["-v", "--help", "-"]);
    }

    #[test]
    fn positionals_after_the_target_are_script_argv() {
        // `saule run tool.sau input.md`, the way every other script runner
        // is invoked. The first positional is the target and the rest are
        // argv, so nothing is guessed — an older heuristic that ignored the
        // target and forwarded *both* words is what this replaced.
        let parsed = run_args(&["saule", "run", "tool.sau", "input.md"]);
        assert_eq!(parsed.target, Some(PathBuf::from("tool.sau")));
        assert_eq!(parsed.script_args(), vec!["input.md"]);
    }

    #[test]
    fn both_argv_spellings_concatenate_in_order() {
        let parsed = run_args(&["saule", "run", "t.sau", "a", "--", "-v"]);
        assert_eq!(parsed.target, Some(PathBuf::from("t.sau")));
        assert_eq!(parsed.script_args(), vec!["a", "-v"]);
    }

    #[test]
    fn a_flag_after_the_target_is_still_this_commands_flag() {
        // Without a `--` a leading `-` belongs to `saule run`, wherever it
        // is written.
        let parsed = run_args(&["saule", "run", "t.sau", "--profile-bytecode"]);
        assert!(parsed.profile_bytecode);
        assert!(parsed.script_args().is_empty());
    }

    #[test]
    fn version_flag_has_both_spellings() {
        for spelling in ["-v", "-V", "--version"] {
            assert!(parse(&["saule", spelling]).version, "{spelling} failed");
        }
    }

    #[test]
    fn init_requires_a_name() {
        assert!(Cli::try_parse_from(["saule", "init"]).is_err());
        match parse(&["saule", "init", "demo"]).command {
            Some(Command::Init(args)) => {
                assert_eq!(args.name, "demo");
                assert!(!args.lib, "an app is the default shape");
            }
            other => panic!("expected init, got {other:?}"),
        }
    }

    #[test]
    fn init_lib_selects_the_library_shape() {
        match parse(&["saule", "init", "demo", "--lib"]).command {
            Some(Command::Init(args)) => {
                assert_eq!(args.name, "demo");
                assert!(args.lib);
                assert_eq!(args.license, None);
            }
            other => panic!("expected init, got {other:?}"),
        }
    }

    #[test]
    fn the_old_vm_flag_is_still_accepted() {
        // There is one engine now; a script that named it keeps running.
        assert!(run_args(&["saule", "run", "--vm"]).vm);
    }

    #[test]
    fn the_tree_walker_flag_is_gone() {
        assert!(Cli::try_parse_from(["saule", "run", "--interp"]).is_err());
    }

    #[test]
    fn unknown_subcommands_are_rejected() {
        assert!(Cli::try_parse_from(["saule", "frobnicate"]).is_err());
    }

    fn check_args(args: &[&str]) -> crate::cli::CheckArgs {
        match parse(args).command {
            Some(Command::Check(c)) => c,
            other => panic!("expected a check command, got {other:?}"),
        }
    }

    #[test]
    fn check_defaults_to_rendered_output() {
        let parsed = check_args(&["saule", "check"]);
        assert_eq!(parsed.target, None);
        assert!(!parsed.json, "--json must be opt-in");
        assert!(!parsed.dump_type_coverage);
    }

    #[test]
    fn check_json_is_independent_of_the_target_and_of_coverage() {
        // The flag composes: it changes how diagnostics are emitted, not
        // which ones are produced or what is examined.
        let parsed = check_args(&["saule", "check", "--json"]);
        assert!(parsed.json);
        assert_eq!(parsed.target, None);

        let parsed = check_args(&["saule", "check", "src/main.sau", "--json"]);
        assert!(parsed.json);
        assert_eq!(parsed.target, Some(PathBuf::from("src/main.sau")));

        let parsed = check_args(&["saule", "check", "--json", "--dump-type-coverage"]);
        assert!(parsed.json);
        assert!(parsed.dump_type_coverage);
    }

    fn disasm_args(args: &[&str]) -> crate::cli::DisasmArgs {
        match parse(args).command {
            Some(Command::Disasm(d)) => d,
            other => panic!("expected a disasm command, got {other:?}"),
        }
    }

    #[test]
    fn bare_disasm_is_the_current_directory() {
        // Same target rule as `run` and `check`, so the three never disagree
        // about what they are looking at.
        let parsed = disasm_args(&["saule", "disasm"]);
        assert_eq!(parsed.target, None);
        assert!(!parsed.deps);
    }

    #[test]
    fn disasm_takes_a_target_and_an_optional_deps_flag() {
        let parsed = disasm_args(&["saule", "disasm", "src/main.sau"]);
        assert_eq!(parsed.target, Some(PathBuf::from("src/main.sau")));
        assert!(!parsed.deps);

        let parsed = disasm_args(&["saule", "disasm", "src/main.sau", "--deps"]);
        assert_eq!(parsed.target, Some(PathBuf::from("src/main.sau")));
        assert!(parsed.deps);

        let parsed = disasm_args(&["saule", "disasm", "--deps"]);
        assert_eq!(parsed.target, None);
        assert!(parsed.deps);
    }

    fn repl_args(args: &[&str]) -> crate::cli::ReplArgs {
        match parse(args).command {
            Some(Command::Repl(r)) => r,
            other => panic!("expected a repl command, got {other:?}"),
        }
    }

    #[test]
    fn bare_repl_defaults_to_the_current_directory() {
        let parsed = repl_args(&["saule", "repl"]);
        assert_eq!(parsed.target, None);
    }

    #[test]
    fn repl_accepts_an_optional_file_or_directory_target() {
        for target in ["src/main.sau", "examples/bf"] {
            let parsed = repl_args(&["saule", "repl", target]);
            assert_eq!(parsed.target, Some(PathBuf::from(target)));
        }
    }

    #[test]
    fn the_command_surface_is_internally_consistent() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }
}
