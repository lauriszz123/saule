//! Command-line surface: the `clap` definitions and nothing else. Each
//! subcommand's actual work lives in its own module ([`crate::run`],
//! [`crate::repl`], [`crate::fmt`], [`crate::init`], [`crate::project`]).

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::fmt::FmtArgs;

/// Parse a path argument, undoing Windows' argument-escaping quirk.
///
/// `saule run ".\examples\UI Project\"` arrives at the program as
/// `.\examples\UI Project"` — with a quote the user never typed and the
/// directory separator gone. The shell quotes the argument because it
/// contains a space, and the trailing `\` then escapes the closing `"` under
/// the MSVC command-line rules Rust's argument parsing follows. Tab
/// completion produces exactly this shape, so it is the *normal* way to name
/// a directory whose path contains a space, not a user mistake.
///
/// Stripping the quote is unambiguous rather than a guess: Win32 reserves `"`
/// along with `* : < > ? \ /`, so it cannot appear anywhere in a legal
/// Windows path, and one that reaches here was never part of the name. Only
/// a **trailing** quote is removed, and only on Windows — on Unix `"` is an
/// ordinary filename character and stripping it would corrupt real paths.
///
/// A `value_parser` rather than a fix-up at the call sites, because there
/// are four of them and a fifth would forget.
pub(crate) fn path_arg(raw: &str) -> Result<PathBuf, String> {
    let cleaned = if cfg!(windows) {
        raw.strip_suffix('"').unwrap_or(raw)
    } else {
        raw
    };
    Ok(PathBuf::from(cleaned))
}

/// Parse an argument that may be either a package or a path.
///
/// `saule install` takes both, so an argument naming a directory arrives with
/// the same Windows escaping artefact [`path_arg`] exists for — see there for
/// why a trailing quote cannot be part of a real path. Kept as a `String`
/// rather than a `PathBuf` because a package is not a path and reading
/// `lauriszz123@uikit` through `Path` only to print it back would be a lie
/// about what it is.
pub(crate) fn package_arg(raw: &str) -> Result<String, String> {
    Ok(path_arg(raw)?.to_string_lossy().into_owned())
}

#[derive(Debug, Parser)]
#[command(
    name = "saule",
    about = "The Saule programming language",
    // The version string is printed by hand in `main` so it keeps its
    // long-standing wording rather than clap's `saule <version>` default.
    disable_version_flag = true,
    // Bare `saule` prints help and exits 0, as it always has. clap's
    // `arg_required_else_help` would exit 2 instead.
    subcommand_required = false
)]
pub(crate) struct Cli {
    /// Print the version and exit.
    #[arg(short = 'v', short_alias = 'V', long)]
    pub version: bool,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    Run(RunArgs),
    Repl(ReplArgs),
    Build(BuildArgs),
    Check(CheckArgs),
    Fmt(FmtArgs),
    Init(InitArgs),
    Install(InstallArgs),
    Publish(PublishArgs),
    Update(UpdateArgs),
    Remove(RemoveArgs),
    List(ListArgs),
    Upgrade(UpgradeArgs),
    Uninstall(UninstallArgs),
    Disasm(DisasmArgs),
    Test(TestArgs),
}

/// `saule build [TARGET] [-o OUT] [--keep-source] [--shared[=SAULE]]`
#[derive(Debug, Args)]
#[command(
    about = "Build a project into one executable",
    long_about = "\
Build a project into one executable that runs without Saule installed.

  saule build                 the project in the current directory → build/<name>
  saule build <dir>           the project rooted at <dir>
  saule build <file.sau>      that file, on its own → build/<file>
  saule build -o <path>       write the executable to <path>

