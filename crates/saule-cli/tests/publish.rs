//! Exercise publication with a local bare remote and no GitHub writes.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn run(dir: &Path, program: &str, args: &[&str]) -> Output {
    Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

fn ok(out: Output) -> String {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn git(dir: &Path, args: &[&str]) -> String {
    ok(run(dir, "git", args))
}

fn script(path: PathBuf, body: &str) {
    fs::write(&path, body).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn validates_before_tagging_and_pushes_only_the_checked_commit() {
    let scratch = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("publish");
    if scratch.exists() {
        fs::remove_dir_all(&scratch).unwrap();
    }
    fs::create_dir_all(scratch.join("bin")).unwrap();
    let saule = env!("CARGO_BIN_EXE_saule");
    ok(run(&scratch, saule, &["init", "demo", "--lib"]));
    let project = scratch.join("demo");
    let remote = scratch.join("remote.git");
    git(&scratch, &["init", "--bare", "remote.git"]);
    git(&project, &["init", "-b", "main"]);
    git(&project, &["config", "user.name", "Publish Test"]);
    git(&project, &["config", "user.email", "test@example.invalid"]);
    git(&project, &["config", "commit.gpgsign", "false"]);
    git(&project, &["config", "tag.gpgsign", "false"]);
    git(&project, &["add", "."]);
    git(&project, &["commit", "-m", "Initial package"]);
    git(
        &project,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&project, &["push", "-u", "origin", "main"]);

    // Only the GitHub URL discovery and HTTP responses are faked; Git still
    // creates an actual annotated tag and pushes it to an actual bare repo.
    let real_git = ok(run(&scratch, "sh", &["-c", "command -v git"]));
    script(
        scratch.join("bin/git"),
        r#"#!/bin/sh
case "$1" in
    remote) printf '%s\n' https://github.com/example/demo.git ;;
    ls-remote) exec "$REAL_GIT" ls-remote --refs -- "$TEST_REMOTE" "$5" ;;
    push) exec "$REAL_GIT" push --no-follow-tags -- "$TEST_REMOTE" "$5" ;;
    *) exec "$REAL_GIT" "$@" ;;
esac
"#,
    );
    script(
        scratch.join("bin/curl"),
        r#"#!/bin/sh
cat >/dev/null
if [ -n "$FAKE_NOT_FOUND" ]; then
    printf '%s\n' '{"message":"Not Found"}'; exit 22
fi
case " $* " in
    *'/releases '*) printf '%s\n' '{"message":"release permission denied"}'; exit 22 ;;
    *) printf '%s\n' '{"private":false,"permissions":{"push":true}}' ;;
esac
"#,
    );
    let path = std::env::join_paths(
        std::iter::once(scratch.join("bin"))
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let publish_with = |args: &[&str], env: &[(&str, &str)]| {
        Command::new(saule)
            .arg("publish")
            .args(args)
            .current_dir(project.join("src"))
            .env("PATH", &path)
            .env("REAL_GIT", real_git.trim())
            .env("TEST_REMOTE", &remote)
            .env("GITHUB_TOKEN", "test_only")
            .envs(env.iter().copied())
            .output()
            .unwrap()
    };
    let publish = |args: &[&str]| publish_with(args, &[]);

    fs::write(project.join("untracked"), "dirty").unwrap();
    let out = publish(&["--no-release"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not clean"));
    fs::remove_file(project.join("untracked")).unwrap();
    assert!(ok(publish(&["--dry-run", "--no-release"])).contains("Would push v0.1.0"));
    assert!(git(&project, &["tag", "--list"]).is_empty());
    assert!(git(&remote, &["tag", "--list"]).is_empty());

    // A repository GitHub cannot show (missing, or private) is named as
    // such, before Git asks the remote for credentials it does not have.
    let out = publish_with(&["--no-release"], &[("FAKE_NOT_FOUND", "1")]);
    assert!(!out.status.success());
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(
        error.contains("example/demo was not found on GitHub, or is not public"),
        "{error}"
    );
    assert!(git(&project, &["tag", "--list"]).is_empty());
    assert!(git(&remote, &["tag", "--list"]).is_empty());

    assert!(ok(publish(&["--no-release"])).contains("saule install example@demo"));
    assert_eq!(git(&remote, &["cat-file", "-t", "v0.1.0"]).trim(), "tag");
    assert_eq!(
        git(&project, &["rev-parse", "HEAD"]),
        git(&remote, &["rev-parse", "v0.1.0^{}"])
    );
    git(&project, &["tag", "-d", "v0.1.0"]);
    let out = publish(&["--no-release"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("already tagged"));
    assert!(git(&project, &["tag", "--list"]).is_empty());

    let config = project.join("saule.config");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(
        &config,
        text.replace("version: \"0.1.0\"", "version: \"0.2.0\""),
    )
    .unwrap();
    git(&project, &["commit", "-am", "Bump version"]);
    let out = publish(&[]);
    assert!(!out.status.success());
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(
        error.contains("release permission denied") && error.contains("Tag `v0.2.0` was pushed"),
        "{error}"
    );
    assert_eq!(git(&remote, &["cat-file", "-t", "v0.2.0"]).trim(), "tag");
}
