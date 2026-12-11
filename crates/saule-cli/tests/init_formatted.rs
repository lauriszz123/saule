//! What `saule init` writes is already what `saule fmt` produces (#118).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn saule(dir: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_saule"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "saule {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn assert_formatted(dir: &Path, file: &str) {
    let written = fs::read_to_string(dir.join(file)).unwrap();
    let formatted = saule(dir, &["fmt", file]);
    assert_eq!(written, formatted, "`saule fmt {file}` would change it");
}

#[test]
fn new_projects_start_formatted() {
    let scratch = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("init_formatted");
    if scratch.exists() {
        fs::remove_dir_all(&scratch).unwrap();
    }
    fs::create_dir_all(&scratch).unwrap();

    saule(&scratch, &["init", "app"]);
    assert_formatted(&scratch.join("app"), "src/main.sau");

    // A name that is not an identifier, so the class name is derived.
    saule(&scratch, &["init", "saule-widget", "--lib"]);
    assert_formatted(&scratch.join("saule-widget"), "src/init.sau");
}