The program is compiled to bytecode and packed into a copy of this saule
binary, together with the native packages it imports and the files the
project lists under `bundle:` in saule.config (default: [\"assets\"]).
Arguments given to the built program reach it as Os.args().

The first run unpacks the bundled files and native packages into a cache
directory, and Project.root points there. The bytecode keeps line numbers
for error messages but not the source text, unless --keep-source is given.

The executable runs on the platform it was built on, with the same Saule
version inside it.

  saule build --shared              leave the runtime out: this saule runs it
  saule build --shared=/bin/saule   the saule at that path does

With --shared the output is the program alone, a few hundred kilobytes, and
the saule it names runs it: several programs then share one runtime on a
machine. That saule has to be the build this one is, and the native packages
the program imports are loaded from its home (SAULE_HOME) instead of
travelling in the file. On Unix the output is executable as it is; anywhere,
`saule run <output>` runs it."
)]
pub(crate) struct BuildArgs {
    /// Project directory or `.sau` file. Defaults to the current directory.
    #[arg(value_name = "TARGET", value_parser = path_arg)]
    pub target: Option<PathBuf>,

    /// Where to write the executable.
    #[arg(short = 'o', long = "output", value_name = "PATH", value_parser = path_arg)]
    pub output: Option<PathBuf>,

    /// Keep the source text in the bytecode, so runtime errors show the
    /// offending line as `saule run` does.
    #[arg(long)]
    pub keep_source: bool,

    /// Leave the runtime and the native packages out of the output: it is
    /// run by the saule at this path (this one, when no path is given).
    #[arg(
        long,
        value_name = "SAULE",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "",
        value_parser = path_arg
    )]
    pub shared: Option<PathBuf>,
}

/// `saule test [TARGET] [--filter TEXT]`
#[derive(Debug, Args)]
#[command(
    about = "Run a project's tests",
    long_about = "Run every top-level `fn test_name()` in a file under `tests/`, or in one \
                  ending `_test.sau` under the project's source directories. A test passes \
                  unless an `assert` fails, a `throw` goes uncaught, or a runtime error occurs. \
                  Exits non-zero if any test failed."
)]
pub(crate) struct TestArgs {
    /// Project directory or `.sau` file. Defaults to the current directory.
    #[arg(value_name = "TARGET", value_parser = path_arg)]
    pub target: Option<PathBuf>,

    /// Only run tests whose name contains this text.
    #[arg(long, value_name = "TEXT")]
    pub filter: Option<String>,

    /// Take each picture snapshot as drawn now, in place of the one kept.
    #[arg(long)]
    pub update_snapshots: bool,

    /// With `--filter`: only the test or group of exactly that full name
    /// (a group with everything in it).
    #[arg(long, requires = "filter")]
    pub exact: bool,

    /// List the tests, each with its file and line, without running them.
    #[arg(long)]
    pub list: bool,

    /// Write one JSON object a line (each test listed, or each result), for
    /// an editor's test explorer.
    #[arg(long)]
    pub json: bool,
}

/// `saule disasm [TARGET] [--deps]`
///
/// Mirrors `run`'s and `check`'s target rules — directory (or absent) means
/// project mode, a file means that file — so the three never disagree about
/// what they are looking at.
#[derive(Debug, Args)]
#[command(
    about = "Compile to bytecode and print the disassembly",
    long_about = "Compile to bytecode and print the disassembly.

  saule disasm                 every module in the project in the current directory
  saule disasm <dir>           every module in the project rooted at <dir>
  saule disasm <file.sau>      that file's chunk
  saule disasm <file> --deps   that file, plus the modules it imports

A debugging aid for the bytecode compiler, not a user-facing format: the
listing shows one line per instruction with registers, constants and
resolved jump targets. Each chunk names its own source on its first line.

Imports are resolved at compile time, so a file that is part of an import
graph is compiled together with that graph rather than on its own — which is
what lets a class declared in one module and extended in another have one
layout. Project mode roots at every source file in turn, not only the entry,
so a module nothing imports yet is disassembled too and a library needs no
entry point.

The compiler is under construction. Anything it cannot compile yet is
reported by name rather than silently omitted, so the output is either a
complete chunk or an explicit gap."
)]
pub(crate) struct DisasmArgs {
    /// Project directory or `.sau` file. Defaults to the current directory.
    #[arg(value_name = "TARGET", value_parser = path_arg)]
    pub target: Option<PathBuf>,

    /// Also disassemble the modules the target imports.
    ///
    /// Ignored in project mode, which emits every module either way.
    #[arg(long)]
    pub deps: bool,
}

