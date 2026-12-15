//! `saule test` — run a project's tests.
//!
//! A test is a `test "name" do … end` block, inside any number of
//! `describe "name" do … end` groups, or a top-level function with no
//! parameters whose name starts with `test_`. It passes unless it fails: an
//! `expect` that does not hold, a false `assert`, a `throw` nothing catches,
//! or any runtime error. A test file is any `.sau` under `tests/`, or one
//! ending `_test.sau` under the project's source directories.
//!
//! Each file is its own program and runs its top level once, so one file
//! cannot disturb another. Tests within a file share that top level, and one
//! failing does not stop the rest.

use std::path::{Path, PathBuf};
use std::process;

use miette::{NamedSource, Report};
use saule_ast::{Module, TestKind};

use crate::project;
use crate::run;

/// The `fn test_...()` tests a module declares, in source order.
fn test_names(module: &Module) -> Vec<String> {
    saule_ast::test_items(module)
        .into_iter()
        .filter(|t| t.kind == TestKind::Function)
        .map(|t| t.name)
        .collect()
}

thread_local! {
    /// `--exact`: a filter names one test or group, not part of a name.
    static EXACT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the test called `name` is one `--filter filter` asks for: its
/// name contains it, or with `--exact`, is it or is in the group it names.
fn matches_filter(name: &str, filter: &str) -> bool {
    if EXACT.with(std::cell::Cell::get) {
        name == filter
            || name
                .strip_prefix(filter)
                .is_some_and(|rest| rest.starts_with(saule_ast::TEST_NAME_SEPARATOR))
    } else {
        name.contains(filter)
    }
}

/// The 1-based line `offset` is on in `source`.
fn line_of(source: &str, offset: usize) -> usize {
    source[..offset.min(source.len())].matches('\n').count() + 1
}

/// Every test file of the project at `root`, each once and in a stable order.
fn discover(root: &Path, src_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut files = saule_project::scan_sources(&root.join("tests"));
    for dir in src_dirs {
        files.extend(saule_project::scan_sources(dir).into_iter().filter(|f| {
            f.file_stem()
                .is_some_and(|s| s.to_string_lossy().ends_with("_test"))
        }));
    }
    files.sort();
    files.dedup();
    files
}

/// How results are written: for a person, or as one JSON object a line
/// for an editor's test explorer (`--json`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Text,
    Json,
}

struct Reporter {
    format: Format,
    passed: usize,
    failed: usize,
}

/// `report` as plain text, without colour, for JSON.
fn plain(report: &Report) -> String {
    let mut out = String::new();
    let handler = miette::GraphicalReportHandler::new_themed(miette::GraphicalTheme::unicode_nocolor());
    let _ = handler.render_report(&mut out, report.as_ref());
    out
}

fn emit(event: serde_json::Value) {
    println!("{event}");
}

impl Reporter {
    /// A whole file failed (unreadable, not compiling, its top level
    /// throwing): `count` tests are counted failed.
    fn file_failed(&mut self, path: &Path, heading: &mut Option<String>, what: &str, report: Option<Report>, count: usize) {
        self.failed += count;
        match self.format {
            Format::Text => {
                if let Some(shown) = heading.take() {
                    println!("{shown}");
                }
                println!("  FAIL  {what}");
                if let Some(report) = report {
                    print_failure(report);
                }
            }
            Format::Json => {
                let _ = saule_vm::take_stack_trace();
                emit(serde_json::json!({
                    "event": "fileFailed",
                    "file": path,
                    "message": what,
                    "detail": report.as_ref().map(plain).unwrap_or_default(),
                }));
            }
        }
    }

    fn result(&mut self, path: &Path, heading: &mut Option<String>, test: &str, line: Option<usize>, outcome: Result<(), Report>) {
        match &outcome {
            Ok(()) => self.passed += 1,
            Err(_) => self.failed += 1,
        }
        match self.format {
            Format::Text => {
                if let Some(shown) = heading.take() {
                    println!("{shown}");
                }
                match outcome {
                    Ok(()) => println!("  ok    {test}"),
                    Err(report) => {
                        println!("  FAIL  {test}");
                        print_failure(report);
                    }
                }
            }
            Format::Json => {
                let message = match &outcome {
                    Ok(()) => String::new(),
                    Err(report) => {
                        let _ = saule_vm::take_stack_trace();
                        plain(report)
                    }
                };
                emit(serde_json::json!({
                    "event": "result",
                    "file": path,
                    "name": test,
                    "line": line,
                    "ok": outcome.is_ok(),
                    "message": message,
                }));
            }
        }
    }
}

