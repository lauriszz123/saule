//! Native packages end to end, through the `saule` binary a user runs.
//!
//! `saule-native-fixture` is built as a real shared library and installed
//! into a throwaway `SAULE_HOME` — one file in `native_packages/`, nothing
//! else — and Saule programs import it. So everything between a Rust
//! `#[saule_class]` and a Saule `c.bump()` is exercised as it ships: the
//! metadata compiled into the library, discovery reading it back out of the
//! file, the checker's view of it, loading, calling, objects' lifetimes, and
//! the errors a user sees when something is wrong.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crate is two levels below the workspace root")
        .to_path_buf()
}

/// Build the fixture package once per test run and return its library.
fn fixture_library() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| build_library("saule-native-fixture", "saule_fixture"))
}

/// Build the rival package — a second package with a `Util` class of its
/// own — once per test run and return its library.
fn rival_library() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| build_library("saule-native-rival", "saule_rival"))
}

/// Build the workspace crate `package` as a shared library and return the
/// path of `lib`, the library file cargo makes of it.
fn build_library(package: &str, lib: &str) -> PathBuf {
    // A target directory of its own: this runs while `cargo test` may
    // still hold the workspace's.
    let target = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("native-fixture-target");
    let status = Command::new(env!("CARGO"))
        .args(["build", "--quiet", "-p", package, "--target-dir"])
        .arg(&target)
        .current_dir(workspace_root())
        .status()
        .expect("run cargo to build a test package");
    assert!(status.success(), "building {package} failed");
    let file = format!(
        "{}{lib}{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    target.join("debug").join(file)
}

/// A fresh `SAULE_HOME` for one test, with `libraries` installed into its
/// packages directory under the given file names.
fn home(test: &str, libraries: &[(&Path, &str)]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("native-homes")
        .join(test);
    let _ = std::fs::remove_dir_all(&dir);
    let packages = dir.join("native_packages");
    std::fs::create_dir_all(&packages).expect("create the packages directory");
    for (from, name) in libraries {
        std::fs::copy(from, packages.join(name)).expect("install a library");
    }
    dir
}

/// A home with only the fixture installed, under the name cargo gave it.
fn fixture_home(test: &str) -> PathBuf {
    let lib = fixture_library();
    let name = lib.file_name().and_then(|n| n.to_str()).expect("file name");
    home(test, &[(lib, name)])
}

/// Run `saule <cmd>` on `source`, written to a script in `home`.
fn saule(home: &Path, cmd: &str, source: &str) -> Output {
    let script = home.join("main.sau");
    std::fs::write(&script, source).expect("write the script");
    Command::new(env!("CARGO_BIN_EXE_saule"))
        .arg(cmd)
        .arg(&script)
        .env("SAULE_HOME", home)
        // With `RUST_BACKTRACE` set a package's panic report is printed on
        // purpose, for its author; the tests check what a user sees.
        .env_remove("RUST_BACKTRACE")
        .output()
        .expect("run saule")
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// Error output with miette's layout taken out: it wraps a long message
/// across lines prefixed `│`, and a test cares about the words, not where
/// the terminal width broke them.
fn stderr(o: &Output) -> String {
    let raw = String::from_utf8_lossy(&o.stderr);
    let mut out = String::new();
    for line in raw.lines() {
        let line = line.trim_start();
        let line = line
            .strip_prefix('│')
            .or_else(|| line.strip_prefix('×'))
            .unwrap_or(line)
            .trim();
        if line.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(line);
    }
    out
}

/// Run a program that must succeed, and return what it printed.
fn run_ok(home: &Path, source: &str) -> String {
    let out = saule(home, "run", source);
    assert!(
        out.status.success(),
        "the program should run.\nstdout:\n{}\nstderr:\n{}",
        stdout(&out),
        stderr(&out)
    );
    stdout(&out)
}

/// Run a program that must fail, and return its error output.
fn run_err(home: &Path, source: &str) -> String {
    let out = saule(home, "run", source);
    assert!(
        !out.status.success(),
        "the program should fail.\nstdout:\n{}",
        stdout(&out)
    );
    stderr(&out)
}

// ─── Objects ────────────────────────────────────────────────────────────────

#[test]
fn a_native_class_has_a_constructor_methods_and_properties() {
    let home = fixture_home("class_surface");
    let out = run_ok(
        &home,
        r#"from "fixture" import *
local c: Counter = Counter(10)
println(c.value)
println(c.bump())
c.step = 5
println(c.step, c.bump())
println(c.doubled())
println(typeof(c), c)
"#,
    );
    assert_eq!(out, "10\n11\n5\t16\n32\nCounter\t<instance of Counter>\n");
}

#[test]
fn objects_pass_in_by_reference_and_come_back_as_objects() {
    let home = fixture_home("objects_in_and_out");
    let out = run_ok(
        &home,
        r#"from "fixture" import *
local a = Counter(3)
local b: Counter = a.fork()
println(a.absorb(b), b.value)
local p: Counter = Counter.parse("42")
println(p.value)
println(Util.total({a, b, p}))
println(Util.valueOrZero(nil), Util.valueOrZero(a))
println(Util.apply(a, (k) => k.value * 10))
"#,
    );
    assert_eq!(out, "6\t3\n42\n51\n0\t6\n60\n");
}

/// The package's destructor runs when — and only when — the last Saule value
/// holding the object goes away.
#[test]
fn an_object_is_dropped_with_its_last_reference() {
    let home = fixture_home("object_lifetime");
    let out = run_ok(
        &home,
        r#"from "fixture" import *
println(Counter.live())
local a: Counter? = Counter(1)
local b: Counter? = a
println(Counter.live())
a = nil
println(Counter.live())
b = nil
println(Counter.live())
"#,
    );
    assert_eq!(out, "0\n1\n1\n0\n");
}

/// An object the package keeps and hands out is the same object each time.
#[test]
fn a_shared_object_keeps_its_identity() {
    let home = fixture_home("shared_identity");
    let out = run_ok(
        &home,
        r#"from "fixture" import *
local a = Util.shared()
local b = Util.shared()
println(a == b, a == Counter(100))
a.bump()
println(b.value)
"#,
    );
    assert_eq!(out, "true\tfalse\n101\n");
}

#[test]
fn a_reentrant_call_cannot_alias_a_mutable_borrow() {
    let home = fixture_home("reentrancy");
    let err = run_err(
        &home,
        r#"from "fixture" import *
local c = Counter(1)
println(c.whileBumping(fn()
  c.bump()
end))
"#,
    );
    assert!(
        err.contains("this Counter is in use by a call that has not returned yet"),
        "{err}"
    );
    assert!(
        !err.contains("type error: type error"),
        "doubled prefix: {err}"
    );
}

#[test]
fn a_read_only_property_cannot_be_assigned() {
    let home = fixture_home("read_only");
    let err = run_err(
        &home,
        "from \"fixture\" import *\nlocal c = Counter(1)\nc.value = 3\n",
    );
    assert!(err.contains("`Counter.value` is read-only"), "{err}");
}

// ─── Enums, collections, multiple returns ───────────────────────────────────

#[test]
fn named_arguments_bind_to_a_natives_parameters() {
    // The compiler took parameter names only from Saule declarations, so a
    // named argument to a native — `Window.create(800, 600, title: "…")` —
    // was refused as "a named argument to a callee the compiler cannot
    // identify", although `saule check` accepted it. The names come from the
    // package's manifest.
    //
    // `mode:` before `x:` is the case that proves the reorder ran: a compiler
    // that dropped the names and kept the written order would pass
    // `Rounding.Down` as `x` and fail.
    let home = fixture_home("named_args");
    let out = run_ok(
        &home,
        r#"from "fixture" import *
println(Util.round(2.1, mode: Rounding.Up))
println(Util.round(mode: Rounding.Down, x: 2.9))
println(Util.preferred(nearest: true) == Rounding.Nearest)
"#,
    );
    assert_eq!(out, "3\n2\ntrue\n");
}

#[test]
fn named_arguments_bind_on_a_native_objects_methods() {
    let home = fixture_home("named_args_method");
    let out = run_ok(
        &home,
        r#"from "fixture" import *
local a = Counter(40)
println(a.absorb(other: Counter(2)))
"#,
    );
    assert_eq!(out, "42\n");
}

#[test]
fn a_misnamed_argument_to_a_native_is_reported() {
    let home = fixture_home("named_args_unknown");
    let err = run_err(
        &home,
        "from \"fixture\" import *\nprintln(Util.round(2.5, rounding: Rounding.Up))\n",
    );
    assert!(
        err.contains("`Util.round` has no parameter named `rounding`"),
        "got: {err}"
    );
}

#[test]
fn a_native_parameter_given_twice_is_reported() {
    let home = fixture_home("named_args_twice");
    let err = run_err(
        &home,
        "from \"fixture\" import *\nprintln(Util.round(2.5, Rounding.Up, x: 1.0))\n",
    );
    assert!(
        err.contains("`Util.round` got the parameter `x` twice"),
        "got: {err}"
    );
}

#[test]
fn a_named_argument_to_a_positional_only_native_is_reported() {
    // Stdlib natives carry no parameter names. The checker used to skip a
    // named argument to one without a word, and the compiler then refused it
    // with an error that blamed the callee.
    let home = fixture_home("named_args_stdlib");
    let err = run_err(&home, "println(String.len(s: \"abc\"))\n");
    assert!(
        err.contains("`String.len` takes its arguments by position"),
        "got: {err}"
    );
}

#[test]
fn enums_cross_the_boundary_as_themselves() {
    let home = fixture_home("enums");
    let out = run_ok(
        &home,
        r#"from "fixture" import *
println(Util.round(2.1, Rounding.Up), Util.round(2.9, Rounding.Down))
local m: Rounding? = Util.preferred(true)
println(m == Rounding.Nearest, Util.preferred(false) == nil)
local ms = Util.modes()
println(ms[1] == Rounding.Down, ms[3] == Rounding.Nearest)
"#,
    );
    assert_eq!(out, "3\t2\ntrue\ttrue\ntrue\ttrue\n");
}

#[test]
fn a_packages_enum_can_be_matched() {
    // The compiler found a pattern's variant tag in the module's own enums
    // and in the prelude, but not in a package's: `match` on one refused to
    // compile ("a variant of an unknown enum") while `==` worked. Two arms
    // and four, because three or more take the switch path.
    let home = fixture_home("enum_match");
    let out = run_ok(
        &home,
        r#"from "fixture" import *
fn name(m: Rounding) -> string
  return match m
    case Rounding.Down then "down"
    case Rounding.Up then "up"
    case Rounding.Nearest then "nearest"
    case _ then "?"
  end
end
for m in Util.modes() do
  print(name(m) .. " ")
end
match Util.preferred(true)!
  case Rounding.Nearest then println("| nearest")
  case _ then println("| other")
end
"#,
    );
    assert_eq!(out, "down up nearest | nearest\n");
}

#[test]
fn a_package_interface_takes_every_class_that_implements_it() {
    // `Util.count` takes a `Countable`, which `Counter` and `Money` declare
    // with `implements(Countable)`. Either fits, the interface can be named
    // in an annotation (imported or not), and anything else is refused
    // before the program runs.
    let home = fixture_home("package_interface");
    let out = run_ok(
        &home,
        r#"from "fixture" import Util, Counter, Money
local c: Countable = Counter(7)
println(Util.count(c), Util.count(Money(250)))
"#,
    );
    assert_eq!(out, "7\t250\n");

    let out = run_ok(
        &home,
        "from \"fixture\" import Countable, Counter\nlocal c: Countable = Counter(3)\nprintln(c != nil)\n",
    );
    assert_eq!(out, "true\n");

    let err = run_err(
        &home,
        "from \"fixture\" import Util\nprintln(Util.count(5))\n",
    );
    assert!(err.contains("Countable"), "got: {err}");
}

#[test]
fn a_returned_objects_class_needs_no_import() {
    // `Util.shared()` returns a `Counter`, which this program never names.
    // The checker only knew the members of classes imported by name, so
    // `c.value` had no type and assigning it to an `integer` was refused.
    // Not importing the name still keeps it unbound: using `Counter` as a
    // value is an error.
    let home = fixture_home("unimported_class");
    let out = run_ok(
        &home,
        r#"from "fixture" import Util
local n: integer = 0
local c = Util.shared()
n = c.value
println(n)
"#,
    );
    assert_eq!(out, "100\n");

    let err = run_err(
        &home,
        "from \"fixture\" import Util\nprintln(Counter(1).value)\n",
    );
    assert!(err.contains("undefined name `Counter`"), "got: {err}");
}

#[test]
fn collections_are_copied_and_tuples_spread() {
    let home = fixture_home("collections");
    let out = run_ok(
        &home,
        r#"from "fixture" import *
println(Util.sum({1, 2, 3, 4}))
local t = Util.tally({"a", "b", "a"})
println(t["a"], t["b"])
local q, r = Util.divmod(17, 5)
println(q, r)
println(Util.greet("ada"), Util.greet("bob", "!"))
"#,
    );
    assert_eq!(out, "10\n2\t1\n3\t2\nhello, ada.\thello, bob!\n");
}

// ─── Errors from the package ────────────────────────────────────────────────

#[test]
fn a_rust_error_is_a_saule_runtime_error() {
    let home = fixture_home("result_err");
    let err = run_err(&home, "from \"fixture\" import *\nUtil.divmod(1, 0)\n");
    assert!(err.contains("division by zero"), "{err}");
}

/// A panic in package code is reported at the call, with where it happened,
/// and neither aborts the interpreter nor spills Rust's own panic report.
#[test]
fn a_panic_is_a_saule_runtime_error() {
    let home = fixture_home("panic");
    let err = run_err(&home, "from \"fixture\" import *\nprintln(Util.boom())\n");
    assert!(err.contains("Util.boom panicked at"), "{err}");
    assert!(err.contains("kaboom"), "{err}");
    assert!(
        !err.contains("thread '"),
        "Rust's panic report leaked: {err}"
    );
}

#[test]
fn an_integer_that_does_not_fit_is_refused() {
    let home = fixture_home("narrow");
    let err = run_err(
        &home,
        "from \"fixture\" import *\nprintln(Util.narrow(5000000000))\n",
    );
    assert!(
        err.contains("argument `x` is 5000000000, which does not fit a i32"),
        "{err}"
    );
}

// ─── The checker's view ─────────────────────────────────────────────────────

/// `saule check` knows a native class as well as a Saule one, from the
/// metadata alone.
#[test]
fn the_checker_types_native_classes_and_enums() {
    let home = fixture_home("checker");
    let cases = [
        (
            "local c = Counter(1)\nc.bump(\"x\")",
            "`Counter.bump` expects 0 argument(s), got 1",
        ),
        (
            "local c = Counter(1)\nc.nope()",
            "no member `nope` on `Counter`",
        ),
        ("println(Counter.bump())", "no member `bump` on `Counter`"),
        (
            "local c = Counter(\"ten\")",
            "argument 1 of `Counter.init` expects `integer`, got `string`",
        ),
        (
            "local r: Rounding = Util.round(1.5, Rounding.Up)",
            "cannot assign value of type `integer` to variable of type `Rounding`",
        ),
        (
            "local n: integer = Util.round(1.5, \"Up\")",
            "argument 2 of `Util.round` expects `Rounding`, got `string`",
        ),
        (
            "local c = Counter(1)\nlocal s: string = c.value",
            "cannot assign value of type `integer` to variable of type `string`",
        ),
        (
            "local m = Rounding.Sideways",
            "enum `Rounding` has no variant `Sideways`",
        ),
    ];
    for (snippet, expected) in cases {
        let out = saule(
            &home,
            "check",
            &format!("from \"fixture\" import *\n{snippet}\n"),
        );
        let err = stderr(&out);
        assert!(!out.status.success(), "`{snippet}` should not check");
        assert!(
            err.contains(expected),
            "`{snippet}`: expected `{expected}` in:\n{err}"
        );
    }

    // And the well-typed program checks clean.
    let out = saule(
        &home,
        "check",
        "from \"fixture\" import *\nlocal c: Counter = Counter(1)\nlocal n: integer = c.bump()\n",
    );
    assert!(out.status.success(), "{}", stderr(&out));
}

// ─── Import errors ──────────────────────────────────────────────────────────

/// A missing module is reported at its `import`, not as the unknown types it
/// leaves behind further down.
#[test]
fn a_missing_module_is_reported_at_the_import() {
    let home = home("missing", &[]);
    for cmd in ["run", "check"] {
        let out = saule(
            &home,
            cmd,
            "from \"nosuchthing\" import Timer\nlocal t: float = Timer.getTime()\n",
        );
        let err = stderr(&out);
        assert!(
            err.contains("could not find module `nosuchthing`"),
            "{cmd}: {err}"
        );
        assert!(
            err.contains("from \"nosuchthing\" import Timer"),
            "{cmd}: not at the import: {err}"
        );
        assert!(
            !err.contains("type unknown"),
            "{cmd}: the knock-on error won: {err}"
        );
    }
}

/// A file in the packages directory that is not a library at all is
/// reported by the import that names it, with the reason.
#[test]
fn a_library_that_is_not_a_package_says_so() {
    let home = home("not_a_package", &[]);
    let fake = home
        .join("native_packages")
        .join(format!("notsaule{}", std::env::consts::DLL_SUFFIX));
    std::fs::write(&fake, b"not a shared library").expect("write the fake library");
    let out = saule(&home, "check", "from \"notsaule\" import X\n");
    let err = stderr(&out);
    assert!(err.contains("`notsaule` cannot be imported"), "{err}");
    assert!(err.contains("is not a shared library"), "{err}");
}

/// A package whose metadata declares another ABI is refused before anything
/// loads it, naming both versions.
#[test]
fn a_package_for_another_abi_is_refused_before_loading() {
    let ours = saule_native_abi::ABI_VERSION;
    let theirs = ours + 7;
    let mut bytes = std::fs::read(fixture_library()).expect("read the fixture");
    let from = format!("abi_version = {ours}\n");
    let to = format!("abi_version = {theirs}\n");
    assert_eq!(from.len(), to.len(), "the patch must not move any bytes");
    let at = bytes
        .windows(from.len())
        .position(|w| w == from.as_bytes())
        .expect("the package record declares its ABI");
    bytes[at..at + to.len()].copy_from_slice(to.as_bytes());

    let home = home("other_abi", &[]);
    let file = fixture_library().file_name().expect("file name");
    std::fs::write(home.join("native_packages").join(file), bytes).expect("install");

    let out = saule(
        &home,
        "run",
        "from \"fixture\" import *\nprintln(Counter.live())\n",
    );
    let err = stderr(&out);
    assert!(!out.status.success());
    assert!(
        err.contains(&format!("native ABI version {theirs}")),
        "{err}"
    );
    assert!(err.contains(&format!("speaks version {ours}")), "{err}");
}

#[test]
fn a_package_installed_the_old_way_explains_the_new_layout() {
    let home = home("legacy", &[]);
    let manifests = home.join("native_manifests");
    std::fs::create_dir_all(&manifests).expect("create the old manifest directory");
    std::fs::write(
        manifests.join("engine.toml"),
        "[package]\nname = \"engine\"\nversion = \"0.1.0\"\n",
    )
    .expect("write an old manifest");
    let out = saule(&home, "check", "from \"engine\" import Timer\n");
    let err = stderr(&out);
    assert!(err.contains("installed the old way"), "{err}");
}

#[test]
fn two_libraries_claiming_one_package_are_both_refused() {
    let lib = fixture_library();
    let home = home(
        "duplicate",
        &[
            (lib, &format!("a{}", std::env::consts::DLL_SUFFIX)),
            (lib, &format!("b{}", std::env::consts::DLL_SUFFIX)),
        ],
    );
    let out = saule(&home, "check", "from \"fixture\" import *\n");
    let err = stderr(&out);
    assert!(err.contains("is installed more than once"), "{err}");
}

// ─── Two packages, one class name ──────────────────────────────────────────

/// A home with both the fixture and the rival installed: two packages that
/// each export a class called `Util`.
fn rivals_home(test: &str) -> PathBuf {
    let fixture = fixture_library();
    let rival = rival_library();
    let name = |p: &Path| {
        p.file_name()
            .and_then(|n| n.to_str())
            .expect("file name")
            .to_string()
    };
    home(test, &[(fixture, &name(fixture)), (rival, &name(rival))])
}

/// How many times each check below runs. Static signatures used to share
/// one table keyed by class name, filled from the installed packages in
/// hash order, so which `Util.greet` a program was checked against changed
/// from one run to the next: once is not enough to see it.
const RUNS: usize = 8;

/// A program is checked against the `Util` of the package it imported,
/// whichever other package also has one.
#[test]
fn a_class_is_checked_against_the_package_it_was_imported_from() {
    let home = rivals_home("rivals-checked");
    for _ in 0..RUNS {
        // Each package's own call is clean...
        for (package, call) in [
            ("fixture", "Util.greet(\"ada\")"),
            ("rival", "Util.greet()"),
        ] {
            let out = saule(
                &home,
                "check",
                &format!("from \"{package}\" import *\n{call}\n"),
            );
            assert!(
                out.status.success(),
                "`{call}` is right for `{package}`: {}",
                stderr(&out)
            );
        }

        // ...and the other's is not. The fixture's `greet` needs a name;
        // the rival's takes nothing.
        let fixture = saule(&home, "check", "from \"fixture\" import *\nUtil.greet()\n");
        let err = stderr(&fixture);
        assert!(
            err.contains("`Util.greet` expects 1 argument(s), got 0"),
            "the fixture's `Util.greet` takes a name: {err}"
        );

        let rival = saule(
            &home,
            "check",
            "from \"rival\" import *\nUtil.greet(\"ada\")\n",
        );
        let err = stderr(&rival);
        assert!(
            err.contains("`Util.greet` expects 0 argument(s), got 1"),
            "the rival's `Util.greet` takes nothing: {err}"
        );
    }
}

/// And it runs against that package too, every time.
#[test]
fn a_class_runs_against_the_package_it_was_imported_from() {
    let home = rivals_home("rivals-run");
    for _ in 0..RUNS {
        let out = run_ok(
            &home,
            "from \"fixture\" import *\nprintln(Util.greet(\"ada\"))\n",
        );
        assert_eq!(out, "hello, ada.\n");
        let out = run_ok(&home, "from \"rival\" import *\nprintln(Util.greet())\n");
        assert_eq!(out, "hello from rival\n");
    }
}

/// A package imported under another name keeps its signatures.
#[test]
fn an_aliased_native_class_keeps_its_signatures() {
    let home = rivals_home("rivals-alias");
    let out = saule(
        &home,
        "check",
        "from \"rival\" import Util as Rival\nRival.greet(\"ada\")\n",
    );
    let err = stderr(&out);
    assert!(
        err.contains("`Rival.greet` expects 0 argument(s), got 1"),
        "{err}"
    );
}

/// An installed package's class says nothing about a program's own class
/// that happens to share its name — even in a program that imports
/// something else from that package.
#[test]
fn a_programs_own_class_is_not_mistaken_for_an_installed_one() {
    let home = rivals_home("rivals-own-class");
    let out = run_ok(
        &home,
        "from \"fixture\" import Counter\n\nclass Util\n    fn init()\n    end\n\n    static fn greet(a: integer, b: integer) -> integer\n        return a + b\n    end\nend\n\nprintln(Util.greet(2, 3))\n",
    );
    assert_eq!(out, "5\n");
}

// ─── operator overloading on a native class ────────────────────────────────

/// Arithmetic contracts dispatch to the package's methods.
///
/// The whole path is exercised: the macro writes `implements` into the
/// metadata, discovery reads it back out of the file, the checker registers
/// the contracts so `a + b` type-checks, and the runtime finds `add` on the
/// foreign class and calls it.
#[test]
fn a_native_class_can_overload_arithmetic() {
    let home = fixture_home("ops-arith");
    let out = run_ok(
        &home,
        "from \"fixture\" import *\n\
         local a: Money = Money(250)\n\
         local b: Money = Money(125)\n\
         println((a + b).cents)\n\
         println((a - b).cents)\n\
         println((-a).cents)\n",
    );
    assert_eq!(out, "375\n125\n-250\n");
}

/// Chained operators, because each step has to hand a fresh foreign object
/// to the next one rather than unwrapping to a number somewhere in between.
#[test]
fn native_overloads_chain() {
    let home = fixture_home("ops-chain");
    let out = run_ok(
        &home,
        "from \"fixture\" import *\n\
         local a: Money = Money(100)\n\
         local b: Money = Money(5)\n\
         println((a + b + b - a).cents)\n",
    );
    assert_eq!(out, "10\n");
}

/// `OpEq` and `OpCompare` reach the class too. They take different paths
/// through the runtime's dispatch than arithmetic does, so a test covering
/// only `+` would not catch one of them being missed.
#[test]
fn a_native_class_can_overload_equality_and_ordering() {
    let home = fixture_home("ops-cmp");
    let out = run_ok(
        &home,
        "from \"fixture\" import *\n\
         local a: Money = Money(250)\n\
         local b: Money = Money(125)\n\
         local c: Money = Money(250)\n\
         println(a == c)\n\
         println(a == b)\n\
         println(a != b)\n\
         println(b < a)\n\
         println(a <= c)\n\
         println(b >= a)\n",
    );
    assert_eq!(out, "true\nfalse\ntrue\ntrue\ntrue\nfalse\n");
}

/// `OpLen` and `OpToString`: `#a` and the rendering `print` and `..` use.
#[test]
fn a_native_class_can_overload_length_and_tostring() {
    let home = fixture_home("ops-len");
    let out = run_ok(
        &home,
        "from \"fixture\" import *\n\
         local a: Money = Money(1234)\n\
         println(#a)\n\
         println(tostring(a))\n\
         println(\"cost: \" .. a)\n",
    );
    assert_eq!(out, "12\n12.34\ncost: 12.34\n");
}

/// A contract the class does not declare stays an error, so the feature
/// cannot be used by accident: `Counter` has no `implements`, and adding two
/// of them must still be refused rather than silently finding a method.
#[test]
fn a_native_class_without_the_contract_still_refuses_the_operator() {
    let home = fixture_home("ops-undeclared");
    let out = saule(
        &home,
        "check",
        "from \"fixture\" import *\n\
         local a: Counter = Counter(1)\n\
         local b: Counter = Counter(2)\n\
         println(a + b)\n",
    );
    assert!(
        !out.status.success(),
        "adding two Counters must not type-check"
    );
    let err = stderr(&out);
    assert!(err.contains("OpAdd"), "{err}");
}

/// `if a == b then` compiles to a jump opcode rather than to `EQV`, so it is
/// a separate path through the engine and has to reach the overload too.
/// Without this, a comparison answered one way in an expression and the other
/// way in a condition.
#[test]
fn a_native_overload_is_used_by_an_equality_branch_too() {
    let home = fixture_home("ops-branch");
    let out = run_ok(
        &home,
        "from \"fixture\" import *\n\
         local a: Money = Money(250)\n\
         local c: Money = Money(250)\n\
         if a == c then\n\
         println(\"equal\")\n\
         else\n\
         println(\"not equal\")\n\
         end\n\
         if a != c then\n\
         println(\"differs\")\n\
         else\n\
         println(\"same\")\n\
         end\n",
    );
    assert_eq!(out, "equal\nsame\n");
}

/// `OpIndex` / `OpNewIndex` on a native class: `a[k]` and `a[k] = v`.
///
/// Indexing is resolved by the compiler, not the runtime. A native class has
/// no vtable in the chunk, so `index_to` and `assign` dispatch it by name
/// with `CALLMX` — the same path an ordinary method call on a native receiver
/// takes. Before that, the compiler fell through to `GETIDX`, the *table*
/// read, and the program died with "expected `table` but the register held
/// `instance`" after type-checking cleanly.
#[test]
fn a_native_class_can_overload_indexing() {
    let home = fixture_home("ops-index");
    let out = run_ok(
        &home,
        "from \"fixture\" import *\n\
         local m: Money = Money(1234)\n\
         println(m[1])\n\
         println(m[2])\n\
         m[1] = 7\n\
         println(m.cents)\n\
         m[2] = 5\n\
         println(m.cents)\n",
    );
    assert_eq!(out, "12\n34\n734\n705\n");
}

/// An index the package rejects surfaces as its own error, at the use site.
#[test]
fn a_native_index_error_is_reported_where_it_happened() {
    let home = fixture_home("ops-index-err");
    let out = saule(
        &home,
        "run",
        "from \"fixture\" import *\n\
         local m: Money = Money(100)\n\
         println(m[9])\n",
    );
    assert!(!out.status.success(), "index 9 must fail");
    let err = stderr(&out);
    assert!(err.contains("has no part 9"), "{err}");
}

/// A table index must still compile to the table opcode, not to a by-name
/// call: `ty_name` answers only for a `Type::Named` and a table is not one,
/// which is what keeps the two apart.
#[test]
fn table_indexing_is_untouched_by_the_native_path() {
    let home = fixture_home("ops-index-table");
    let out = run_ok(
        &home,
        "from \"fixture\" import *\n\
         local t: table<integer> = {10, 20, 30}\n\
         println(t[2])\n\
         t[2] = 99\n\
         println(t[2])\n",
    );
    assert_eq!(out, "20\n99\n");
}

/// `#[saule(chain)]`: a mutating method hands the receiver back, so calls
/// chain on the *same* object.
///
/// A method only ever has `&self` / `&mut self`, so it cannot produce a Saule
/// handle to itself. The shim can — the receiver arrives as argument 0 — and
/// returning it is the same object rather than a copy. A copy would take the
/// mutation and leave the original behind, which is the bug this exists to
/// make impossible.
#[test]
fn a_chaining_method_returns_the_same_object() {
    let home = fixture_home("ops-chain-attr");
    let out = run_ok(
        &home,
        "from \"fixture\" import *\n\
         local m: Money = Money(100)\n\
         m.plus(10).plus(5)\n\
         println(m.cents)\n",
    );
    // 115, not 110: the second `plus` must have landed on the same object.
    assert_eq!(out, "115\n");
}

/// The chained value is the receiver itself, not a copy — mutating what comes
/// back must be visible through the original name.
#[test]
fn the_chained_value_is_the_receiver_itself() {
    let home = fixture_home("ops-chain-identity");
    let out = run_ok(
        &home,
        "from \"fixture\" import *\n\
         local a: Money = Money(100)\n\
         local b: Money = a.plus(1)\n\
         b.plus(1)\n\
         println(a.cents)\n\
         println(a == b)\n",
    );
    assert_eq!(out, "102\ntrue\n");
}

/// A failing chained method reports its error instead of quietly returning
/// the receiver.
#[test]
fn a_failing_chained_method_still_errors() {
    let home = fixture_home("ops-chain-err");
    let out = saule(
        &home,
        "run",
        "from \"fixture\" import *\n\
         local m: Money = Money(100)\n\
         m.plusChecked(-5)\n",
    );
    assert!(!out.status.success(), "a negative amount must fail");
    let err = stderr(&out);
    assert!(err.contains("wants a positive amount"), "{err}");
}

/// The checker sees the method returning the class, so a chain type-checks.
#[test]
fn the_checker_sees_a_chaining_method_return_the_class() {
    let home = fixture_home("ops-chain-typed");
    let out = saule(
        &home,
        "check",
        "from \"fixture\" import *\n\
         local m: Money = Money(1)\n\
         local n: Money = m.plus(1).plus(2)\n\
         println(n.cents)\n",
    );
    assert!(
        out.status.success(),
        "a chain must type-check: {}",
        stderr(&out)
    );
}

/// `Assignable<T>` on a native class: a bare `T` fills a slot declared as the
/// class, through the class's static `of`.
///
/// The conversion is emitted by the compiler, and for a native class it
/// cannot use the compiled path: there is no layout to read the `assignable`
/// flag from, no static slot for `CALLSTAT`, and no class index for the `ISA`
/// guard. It folds the class to a constant and calls `of` by name instead.
#[test]
fn a_native_class_can_be_assignable_from_a_bare_value() {
    let home = fixture_home("ops-assignable");
    let out = run_ok(
        &home,
        "from \"fixture\" import *\n\
         local m: Money = 250\n\
         println(m.cents)\n\
         println(tostring(m))\n",
    );
    assert_eq!(out, "250\n2.50\n");
}

/// The conversion must leave an object that is **already** the class alone.
///
/// Without an `ISA` guard — which a native class cannot have — `of` is called
/// for every non-nil value, so the package has to return the same object when
/// handed one. If it built a new one instead, this assignment would deep-copy
/// where the language promises an alias, and `b` would stop tracking `a`.
#[test]
fn assigning_an_existing_native_object_aliases_rather_than_copies() {
    let home = fixture_home("ops-assignable-alias");
    let out = run_ok(
        &home,
        "from \"fixture\" import *\n\
         local a: Money = Money(100)\n\
         local b: Money = a\n\
         b.plus(5)\n\
         println(a.cents)\n\
         println(a == b)\n",
    );
    // 105 and true: one object, two names.
    assert_eq!(out, "105\ntrue\n");
}

/// `nil` fills a nullable slot on its own terms rather than going through
/// `of`, exactly as it does for a Saule class.
#[test]
fn nil_is_not_converted_by_assignable() {
    let home = fixture_home("ops-assignable-nil");
    let out = run_ok(
        &home,
        "from \"fixture\" import *\n\
         local m: Money? = nil\n\
         println(m == nil)\n",
    );
    assert_eq!(out, "true\n");
}

#[test]
fn bytes_cross_the_abi_in_both_directions() {
    let home = fixture_home("bytes_round_trip");
    let out = run_ok(
        &home,
        r#"from "fixture" import *
local b: bytes = Bytes.of(0x89, 0x50, 0x4e, 0x47)
-- Out to the package and back, contents intact.
local back: bytes = Util.echoBytes(b)
println(Bytes.toHex(back), back == b)
-- Read package-side without copying out.
println(Util.bytesLen(b))
-- Produced package-side: bytes that are not valid UTF-8, which is the
-- case a `string` could not have carried.
local raw: bytes = Util.invalidUtf8()
println(Bytes.toHex(raw), #raw, Bytes.toString(raw) ?? "not text")
-- And reaching the package inside a table, through the host's out slot.
println(Util.totalBytes({b, raw, Bytes.empty()}))
"#,
    );
    assert_eq!(out, "89504e47\ttrue\n4\n0080c328ff\t5\tnot text\n9\n");
}

#[test]
fn a_bytes_parameter_refuses_a_string() {
    let home = fixture_home("bytes_not_string");
    // The two are different Saule types, so this never reaches the ABI —
    // the checker stops it, which is the guarantee `bytes` is for.
    let err = run_err(
        &home,
        r#"from "fixture" import *
println(Util.bytesLen("not a buffer"))
"#,
    );
    assert!(
        err.contains("bytes"),
        "the error should mention the expected type, got: {err}"
    );
}

// ─── Names a program declares itself ───────────────────────────────────────

#[test]
fn a_programs_own_enum_is_not_mistaken_for_a_packages_static_class() {
    // The package's `Util` is only a static class, and this program does not
    // import it. Its static members still sit in the checker's process-wide
    // table, which used to answer for `Util.Ping` before the program's own
    // enum was consulted — and report `Ping` missing from the package's class.
    let home = fixture_home("own_enum_shadows_static_class");
    let out = run_ok(
        &home,
        r#"from "fixture" import Counter
enum Util
    Ping,
    Pong
end
local u: Util = Util.Pong
println(u == Util.Pong, Counter(2).value)
"#,
    );
    assert_eq!(out, "true\t2\n");
}

#[test]
fn a_static_class_is_still_checked_when_it_is_imported() {
    // The other half: with no declaration of its own in the way, a typo on
    // the package's static class is still caught before anything runs.
    let home = fixture_home("static_class_typo");
    let err = run_err(
        &home,
        r#"from "fixture" import Util
println(Util.nosuchthing())
"#,
    );
    assert!(err.contains("no member `nosuchthing` on `Util`"), "{err}");
}

// ─── Two imports binding one name ──────────────────────────────────────────

/// The first import of a name wins, for the checker and the compiler alike.
///
/// The checker's seed has always kept the first binding (`entry().or_insert`),
/// but the compiler's import table took the last. A module exporting a class
/// with the same name as a package's, imported second, then won in codegen
/// only: `c.bump()` checked against the package's `Counter` and compiled
/// against the module's layout, which has no `bump` — "cannot compile a
/// method the class does not declare". This is `from shine import Image`
/// followed by `from uikit import *`, which exports a view called `Image`.
#[test]
fn the_first_import_of_a_name_wins_in_the_compiler_too() {
    let home = fixture_home("first_import_wins");
    std::fs::write(
        home.join("shadow.sau"),
        "export class Counter\n    fn other() -> integer\n        return 7\n    end\nend\n",
    )
    .expect("write the shadowing module");
    let out = run_ok(
        &home,
        r#"from "fixture" import Counter
from shadow import *
local c: Counter = Counter(1)
println(c.bump())
"#,
    );
    assert_eq!(out, "2\n");
}

/// The other order, with the package's class asked for by name: a named
/// import wins over a wildcard whichever is written first, so the package's
/// `Counter` is the one both stages see (#178).
#[test]
fn a_named_package_import_wins_over_an_earlier_wildcard() {
    let home = fixture_home("named_import_wins_over_wildcard");
    std::fs::write(
        home.join("shadow.sau"),
        "export class Counter\n    fn other() -> integer\n        return 7\n    end\nend\n",
    )
    .expect("write the shadowing module");
    let out = run_ok(
        &home,
        r#"from shadow import *
from "fixture" import Counter
local c: Counter = Counter(1)
println(c.bump())
"#,
    );
    assert_eq!(out, "2\n");
}

/// A whole package imported first, then a module's own class of the same
/// name asked for by name: the module's wins, in the checker and the
/// compiler. This is saule-wm's `import shine` followed by
/// `from wm import Node`, once Shine had a `Node` of its own (#178).
#[test]
fn a_named_import_wins_over_a_package_imported_whole() {
    let home = fixture_home("named_import_wins_over_namespace");
    std::fs::write(
        home.join("shadow.sau"),
        "export class Counter\n    fn other() -> integer\n        return 7\n    end\nend\n",
    )
    .expect("write the shadowing module");
    let out = run_ok(
        &home,
        r#"import "fixture"
from shadow import Counter
local c: Counter = Counter()
println(c.other())
"#,
    );
    assert_eq!(out, "7\n");
}

/// Two wildcards binding one name: still the first, as before (#178 changes
/// only how a named import ranks).
#[test]
fn of_two_wildcards_the_first_still_wins() {
    let home = fixture_home("first_of_two_wildcards");
    std::fs::write(
        home.join("shadow.sau"),
        "export class Counter\n    fn other() -> integer\n        return 7\n    end\nend\n",
    )
    .expect("write the shadowing module");
    let out = run_ok(
        &home,
        r#"from shadow import *
from "fixture" import *
local c: Counter = Counter()
println(c.other())
"#,
    );
    assert_eq!(out, "7\n");
}