/// `saule check [TARGET]`
///
/// Mirrors `run`'s target rules — directory (or absent) means project mode,
/// a file means that file alone — so the two commands never disagree about
/// what they are looking at.
#[derive(Debug, Args)]
#[command(
    about = "Type-check a project or a source file without running it",
    long_about = "\
Type-check a project or a source file without running it.

  saule check                the project in the current directory
  saule check <dir>          the project rooted at <dir>
  saule check <file.sau>     that file, on its own
  saule check -              the program read from standard input

Reports every diagnostic rather than stopping at the first, and in project
mode checks every `.sau` file under `src_dirs` — not only what the entry
point imports. Exits non-zero when anything is reported, so it can gate CI.
Libraries (`kind: \"library\"`) have no entry point and check normally."
)]
pub(crate) struct CheckArgs {
    /// Project directory or `.sau` file. Defaults to the current directory.
    #[arg(value_name = "TARGET", value_parser = path_arg)]
    pub target: Option<PathBuf>,

    /// Report how much of each file the type checker proved a type for.
    ///
    /// The bytecode compiler picks a typed opcode only where a type is
    /// known, so this is the measurement `VM_DESIGN.md` §24.1 asks for
    /// before that work is depended on. Diagnostics are unaffected.
    #[arg(long)]
    pub dump_type_coverage: bool,

    /// Write the diagnostics to stdout as JSON instead of rendering them.
    ///
    /// For anything that has to *act* on the error list rather than read it:
    /// a build script, an editor not using the LSP, a CI job, or a harness
    /// running the compiler over a great many generated programs. The
    /// rendered form is for a person and has to be screen-scraped otherwise,
    /// which fails quietly the moment the layout changes.
    ///
    /// The shape is `saule-diagnostics`' published contract — the same one
    /// the web playground already consumes. The exit status is unchanged, so
    /// this stays usable as a CI gate.
    #[arg(long)]
    pub json: bool,
}

/// `saule run [TARGET] [ARGS...] [-- ARGS...]`
///
/// Exactly one thing decides project mode from single-file mode: whether
/// `TARGET` is a directory. The first positional is that target and every
/// one after it is script argv. Everything after `--` is script argv too
/// and is never interpreted by the CLI, which is what lets a project take
/// a filename of its own (`saule run -- input.bf`) without the CLI trying
/// to parse it as the target.
#[derive(Debug, Args)]
#[command(
    about = "Run a project or a single source file",
    long_about = "\
Run a project or a single source file.

  saule run                  the project in the current directory
  saule run <dir>            the project rooted at <dir>
  saule run <file.sau>       that file, on its own
  saule run <file> a b       that file, with Os.args() = [\"a\", \"b\"]
  saule run -                the program read from standard input
  saule run -- a b           the current project, with Os.args() = [\"a\", \"b\"]
  saule run <file> -- -v     that file, with a script argument starting `-`
  saule run <built> a -v     a program `saule build` made: all that follows is its own

TARGET picks project mode when it is a directory (or absent) and single-file
mode when it is a file. The first positional is the target; every positional
after it is script argv. Use `--` to give argv to the project in the current
directory, or to pass an argument that starts with `-`."
)]
pub(crate) struct RunArgs {
    /// Project directory or `.sau` file. Defaults to the current directory.
    #[arg(value_name = "TARGET", value_parser = path_arg)]
    pub target: Option<PathBuf>,

    /// Arguments written straight after the target, without a `--`.
    ///
    /// The first positional is the target and every one after it is script
    /// argv, which is unambiguous and is how `python`, `node` and `lua` all
    /// read their own command lines. Requiring the separator for the
    /// ordinary case — `saule run tool.sau input.md` — turned the common
    /// invocation into an error and the rare one into the only spelling.
    ///
    /// An argument that starts with `-` still needs `--` before it, since
    /// otherwise it is this command's own flag.
    #[arg(value_name = "ARGS")]
    pub trailing: Vec<String>,

    /// Arguments forwarded to the script's `Os.args()`, after a `--`.
    ///
    /// Still the way to give argv to the *project* in the current directory
    /// (`saule run -- input.bf`, where the filename must not be read as the
    /// target), and the only way to pass one that begins with `-`.
    #[arg(last = true, allow_hyphen_values = true, value_name = "ARGS")]
    pub args: Vec<String>,

