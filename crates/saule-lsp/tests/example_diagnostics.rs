//! The editor path, end to end, over the `examples/` projects.
//!
//! `saule run` type-checks a whole module graph; the language server checks
//! one open file with its imports *seeded* into the registries
//! (`collect_import_seed` → `analyze_with_seed` → `typeck::check`). Those are
//! different code paths, so a call that the CLI accepts can still light up red
//! in the editor — which is exactly what happened to `Ui.panel(title: "…") do
//! … end` when a trailing block bound to the wrong parameter slot.
//!
//! These tests run the server's sequence against real example sources, so the
//! editor experience is gated the same way `run_tests.sh` gates the CLI.

use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crate is two levels below the workspace root")
        .to_path_buf()
}

/// Every diagnostic the language server would publish for `path`, rendered as
/// strings. Mirrors `Backend::analyse` minus the LSP plumbing.
fn diagnostics(path: &Path) -> Vec<String> {
    saule_runtime::init();

    let src = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path:?}: {e}"));
    let tokens = saule_lexer::Lexer::new(&src)
        .tokenize()
        .unwrap_or_else(|e| panic!("lex {path:?}: {e:?}"));
    let module = saule_parser::parse(tokens).unwrap_or_else(|e| panic!("parse {path:?}: {e:?}"));

    let dir = path.parent().expect("file has a parent directory");
    // The file's project, as `Backend::install_project_for` sets it: its
    // `saule.config` names the source folders and the dependencies an
    // import resolves against.
    match saule_project::find_root(dir).and_then(|root| saule_project::load(&root)) {
        Some(info) => saule_project::set(info),
        None => saule_project::clear(),
    }
    let seed = saule_runtime::module::collect_import_seed(&module, dir);

    let mut out: Vec<String> = saule_semantic::analyze_with_seed(&module, seed)
        .iter()
        .map(|e| e.to_string())
        .collect();
    out.extend(saule_typeck::check(&module).iter().map(|e| e.to_string()));
    out
}

fn assert_clean(rel: &str) {
    let path = workspace_root().join(rel);
    let found = diagnostics(&path);
    assert!(
        found.is_empty(),
        "expected no editor diagnostics for {rel}, got:\n  {}",
        found.join("\n  ")
    );
}

/// The trailing-block UI in the todo example. `Panel(title: "Todo") do … end`
/// passes a block to an initialiser whose `body` parameter sits behind a
/// defaulted `width`; binding it anywhere but the last parameter reports
/// `argument 2 of 'Panel' expects 'integer'` in the editor.
#[test]
fn the_trailing_block_example_is_clean_in_the_editor() {
    assert_clean("examples/todo/src/ui.sau");
    assert_clean("examples/todo/src/main.sau");
}

/// Every file of every example program, as the editor sees it on opening
/// it. The examples are what a newcomer reads first, in an editor: one red
/// line in a program that runs is the server's mistake, and the first thing
/// they would see.
///
/// `roguelike` is left out: it imports the Shine package, which is fetched
/// by `saule install` and is not here.
#[test]
fn every_example_program_is_clean_in_the_editor() {
    let examples = workspace_root().join("examples");
    let mut seen = 0;
    let mut projects: Vec<PathBuf> = std::fs::read_dir(&examples)
        .expect("the examples folder is there")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.join("saule.config").is_file())
        .filter(|path| path.file_name().is_some_and(|name| name != "roguelike"))
        .collect();
    projects.sort();

    for project in projects {
        let mut files: Vec<PathBuf> = std::fs::read_dir(project.join("src"))
            .unwrap_or_else(|e| panic!("read {project:?}/src: {e}"))
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "sau"))
            .collect();
        files.sort();
        for file in files {
            let rel = file
                .strip_prefix(workspace_root())
                .expect("under the workspace")
                .to_string_lossy()
                .replace('\\', "/");
            assert_clean(&rel);
            seen += 1;
        }
    }
    assert!(seen > 20, "found only {seen} example files");
}