fn print_failure(report: Report) {
    eprintln!("{report:?}");
    let trace = saule_vm::take_stack_trace();
    run::print_stack_trace(&trace);
}

fn run_test_file(path: &Path, filter: Option<&str>, reporter: &mut Reporter) {
    let shown = saule_project::user_path(path);
    // The file's name is printed with its first result: a file whose
    // tests were all filtered out says nothing.
    let mut heading = Some(shown.clone());
    let source = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            reporter.file_failed(path, &mut heading, &format!("could not read it: {e}"), None, 1);
            return;
        }
    };
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| shown.clone());
    let make_src = || NamedSource::new(name.clone(), source.clone());

    let compiled = run::compile_entry(&name, source.clone(), path);
    let (module, program) = match compiled {
        Ok(c) => c,
        Err(report) => {
            reporter.file_failed(path, &mut heading, "does not compile", Some(report), 1);
            return;
        }
    };

    let lines: std::collections::HashMap<String, usize> = saule_ast::test_items(&module)
        .into_iter()
        .map(|t| (t.name, line_of(&source, t.span.start)))
        .collect();
    let wanted = |name: &str| filter.is_none_or(|f| matches_filter(name, f));
    let names: Vec<String> = test_names(&module).into_iter().filter(|n| wanted(n)).collect();

    let outcome = saule_vm::run_tests(program, &names, wanted, |test, result| {
        let result = result.map_err(|e| Report::new(e).with_source_code(make_src()));
        reporter.result(path, &mut heading, test, lines.get(test).copied(), result);
    });
    if let Err(e) = outcome {
        let report = Report::new(e).with_source_code(make_src());
        reporter.file_failed(
            path,
            &mut heading,
            "the file's top level failed, so its tests could not run",
            Some(report),
            names.len().max(1),
        );
    }
}

/// `saule test --list`: every test and group the files declare, without
/// running them; with `--json`, one object a line with its file and line.
fn list_tests(files: &[PathBuf], filter: Option<&str>, format: Format) {
    for file in files {
        let Ok(source) = std::fs::read_to_string(file) else {
            continue;
        };
        let Some(module) = saule_lexer::Lexer::new(&source)
            .tokenize()
            .ok()
            .and_then(|tokens| saule_parser::parse(tokens).ok())
        else {
            continue;
        };
        let file = std::fs::canonicalize(file).unwrap_or(file.clone());
        let mut heading = Some(saule_project::user_path(&file));
        for item in saule_ast::test_items(&module) {
            if filter.is_some_and(|f| !matches_filter(&item.name, f)) {
                continue;
            }
            let line = line_of(&source, item.span.start);
            match format {
                Format::Text => {
                    if let Some(shown) = heading.take() {
                        println!("{shown}");
                    }
                    println!("  {line:>5}  {}", item.name);
                }
                Format::Json => emit(serde_json::json!({
                    "event": "test",
                    "file": file,
                    "name": item.name,
                    "line": line,
                    "group": item.kind == TestKind::Group,
                })),
            }
        }
    }
}

/// The project `path` is in: the nearest folder at or above it with a
/// `saule.config`.
fn project_of(path: &Path) -> Option<PathBuf> {
    let start = std::fs::canonicalize(path).ok()?;
    let mut at = if start.is_dir() { Some(start.as_path()) } else { start.parent() };
    while let Some(dir) = at {
        if dir.join(saule_project::CONFIG_FILE).exists() {
            return Some(dir.to_path_buf());
        }
        at = dir.parent();
    }
    None
}