    /// Accepted and ignored: the bytecode VM is the only engine. Kept so a
    /// script that stated the engine it meant, back when there were two,
    /// still runs.
    #[arg(long, hide = true)]
    pub vm: bool,

    /// Count what the bytecode VM executes and print an opcode and
    /// opcode-pair histogram to stderr when the program finishes.
    ///
    /// The collector `VM_DESIGN.md` §16 requires before a superinstruction
    /// is added: it reports which opcodes dominate a run and which
    /// *statically adjacent* pairs are worth fusing.
    ///
    /// Needs a binary built with the `profile` feature — the counting loop
    /// is not compiled otherwise, and this flag says so rather than
    /// reporting an empty run:
    ///
    ///     cargo build --release --features profile -p saule-cli
    ///
    /// Measure a release build. A debug build's costs are not the costs the
    /// optimisation is aimed at.
    #[arg(long = "profile-bytecode")]
    pub profile_bytecode: bool,

    /// Measure which Saule functions the program spends its time in, and
    /// print a table of them when it finishes: each function's own time and
    /// the time with it anywhere on the stack.
    ///
    /// `--profile=FILE` writes the table to FILE instead, and keeps it up to
    /// date while the program runs, so a program that never finishes
    /// cleanly still leaves one. A program started some other way (a built
    /// executable, an app a window manager started) is profiled with the
    /// environment variable `SAULE_PROFILE=1` or `SAULE_PROFILE=FILE`.
    #[arg(long, value_name = "FILE", num_args = 0..=1, require_equals = true, default_missing_value = "-")]
    pub profile: Option<String>,
}

impl RunArgs {
    /// Everything the script sees as `Os.args()`.
    ///
    /// The two spellings concatenate in the order they were written, so
    /// `saule run t.sau a -- -v` reaches the script as `["a", "-v"]`.
    pub fn script_args(&self) -> Vec<String> {
        let mut out = self.trailing.clone();
        out.extend(self.args.iter().cloned());
        out
    }
}

/// `saule repl [TARGET]`
///
/// Mirrors `run`'s and `check`'s target rules: a directory (or nothing)
/// starts a session there and picks up `saule.config` if one is present;
/// a `.sau` file loads that file into the session first and then drops
/// into the prompt.
#[derive(Debug, Args)]
#[command(
    about = "Start an interactive Saule REPL",
    long_about = "\
Start an interactive Saule session.

  saule repl                 start in the current directory (uses saule.config if present)
  saule repl <dir>           start rooted at <dir> (uses <dir>/saule.config if present)
  saule repl <file.sau>      load <file.sau> into the session, then start the prompt

Statements, declarations and expressions run incrementally in one VM:
bindings, functions, classes, enums, imports and mutable state persist
across turns, and errors roll back without disturbing prior bindings.

Commands inside the prompt:
  :help          list REPL commands
  :type <expr>   show the inferred static type of an expression
  :env           list bindings defined in the current session
  :load <file>   execute a .sau file into the current session
  :reset         clear all bindings and start a fresh session
  :clear         clear the terminal screen
  :quit          exit the REPL"
)]
pub(crate) struct ReplArgs {
    /// Project directory or `.sau` file to preload. Defaults to the current directory.
    #[arg(value_name = "TARGET", value_parser = path_arg)]
    pub target: Option<PathBuf>,
}

/// `saule init <name>`
#[derive(Debug, Args)]
#[command(about = "Scaffold a new Saule project in ./<name>")]
pub(crate) struct InitArgs {
    /// Directory to create; also the project's `name:`.
    #[arg(value_name = "NAME")]
    pub name: String,

    /// Scaffold a library — importable by other projects, with no entry point.
    #[arg(long)]
    pub lib: bool,

    /// License to write as LICENSE and `license:`: MIT, Apache-2.0,
    /// BSD-3-Clause, MPL-2.0 or none. A library is asked, MIT by default.
    #[arg(long, value_name = "ID")]
    pub license: Option<String>,
}

