//! `saule init` writes a license, and `saule.config` says which (#81).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use saule_project::Config;

/// `saule init` with `args`, its input closed: nobody to ask.
fn init(dir: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_saule"))
        .arg("init")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "saule init {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    if dir.exists() {
        fs::remove_dir_all(&dir).unwrap();
    }
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_library_with_nobody_to_ask_is_mit() {
    let dir = scratch("init_license_default");
    let said = init(&dir, &["widget", "--lib"]);
    assert!(!said.contains("License ("), "it asked: {said}");
    let lib = dir.join("widget");
    let config = Config::read_in(&lib).unwrap();
    assert_eq!(config.license.as_deref(), Some("MIT"));
    let license = fs::read_to_string(lib.join("LICENSE")).unwrap();
    assert!(
        license.starts_with("MIT License\n\nCopyright (c) 20"),
        "{license}"
    );
    assert!(!license.contains("[year]") && !license.contains("[fullname]"));
    let readme = fs::read_to_string(lib.join("README.md")).unwrap();
    assert!(readme.contains("## License\n\nMIT"), "{readme}");
}

#[test]
fn license_none_writes_no_license_and_asks_nothing() {
    let dir = scratch("init_license_none");
    let said = init(&dir, &["widget", "--lib", "--license", "none"]);
    assert!(!said.contains("License ("), "it asked: {said}");
    let lib = dir.join("widget");
    assert!(!lib.join("LICENSE").exists());
    assert_eq!(Config::read_in(&lib).unwrap().license, None);
    let config = fs::read_to_string(lib.join("saule.config")).unwrap();
    assert!(!config.contains("license"), "{config}");
}

#[test]
fn a_license_given_is_written_and_parsed_back() {
    let dir = scratch("init_license_given");
    init(&dir, &["widget", "--lib", "--license", "apache-2.0"]);
    let lib = dir.join("widget");
    assert_eq!(
        Config::read_in(&lib).unwrap().license.as_deref(),
        Some("Apache-2.0")
    );
    let license = fs::read_to_string(lib.join("LICENSE")).unwrap();
    assert!(license.contains("Apache License\n                           Version 2.0"));

    // An app has none unless asked for one.
    init(&dir, &["app"]);
    assert!(!dir.join("app/LICENSE").exists());
    init(&dir, &["tool", "--license", "MPL-2.0"]);
    assert_eq!(
        Config::read_in(&dir.join("tool"))
            .unwrap()
            .license
            .as_deref(),
        Some("MPL-2.0")
    );
}

#[test]
fn an_unknown_license_is_refused_before_anything_is_made() {
    let dir = scratch("init_license_unknown");
    let out = Command::new(env!("CARGO_BIN_EXE_saule"))
        .args(["init", "widget", "--lib", "--license", "WTFPL"])
        .current_dir(&dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("unknown license `WTFPL`"), "{err}");
    assert!(!dir.join("widget").exists());
}