/// `saule test [TARGET] [--filter TEXT] [--update-snapshots]`. Nothing is
/// the project here; a folder or file inside a project is that project's
/// tests in it, run with the project's sources and dependencies; a file
/// outside any project is that file on its own.
///
/// Libraries see that they run under test in the environment:
/// `SAULE_TEST` is `1` (Shine then opens windows with no screen),
/// `SAULE_TEST_ROOT` is the project's folder (the file's own outside a
/// project), where picture snapshots are kept under `tests/snapshots`, and
/// `SAULE_UPDATE_SNAPSHOTS` is `1` with `--update-snapshots`.
pub(crate) fn cmd_test(
    target: Option<PathBuf>,
    filter: Option<String>,
    update_snapshots: bool,
    exact: bool,
    list: bool,
    format: Format,
) {
    EXACT.with(|e| e.set(exact));
    let target = target.unwrap_or_else(|| PathBuf::from("."));
    let project = project_of(&target);
    let root = project.clone().unwrap_or_else(|| {
        let at = std::fs::canonicalize(&target).unwrap_or(target.clone());
        if at.is_dir() { at } else { at.parent().map(Path::to_path_buf).unwrap_or_default() }
    });
    // SAFETY: set once, before any test runs, while this is the only thread.
    unsafe {
        std::env::set_var("SAULE_TEST", "1");
        std::env::set_var("SAULE_TEST_ROOT", &root);
        if update_snapshots {
            std::env::set_var("SAULE_UPDATE_SNAPSHOTS", "1");
        } else {
            std::env::remove_var("SAULE_UPDATE_SNAPSHOTS");
        }
    }
    let files = match project {
        Some(root) => {
            let project = project::configure_project(&root, /* require_entry */ false);
            // Helpers kept beside the tests (`tests/support/...`) are
            // imported by the tests from there, as sources are from `src/`.
            let tests = root.join("tests");
            if tests.is_dir()
                && let Some(mut info) = saule_project::get()
            {
                let tests = std::fs::canonicalize(&tests).unwrap_or(tests);
                if !info.src_dirs.contains(&tests) {
                    info.src_dirs.push(tests);
                }
                saule_project::set(info);
            }
            let within = std::fs::canonicalize(&target).unwrap_or(target.clone());
            let all = discover(&root, &project.src_dirs);
            if target.is_file() && !all.iter().any(|f| std::fs::canonicalize(f).ok().as_ref() == Some(&within)) {
                // A file the project would not run as a test, named anyway.
                vec![target]
            } else {
                all.into_iter()
                    .filter(|f| std::fs::canonicalize(f).is_ok_and(|f| f.starts_with(&within)))
                    .collect()
            }
        }
        None => vec![target],
    };

    if list {
        list_tests(&files, filter.as_deref(), format);
        return;
    }

    let mut reporter = Reporter {
        format,
        passed: 0,
        failed: 0,
    };
    // `SAULE_PROFILE=1` (or a file), as for `saule run`: where the tests'
    // time goes, a test made to repeat what is to be measured.
    saule_vm::sampling::start_from_env();
    for file in &files {
        run_test_file(file, filter.as_deref(), &mut reporter);
    }
    saule_vm::sampling::finish();

    if format == Format::Json {
        emit(serde_json::json!({
            "event": "done",
            "passed": reporter.passed,
            "failed": reporter.failed,
        }));
        if reporter.failed > 0 {
            process::exit(1);
        }
        return;
    }
    if reporter.passed + reporter.failed == 0 {
        println!(
            "No tests found. A test is a `test \"name\" do … end` block or a top-level \
             `fn test_name()`, in a file under `tests/` or one ending `_test.sau`."
        );
        return;
    }
    println!("\n{} passed, {} failed", reporter.passed, reporter.failed);
    if reporter.failed > 0 {
        process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(source: &str) -> Vec<String> {
        let tokens = saule_lexer::Lexer::new(source).tokenize().expect("lex");
        test_names(&saule_parser::parse(tokens).expect("parse"))
    }

    #[test]
    fn a_test_is_a_top_level_function_named_test_with_no_parameters() {
        let source = "fn test_a()\nend\nfn helper()\nend\nfn test_b(x: integer)\nend\n\
                      class C\n  fn test_c()\n  end\nend\n";
        assert_eq!(names(source), vec!["test_a"]);
    }
}