/// `saule install [<package>]`
#[derive(Debug, Args)]
#[command(
    about = "Install a package, or everything this project needs",
    long_about = "\
Install a package, or everything this project needs.

    saule install lauriszz123@saule-shine         -- the newest tagged version
    saule install lauriszz123@saule-shine:v0.1.0  -- a specific tag or branch
    saule install ../uikit                        -- a project on this machine
    saule install                                 -- everything in saule.config
    saule install --offline                       -- the same, from what is installed

A package is `<owner>@<repo>`, pinned to a version with `:<version>`. Without
one, the newest tag is installed and then recorded — so a fresh clone of this
project gets that same version rather than whatever is newest that day, and
`saule update` is the one thing that moves it on. A repository with no tags
falls back to its default branch.

A package is installed once, globally, and shared by every project; this
project records only which ones it uses, in `dependencies:`.

A path is different in kind: it is used **where it lies**, so nothing is
copied and your edits to it take effect immediately. That is what to reach for
with a library you are developing alongside the project that uses it.

What the repository holds decides how a package installs: a Saule project (it
has a saule.config) has its source installed, and a Rust crate is built with
cargo and its library installed.

`--offline` installs what saule.lock records without the network: each
package must already be installed, at the commit saule.lock names, by this
project or another. The first one that is not is named, and nothing is
fetched."
)]
pub(crate) struct InstallArgs {
    /// `<owner>@<repo>[:<version>]`, or a path to a project on this machine.
    /// Omit to install what this project's `dependencies:` already name.
    #[arg(value_name = "PACKAGE", value_parser = package_arg)]
    pub package: Option<String>,

    /// Import the package under this name instead of its own, recorded in
    /// `aliases:` — for two packages that claim the same name.
    #[arg(long = "as", value_name = "NAME")]
    pub alias: Option<String>,

    /// Install what saule.lock records from what is already installed, and
    /// fail rather than fetch.
    #[arg(long, conflicts_with_all = ["package", "alias"])]
    pub offline: bool,
}

/// `saule update [<package>]`
#[derive(Debug, Args)]
#[command(
    about = "Update packages to their newest version",
    long_about = "\
Update this project's packages to their newest tagged version.

    saule update               -- every package this project depends on
    saule update uikit         -- just that one
    saule update --check       -- report what is behind, change nothing

A `dependencies:` entry records an exact version rather than a range, so this
is the only thing that ever rewrites one — and it rewrites it in place, next
to the version it replaced.

A package pinned to a tag moves to the newest tag. One tracking a *branch* is
compared by commit instead, since the ref name never changes, and is
reinstalled from that same branch.

`--check` installs nothing and exits 1 when something is behind, or 2 when a
package could not be reached at all — so CI can tell \"out of date\" from \"I
could not find out\".

Path dependencies are left alone: they are used where they lie, so there is
nothing to update."
)]
pub(crate) struct UpdateArgs {
    /// The package to update. Omit for every package in the project.
    #[arg(value_name = "PACKAGE", value_parser = package_arg)]
    pub package: Option<String>,

    /// Report what is out of date and exit, installing nothing.
    #[arg(long)]
    pub check: bool,
}

/// `saule remove <package>`
#[derive(Debug, Args)]
#[command(
    about = "Remove a package from this project",
    long_about = "\
Remove a package from this project's `dependencies:`.

The installed copy is kept, because other projects on this machine may be
using it. `--purge` deletes it as well.

The package may be named however is convenient: `owner@repo:v1`, `owner@repo`,
just `repo`, or the name you `import` it under."
)]
pub(crate) struct RemoveArgs {
    /// The package, or a relative path exactly as it appears in the config.
    #[arg(value_name = "PACKAGE")]
    pub package: String,

    /// Also delete the globally installed copy, not just this project's
    /// reference to it.
    #[arg(long)]
    pub purge: bool,
}

/// `saule list`
#[derive(Debug, Args)]
#[command(
    about = "List this project's dependencies, and what is installed for them",
    long_about = "\
List this project's dependencies and what is installed for each.

Packages are installed globally and shared, so `--global` shows everything on
this machine rather than what one project asked for."
)]
pub(crate) struct ListArgs {
    /// Every package installed on this machine, whichever project asked for it.
    #[arg(long)]
    pub global: bool,
}

/// `saule upgrade [--check] [--channel C] [--version V] [--yes]`
#[derive(Debug, Args)]
#[command(
    about = "Install the newest Saule over this one",
    long_about = "\
Install the newest Saule release over the saule that is running.

  saule upgrade                  the newest release on this install's channel
  saule upgrade --check          say whether there is one, install nothing
  saule upgrade --channel latest move to the other channel and upgrade
  saule upgrade --version 26.34  that release exactly, older ones included

This runs the same installer as `curl -fsSL .../install.sh | sh` (install.ps1
on Windows), which picks the archive for this machine, checks it against the
release's SHA256SUMS, and replaces both `saule` and `saule-lsp`. A saule that
is already the newest says so and installs nothing.

The installer puts saule in SAULE_HOME/bin (~/.saule/bin by default). A saule
anywhere else, such as a `cargo build`, is not replaced without asking: the
command says where it is and asks before overwriting it. `--yes` answers for
a script.

`--check` exits 1 when a newer release is available, and 2 when it could not
find out."
)]
pub(crate) struct UpgradeArgs {
    /// Say whether a newer release is available, and install nothing.
    #[arg(long)]
    pub check: bool,

    /// The channel to upgrade on, remembered for next time. Defaults to the
    /// one this install was made from.
    #[arg(long, value_enum, value_name = "CHANNEL")]
    pub channel: Option<Channel>,

    /// Install exactly this release, such as 26.34, even if it is older.
    #[arg(long, value_name = "VERSION", value_parser = version_arg, conflicts_with = "channel")]
    pub version: Option<String>,

    /// Overwrite a saule the installer did not put there without asking.
    #[arg(long, short = 'y')]
    pub yes: bool,
}

/// `saule uninstall [--yes | --keep-packages]`
#[derive(Debug, Args)]
#[command(
    about = "Remove Saule from this machine",
    long_about = "\
Remove Saule from this machine: what the installer put in SAULE_HOME
(~/.saule by default), and the line it added to each shell profile (on
Windows, its entry in the user Path).

  saule uninstall                  asks before removing installed packages
  saule uninstall --yes            removes them too, without asking
  saule uninstall --keep-packages  keeps them, without asking

This runs the same steps as `curl -fsSL .../uninstall.sh | sh` (uninstall.ps1
on Windows). Only what Saule wrote is removed: anything else in SAULE_HOME
stays, and so does the folder then. Without a terminal to ask on, installed
packages stay.

Editor plugins are not removed; each editor removes its own."
)]
pub(crate) struct UninstallArgs {
    /// Remove installed packages too, without asking.
    #[arg(long, short = 'y', conflicts_with = "keep_packages")]
    pub yes: bool,

    /// Keep installed packages, without asking.
    #[arg(long)]
    pub keep_packages: bool,
}

/// Which releases `saule upgrade` follows. The installer defines both: see
/// "Which channel?" in `www/public/install.sh`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Channel {
    /// The newest release marked stable.
    Stable,
    /// The newest release of any kind.
    Latest,
}

impl Channel {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Latest => "latest",
        }
    }
}

/// A release number as the installer takes it: `26.34`, with or without a
/// leading `v`.
pub(crate) fn version_arg(raw: &str) -> Result<String, String> {
    let v = raw.trim().trim_start_matches('v');
    let mut parts = v.split('.');
    let numeric =
        |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    if numeric(parts.next()) && numeric(parts.next()) && parts.next().is_none() {
        Ok(v.to_string())
    } else {
        Err(format!(
            "`{raw}` is not a Saule release number; they look like 26.34"
        ))
    }
}

#[derive(Debug, Args)]
#[command(about = "Validate and publish a Saule package on GitHub")]
pub(crate) struct PublishArgs {
    /// Set a missing package name, then stop so you can commit the config.
    pub name: Option<String>,
    /// Push the tag without creating a GitHub Release.
    #[arg(long)]
    pub no_release: bool,
    /// Validate the package without editing files, tagging, or pushing.
    #[arg(long)]
    pub dry_run: bool,
}
