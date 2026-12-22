//! `saule install` / `remove` / `list`, through the binary a user runs.
//!
//! Every test gets its own `SAULE_HOME`, so nothing here can touch a real
//! install, and fetches are redirected to a git repository created on disk by
//! the test. The redirect is git's own `url.<base>.insteadOf`, passed through
//! `GIT_CONFIG_*` — so the code under test builds and clones the same
//! `https://github.com/...` URL it would in earnest, and nothing about the
//! production path is stubbed or made test-aware.
//!
//! The native-package path is not covered here: it runs `cargo build
//! --release` on a fetched crate, which needs a network fetch of the SDK and
//! minutes of build time. It is exercised by hand against Shine2D.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A scratch directory tree for one test: its own `SAULE_HOME`, a project,
/// and any package repositories it publishes.
struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("packages")
            .join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create the scratch root");
        Scratch { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn write(&self, rel: &str, body: &str) {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create a parent directory");
        }
        std::fs::write(path, body).expect("write a file");
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path(rel)).expect("read a file")
    }

    /// A runnable project with `dependencies:` as given.
    fn project(&self, deps: &[&str]) -> PathBuf {
        let list: Vec<String> = deps.iter().map(|d| format!("\"{d}\"")).collect();
        self.write(
            "proj/saule.config",
            &format!(
                "name: \"demo\"\nversion: \"0.1.0\"\nentry: \"src/main.sau\"\n\
                 src_dirs: [\"src\"]\ndependencies: [{}]\n",
                list.join(", ")
            ),
        );
        self.write(
            "proj/src/main.sau",
            "class Main\n  static fn main()\n  end\nend\n",
        );
        self.path("proj")
    }

    /// Give the project a `main.sau` with `imports` at the top — where they
    /// belong — and `body` inside `Main.main`.
    ///
    /// Run through project mode (`saule run` with no target), because that is
    /// the mode that has a project: a single-file run deliberately has none,
    /// so it reads no `dependencies:` and would find no package.
    fn main_is(&self, imports: &str, body: &str) {
        self.write(
            "proj/src/main.sau",
            &format!("{imports}\nclass Main\n  static fn main()\n    {body}\n  end\nend\n"),
        );
    }

    /// Publish `files` as a git repository with a `v1` tag, and return the
    /// `owner/repo` it can be installed as.
    fn publish(&self, repo: &str, files: &[(&str, &str)]) -> String {
        for (rel, body) in files {
            self.write(&format!("repos/{repo}/{rel}"), body);
        }
        let dir = self.path(&format!("repos/{repo}"));
        git(&dir, &["init", "-q"]);
        git(&dir, &["add", "-A"]);
        git(
            &dir,
            &[
                "-c",
                "user.email=test@example.com",
                "-c",
                "user.name=test",
                "commit",
                "-qm",
                "published",
            ],
        );
        git(&dir, &["tag", "v1"]);
        format!("acme/{repo}")
    }

    /// Run `saule <args>` in `dir` with this scratch's `SAULE_HOME`, with
    /// GitHub redirected to the repositories [`publish`](Self::publish) made.
    fn saule(&self, dir: &Path, args: &[&str]) -> Output {
        let repos = self.path("repos");
        Command::new(env!("CARGO_BIN_EXE_saule"))
            .args(args)
            .current_dir(dir)
            .env("SAULE_HOME", self.path("home"))
            // `insteadOf` rewrites the base, so every `acme/<repo>` URL the
            // code builds lands on `repos/<repo>`.
            .env("GIT_CONFIG_COUNT", "1")
            .env(
                "GIT_CONFIG_KEY_0",
                format!("url.{}/.insteadOf", repos.display()),
            )
            .env("GIT_CONFIG_VALUE_0", "https://github.com/acme/")
            .output()
            .expect("run saule")
    }
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// A minimal Saule library package.
fn library(name: &str) -> Vec<(&'static str, String)> {
    vec![
        (
            "saule.config",
            format!("name: \"{name}\"\nkind: \"library\"\nsrc_dirs: [\"src\"]\n"),
        ),
        (
            "src/init.sau",
            format!("export fn who() -> string\n  return \"{name}\"\nend\n"),
        ),
    ]
}

/// Borrow a built file list as [`Scratch::publish`] wants it.
fn as_files<'a>(files: &'a [(&'static str, String)]) -> Vec<(&'static str, &'a str)> {
    files.iter().map(|(a, b)| (*a, b.as_str())).collect()
}

// ─── install ────────────────────────────────────────────────────────────────

#[test]
fn installing_a_source_package_records_it_and_makes_it_importable() {
    let s = Scratch::new("source-install");
    let files = library("uikit");
    let slug = s.publish("uikit", &as_files(&files));
    let proj = s.project(&[]);

    let _ = slug;
    let out = s.saule(&proj, &["install", "acme@uikit:v1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("from \"uikit\" import *"),
        "{}",
        stdout(&out)
    );

    // Recorded, so a fresh clone of the project can reinstall it.
    assert!(
        s.read("proj/saule.config").contains("acme@uikit:v1"),
        "{}",
        s.read("proj/saule.config")
    );
    // Installed globally, keyed by ref.
    assert!(
        s.path("home/packages/github.com/acme/uikit/v1/src/init.sau")
            .is_file()
    );

    // And a program can import it.
    s.main_is("from \"uikit\" import who", "println(who())");
    let run = s.saule(&proj, &["run"]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(stdout(&run), "uikit\n");
}

/// Both older spellings still install, and both are *recorded* in the current
/// one — so a project converges on one spelling rather than accumulating
/// three.
#[test]
fn the_older_spellings_still_install() {
    let s = Scratch::new("bare-slug");
    let files = library("uikit");
    let slug = s.publish("uikit", &as_files(&files));
    let proj = s.project(&[]);

    // `owner/repo@ref` — what GitHub itself shows.
    let out = s.saule(&proj, &["install", &format!("{slug}@v1")]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(s.read("proj/saule.config").contains("acme@uikit:v1"));

    // `gh:owner/repo@ref` — the spelling this replaced.
    let out = s.saule(&proj, &["install", &format!("gh:{slug}@v1")]);
    assert!(out.status.success(), "{}", stderr(&out));
    let config = s.read("proj/saule.config");
    assert!(config.contains("acme@uikit:v1"), "{config}");
    assert!(
        !config.contains("gh:"),
        "one entry, current spelling: {config}"
    );
}

/// No `:version` means the newest tag — the whole point of leaving it off.
/// Recorded as the tag it resolved to, so a fresh clone gets the same version
/// rather than whatever is newest that day.
#[test]
fn no_version_installs_the_newest_tag() {
    let s = Scratch::new("newest-tag");
    let files = library("uikit");
    s.publish("uikit", &as_files(&files));
    let dir = s.path("repos/uikit");
    git(&dir, &["tag", "v2"]);
    let proj = s.project(&[]);

    let out = s.saule(&proj, &["install", "acme@uikit"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let config = s.read("proj/saule.config");
    assert!(config.contains("acme@uikit:v2"), "{config}");
    assert!(s.path("home/packages/github.com/acme/uikit/v2").is_dir());
}

/// Tags are ordered as versions, not as strings. Sorted as text `v10` comes
/// before `v9`, so a package would silently stop updating after its ninth
/// release — which is exactly the bug a shared comparator exists to prevent.
#[test]
fn the_newest_tag_is_the_highest_version_not_the_last_string() {
    let s = Scratch::new("tag-order");
    let files = library("uikit");
    s.publish("uikit", &as_files(&files));
    let dir = s.path("repos/uikit");
    for tag in ["v2", "v9", "v10"] {
        git(&dir, &["tag", tag]);
    }
    let proj = s.project(&[]);

    assert!(s.saule(&proj, &["install", "acme@uikit"]).status.success());
    let config = s.read("proj/saule.config");
    assert!(config.contains("acme@uikit:v10"), "{config}");
}

/// A pre-release is not the newest release. Without this a repository that
/// tags `v3.0.0-rc1` would hand every installer a release candidate.
#[test]
fn a_prerelease_tag_does_not_count_as_the_newest() {
    let s = Scratch::new("prerelease");
    let files = library("uikit");
    s.publish("uikit", &as_files(&files));
    let dir = s.path("repos/uikit");
    for tag in ["v2.0.0", "v3.0.0-rc1"] {
        git(&dir, &["tag", tag]);
    }
    let proj = s.project(&[]);

    assert!(s.saule(&proj, &["install", "acme@uikit"]).status.success());
    let config = s.read("proj/saule.config");
    assert!(config.contains("acme@uikit:v2.0.0"), "{config}");
}

/// A repository that has never tagged a release still installs, from its
/// default branch. Plenty of packages are developed that way.
#[test]
fn a_repository_with_no_tags_falls_back_to_its_branch() {
    let s = Scratch::new("no-tags");
    let files = library("uikit");
    for (rel, body) in as_files(&files) {
        s.write(&format!("repos/uikit/{rel}"), body);
    }
    let dir = s.path("repos/uikit");
    git(&dir, &["init", "-q"]);
    git(&dir, &["add", "-A"]);
    git(
        &dir,
        &[
            "-c",
            "user.email=test@example.com",
            "-c",
            "user.name=test",
            "commit",
            "-qm",
            "published",
        ],
    );
    let proj = s.project(&[]);

    let out = s.saule(&proj, &["install", "acme@uikit"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("has no tags"), "{}", stdout(&out));
}

/// The fresh-clone case: a project that records packages installs them all.
#[test]
fn install_with_no_argument_installs_what_the_project_records() {
    let s = Scratch::new("install-all");
    let a = library("alpha");
    let b = library("beta");
    s.publish("alpha", &as_files(&a));
    s.publish("beta", &as_files(&b));
    // One of each spelling: a config written against the older one must keep
    // installing, which is the whole compatibility promise.
    let proj = s.project(&["acme@alpha:v1", "gh:acme/beta@v1"]);

    let out = s.saule(&proj, &["install"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("2 installed"), "{}", stdout(&out));
    assert!(s.path("home/packages/github.com/acme/alpha/v1").is_dir());
    assert!(s.path("home/packages/github.com/acme/beta/v1").is_dir());

    // Again, and it does the work twice only if it has to.
    let again = s.saule(&proj, &["install"]);
    assert!(
        stdout(&again).contains("0 installed, 2 already present"),
        "{}",
        stdout(&again)
    );
}

// ─── install --offline ──────────────────────────────────────────────────────

/// What another project installed is enough: the lock's commits are there,
/// and the repositories need not be.
#[test]
fn offline_installs_what_the_lock_records_from_what_is_installed() {
    let s = Scratch::new("offline-present");
    s.publish("alpha", &as_files(&library("alpha")));
    let proj = s.project(&["acme@alpha:v1"]);
    let out = s.saule(&proj, &["install"]);
    assert!(out.status.success(), "{}", stderr(&out));

    // A clone of the project, on a machine where the network is gone.
    std::fs::rename(s.path("repos"), s.path("repos-unreachable")).unwrap();
    s.write("clone/saule.config", &s.read("proj/saule.config"));
    s.write("clone/saule.lock", &s.read("proj/saule.lock"));
    s.write("clone/src/main.sau", &s.read("proj/src/main.sau"));
    let out = s.saule(&s.path("clone"), &["install", "--offline"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("0 installed, 1 already present"),
        "{}",
        stdout(&out)
    );
}

/// A package that is not installed is named, and not fetched, though it
/// could be.
#[test]
fn offline_names_a_package_that_is_not_installed_and_fetches_nothing() {
    let s = Scratch::new("offline-missing");
    s.publish("alpha", &as_files(&library("alpha")));
    s.publish("beta", &as_files(&library("beta")));
    let proj = s.project(&["acme@alpha:v1", "acme@beta:v1"]);
    assert!(s.saule(&proj, &["install"]).status.success());
    s.saule(&proj, &["remove", "acme@beta", "--purge"]);
    // The project still needs beta.
    s.project(&["acme@alpha:v1", "acme@beta:v1"]);

    let out = s.saule(&proj, &["install", "--offline"]);
    assert!(!out.status.success(), "{}", stdout(&out));
    let err = stderr(&out);
    assert!(err.contains("acme/beta"), "{err}");
    assert!(err.contains("--offline"), "{err}");
    assert!(!s.path("home/packages/github.com/acme/beta/v1").exists());
}

/// Installed at another commit than the lock's is not installed.
#[test]
fn offline_wants_the_commit_saule_lock_records() {
    let s = Scratch::new("offline-other-commit");
    s.publish("alpha", &as_files(&library("alpha")));
    let proj = s.project(&["acme@alpha:v1"]);
    assert!(s.saule(&proj, &["install"]).status.success());
    let lock = s.read("proj/saule.lock");
    let commit = lock
        .split(|c: char| !c.is_ascii_hexdigit())
        .find(|w| w.len() == 40)
        .expect("saule.lock records a whole commit id")
        .to_string();
    s.write("proj/saule.lock", &lock.replace(&commit, &"0".repeat(40)));

    let out = s.saule(&proj, &["install", "--offline"]);
    assert!(!out.status.success(), "{}", stdout(&out));
    assert!(
        stderr(&out).contains("is not installed at v1 (0000000"),
        "{}",
        stderr(&out)
    );
}

/// Without a commit in saule.lock there is nothing to install offline.
#[test]
fn offline_needs_the_commit_from_saule_lock() {
    let s = Scratch::new("offline-unlocked");
    s.publish("alpha", &as_files(&library("alpha")));
    let proj = s.project(&["acme@alpha:v1"]);
    assert!(s.saule(&proj, &["install"]).status.success());
    std::fs::remove_file(proj.join("saule.lock")).unwrap();

    let out = s.saule(&proj, &["install", "--offline"]);
    assert!(!out.status.success(), "{}", stdout(&out));
    assert!(
        stderr(&out).contains("no commit in saule.lock"),
        "{}",
        stderr(&out)
    );
}

/// Installs are global and shared: a second project gets the package without
/// fetching it again, and says so.
#[test]
fn a_second_project_reuses_the_global_install() {
    let s = Scratch::new("shared-install");
    let files = library("uikit");
    s.publish("uikit", &as_files(&files));
    let first = s.project(&[]);
    assert!(
        s.saule(&first, &["install", "acme@uikit:v1"])
            .status
            .success()
    );

    s.write(
        "second/saule.config",
        "name: \"second\"\nkind: \"library\"\ndependencies: [\"gh:acme/uikit@v1\"]\n",
    );
    let out = s.saule(&s.path("second"), &["install"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("already present"), "{}", stdout(&out));
}

/// Relative paths keep working exactly as before, beside a package in the
/// same list. This is the promise that made one list acceptable.
#[test]
fn paths_and_packages_coexist_in_one_list() {
    let s = Scratch::new("paths-and-packages");
    let files = library("uikit");
    s.publish("uikit", &as_files(&files));
    s.write(
        "shared/saule.config",
        "name: \"shared\"\nkind: \"library\"\n",
    );
    s.write(
        "shared/src/init.sau",
        "export fn hello() -> string\n  return \"hi\"\nend\n",
    );
    let proj = s.project(&["../shared"]);
    assert!(
        s.saule(&proj, &["install", "acme@uikit:v1"])
            .status
            .success()
    );

    s.main_is(
        "from \"uikit\" import who\nfrom \"shared\" import hello",
        "println(hello(), who())",
    );
    let run = s.saule(&proj, &["run"]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(stdout(&run), "hi\tuikit\n");
}

#[test]
fn installing_at_another_ref_replaces_the_entry() {
    let s = Scratch::new("reinstall-ref");
    let files = library("uikit");
    s.publish("uikit", &as_files(&files));
    let dir = s.path("repos/uikit");
    git(&dir, &["tag", "v2"]);
    let proj = s.project(&[]);

    assert!(
        s.saule(&proj, &["install", "acme@uikit:v1"])
            .status
            .success()
    );
    assert!(
        s.saule(&proj, &["install", "acme@uikit:v2"])
            .status
            .success()
    );

    let config = s.read("proj/saule.config");
    assert!(config.contains("acme@uikit:v2"), "{config}");
    assert!(
        !config.contains(":v1"),
        "the old ref should be gone: {config}"
    );
}

// ─── failures ───────────────────────────────────────────────────────────────

#[test]
fn a_repository_that_is_not_a_package_is_refused() {
    let s = Scratch::new("not-a-package");
    s.publish("plain", &[("README.md", "nothing here")]);
    let proj = s.project(&[]);

    let out = s.saule(&proj, &["install", "acme@plain:v1"]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("not a Saule package"), "{err}");
    assert!(err.contains("Cargo.toml"), "{err}");
    // Nothing recorded, because nothing was installed.
    assert!(!s.read("proj/saule.config").contains("plain"));
}

#[test]
fn a_missing_ref_says_so() {
    let s = Scratch::new("missing-ref");
    let files = library("uikit");
    s.publish("uikit", &as_files(&files));
    let proj = s.project(&[]);

    let out = s.saule(&proj, &["install", "acme@uikit:v9"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("no tag or branch `v9`"),
        "{}",
        stderr(&out)
    );
}

/// A path that names nothing is neither a package nor a directory, and the
/// error has to offer both readings — it is equally likely to be a typo in
/// either.
#[test]
fn installing_a_path_that_does_not_exist_explains_both_readings() {
    let s = Scratch::new("install-path-absent");
    let proj = s.project(&[]);
    let out = s.saule(&proj, &["install", "../shared"]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("neither a directory that exists nor a package"),
        "{err}"
    );
    assert!(err.contains("<owner>@<repo>"), "{err}");
}

/// A directory that exists is a path dependency: recorded relative to the
/// project root, used where it lies, and importable immediately.
#[test]
fn installing_a_path_records_it_relative_and_makes_it_importable() {
    let s = Scratch::new("install-path");
    s.write(
        "shared/saule.config",
        "name: \"shared\"\nkind: \"library\"\nsrc_dirs: [\"src\"]\n",
    );
    s.write(
        "shared/src/init.sau",
        "export fn hello() -> string\n  return \"hi\"\nend\n",
    );
    let proj = s.project(&[]);

    let out = s.saule(&proj, &["install", "../shared"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("from \"shared\" import *"), "{text}");
    assert!(text.contains("nothing was copied"), "{text}");

    // Relative to the project root, so the pair stays portable — and with `/`
    // separators, which read the same on both platforms.
    let config = s.read("proj/saule.config");
    assert!(config.contains("\"../shared\""), "{config}");

    // Nothing was copied into SAULE_HOME: a path is used where it lies.
    assert!(
        !s.path("home/packages").exists(),
        "a path must not be fetched"
    );

    s.main_is("from \"shared\" import hello", "println(hello())");
    let run = s.saule(&proj, &["run"]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(stdout(&run), "hi\n");
}

/// Edits to a path dependency are live — that is the reason to use one over a
/// package while developing the two together.
#[test]
fn a_path_dependency_picks_up_edits_without_reinstalling() {
    let s = Scratch::new("install-path-live");
    s.write(
        "shared/saule.config",
        "name: \"shared\"\nkind: \"library\"\nsrc_dirs: [\"src\"]\n",
    );
    s.write(
        "shared/src/init.sau",
        "export fn hello() -> string\n  return \"first\"\nend\n",
    );
    let proj = s.project(&[]);
    assert!(s.saule(&proj, &["install", "../shared"]).status.success());

    s.main_is("from \"shared\" import hello", "println(hello())");
    assert_eq!(stdout(&s.saule(&proj, &["run"])), "first\n");

    // No reinstall, no second command.
    s.write(
        "shared/src/init.sau",
        "export fn hello() -> string\n  return \"second\"\nend\n",
    );
    assert_eq!(stdout(&s.saule(&proj, &["run"])), "second\n");
}

/// A directory that is not a Saule project is caught here rather than at the
/// next `saule run`, where the error would name an import instead.
#[test]
fn installing_a_directory_that_is_not_a_project_is_refused() {
    let s = Scratch::new("install-path-plain");
    s.write("plain/README.md", "nothing here");
    let proj = s.project(&[]);

    let out = s.saule(&proj, &["install", "../plain"]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("not a Saule project"), "{err}");
    assert!(err.contains("saule.config"), "{err}");
}

/// A project cannot depend on itself, and the cycle is worth catching before
/// it is written to the config.
#[test]
fn installing_the_project_itself_is_refused() {
    let s = Scratch::new("install-self");
    let proj = s.project(&[]);
    let out = s.saule(&proj, &["install", "."]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("cannot depend on itself"),
        "{}",
        stderr(&out)
    );
}

/// A project naming a package nobody installed fails at the import, naming
/// the command that fixes it.
#[test]
fn running_without_installing_first_says_what_to_run() {
    let s = Scratch::new("not-installed");
    let proj = s.project(&["gh:acme/uikit@v1"]);
    s.main_is("from \"uikit\" import who", "println(who())");

    let out = s.saule(&proj, &["run"]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("not installed"), "{err}");
    assert!(err.contains("saule install"), "{err}");
}

// ─── remove and list ────────────────────────────────────────────────────────

#[test]
fn remove_drops_the_entry_but_keeps_the_installed_copy() {
    let s = Scratch::new("remove");
    let files = library("uikit");
    s.publish("uikit", &as_files(&files));
    let proj = s.project(&[]);
    assert!(
        s.saule(&proj, &["install", "acme@uikit:v1"])
            .status
            .success()
    );

    let out = s.saule(&proj, &["remove", "uikit"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(!s.read("proj/saule.config").contains("uikit"));
    // Shared with every other project, so it stays until asked otherwise.
    assert!(s.path("home/packages/github.com/acme/uikit/v1").is_dir());
    assert!(stdout(&out).contains("--purge"), "{}", stdout(&out));
}

#[test]
fn remove_purge_deletes_the_installed_copy() {
    let s = Scratch::new("purge");
    let files = library("uikit");
    s.publish("uikit", &as_files(&files));
    let proj = s.project(&[]);
    assert!(
        s.saule(&proj, &["install", "acme@uikit:v1"])
            .status
            .success()
    );

    let out = s.saule(&proj, &["remove", "uikit", "--purge"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(!s.path("home/packages/github.com/acme/uikit/v1").exists());
    assert!(stdout(&s.saule(&proj, &["list", "--global"])).contains("nothing installed"));
}

#[test]
fn removing_something_absent_fails_and_says_where_to_look() {
    let s = Scratch::new("remove-absent");
    let proj = s.project(&[]);
    let out = s.saule(&proj, &["remove", "nope"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("nothing matched"), "{}", stderr(&out));
}

#[test]
fn list_shows_paths_packages_and_what_is_missing() {
    let s = Scratch::new("list");
    let files = library("uikit");
    s.publish("uikit", &as_files(&files));
    s.write(
        "shared/saule.config",
        "name: \"shared\"\nkind: \"library\"\n",
    );
    let proj = s.project(&["../shared", "gh:acme/absent@v1"]);
    assert!(
        s.saule(&proj, &["install", "acme@uikit:v1"])
            .status
            .success()
    );

    let out = s.saule(&proj, &["list"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("path       ../shared"), "{text}");
    assert!(
        text.contains("source     acme@uikit:v1 (import \"uikit\")"),
        "{text}"
    );
    // Written in the config with the older spelling, reported in the current
    // one — the entry is the same package either way.
    assert!(text.contains("missing    acme@absent:v1"), "{text}");
}

#[test]
fn list_global_shows_every_install_whichever_project_asked() {
    let s = Scratch::new("list-global");
    let a = library("alpha");
    s.publish("alpha", &as_files(&a));
    let proj = s.project(&[]);
    assert!(
        s.saule(&proj, &["install", "acme@alpha:v1"])
            .status
            .success()
    );

    // From a directory that is not a project at all.
    let out = s.saule(&s.root.clone(), &["list", "--global"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("acme/alpha@v1"), "{}", stdout(&out));
}

#[test]
fn list_outside_a_project_says_so() {
    let s = Scratch::new("list-no-project");
    let out = s.saule(&s.root.clone(), &["list"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("not inside a Saule project"),
        "{}",
        stderr(&out)
    );
}

// ─── update ─────────────────────────────────────────────────────────────────

/// `--check` is a report: it says what moved, changes nothing, and exits
/// non-zero so CI can gate on it.
#[test]
fn update_check_reports_what_is_behind_and_changes_nothing() {
    let s = Scratch::new("update-check");
    let files = library("uikit");
    s.publish("uikit", &as_files(&files));
    let proj = s.project(&[]);
    assert!(
        s.saule(&proj, &["install", "acme@uikit:v1"])
            .status
            .success()
    );

    git(&s.path("repos/uikit"), &["tag", "v2"]);

    let out = s.saule(&proj, &["update", "--check"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("v1 -> v2"), "{text}");
    assert!(text.contains("1 package can be updated"), "{text}");

    // A check installs nothing and rewrites nothing.
    assert!(s.read("proj/saule.config").contains("acme@uikit:v1"));
    assert!(!s.path("home/packages/github.com/acme/uikit/v2").exists());
}

/// Nothing behind is exit 0 and a plain sentence — the common case, and the
/// one a CI log should be boring about.
#[test]
fn update_check_is_quiet_when_everything_is_current() {
    let s = Scratch::new("update-current");
    let files = library("uikit");
    s.publish("uikit", &as_files(&files));
    let proj = s.project(&[]);
    assert!(
        s.saule(&proj, &["install", "acme@uikit:v1"])
            .status
            .success()
    );

    let out = s.saule(&proj, &["update", "--check"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("Everything is up to date"),
        "{}",
        stdout(&out)
    );
}

/// The entry records an exact version, so updating *is* rewriting it — in
/// place, with the old version gone rather than listed beside the new one.
#[test]
fn update_installs_the_newest_tag_and_rewrites_the_entry() {
    let s = Scratch::new("update-run");
    let files = library("uikit");
    s.publish("uikit", &as_files(&files));
    let proj = s.project(&[]);
    assert!(
        s.saule(&proj, &["install", "acme@uikit:v1"])
            .status
            .success()
    );

    git(&s.path("repos/uikit"), &["tag", "v2"]);

    let out = s.saule(&proj, &["update"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("Updated 1 of 1"), "{}", stdout(&out));

    let config = s.read("proj/saule.config");
    assert!(config.contains("acme@uikit:v2"), "{config}");
    assert!(
        !config.contains(":v1"),
        "the old version should be gone: {config}"
    );
    assert!(s.path("home/packages/github.com/acme/uikit/v2").is_dir());

    // And the updated copy is what a program now imports.
    s.main_is("from \"uikit\" import who", "println(who())");
    let run = s.saule(&proj, &["run"]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(stdout(&run), "uikit\n");
}

/// Naming one package updates only it. The others are reported, so it is
/// still clear what else is behind.
#[test]
fn update_can_name_one_package() {
    let s = Scratch::new("update-one");
    let a = library("alpha");
    let b = library("beta");
    s.publish("alpha", &as_files(&a));
    s.publish("beta", &as_files(&b));
    let proj = s.project(&[]);
    assert!(
        s.saule(&proj, &["install", "acme@alpha:v1"])
            .status
            .success()
    );
    assert!(
        s.saule(&proj, &["install", "acme@beta:v1"])
            .status
            .success()
    );

    git(&s.path("repos/alpha"), &["tag", "v2"]);
    git(&s.path("repos/beta"), &["tag", "v2"]);

    let out = s.saule(&proj, &["update", "alpha"]);
    assert!(out.status.success(), "{}", stderr(&out));

    let config = s.read("proj/saule.config");
    assert!(config.contains("acme@alpha:v2"), "{config}");
    assert!(
        config.contains("acme@beta:v1"),
        "beta must be untouched: {config}"
    );
}

/// The import name is what `saule install` said to type, so it has to be
/// a way to name a package here too — the same rule `saule remove` follows.
#[test]
fn update_accepts_the_import_name() {
    let s = Scratch::new("update-by-import-name");
    let files = library("uikit");
    s.publish("saule-uikit", &as_files(&files));
    let proj = s.project(&[]);
    assert!(
        s.saule(&proj, &["install", "acme@saule-uikit:v1"])
            .status
            .success()
    );
    git(&s.path("repos/saule-uikit"), &["tag", "v2"]);

    // `uikit` is the `name:` in its config, not its repository name.
    let out = s.saule(&proj, &["update", "uikit"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(s.read("proj/saule.config").contains("acme@saule-uikit:v2"));
}

/// A package tracking a branch has a ref name that never changes, so the
/// commit is the only thing that can say it moved.
/// Move the `main`-style branch of `repos/uikit` on, with `who()` saying `says`.
fn move_branch(s: &Scratch, says: &str) {
    s.write(
        "repos/uikit/src/init.sau",
        &format!("export fn who() -> string\n  return \"{says}\"\nend\n"),
    );
    let dir = s.path("repos/uikit");
    git(&dir, &["add", "-A"]);
    git(
        &dir,
        &[
            "-c",
            "user.email=test@example.com",
            "-c",
            "user.name=test",
            "commit",
            "-qm",
            says,
        ],
    );
}

fn head_of(dir: &Path) -> String {
    let out = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(dir)
        .output()
        .expect("run git");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A branch-tracking package, with no tags to move onto.
fn publish_branch(s: &Scratch) {
    let files = library("uikit");
    for (rel, body) in as_files(&files) {
        s.write(&format!("repos/uikit/{rel}"), body);
    }
    let dir = s.path("repos/uikit");
    git(&dir, &["init", "-q"]);
    git(&dir, &["add", "-A"]);
    git(
        &dir,
        &[
            "-c",
            "user.email=test@example.com",
            "-c",
            "user.name=test",
            "commit",
            "-qm",
            "first",
        ],
    );
}

#[test]
fn installing_records_the_exact_commit_in_the_lock_file() {
    let s = Scratch::new("lock-written");
    publish_branch(&s);
    let proj = s.project(&[]);
    assert!(s.saule(&proj, &["install", "acme@uikit"]).status.success());
    let lock = std::fs::read_to_string(proj.join("saule.lock")).expect("saule.lock");
    let head = head_of(&s.path("repos/uikit"));
    assert!(lock.contains("github.com/acme/uikit"), "{lock}");
    assert!(lock.contains(&head), "{lock}");
}

#[test]
fn a_fresh_install_gets_the_locked_commit_even_after_the_branch_moved() {
    let s = Scratch::new("lock-honoured");
    publish_branch(&s);
    let proj = s.project(&[]);
    assert!(s.saule(&proj, &["install", "acme@uikit"]).status.success());
    let pinned = head_of(&s.path("repos/uikit"));

    move_branch(&s, "moved");
    // A new machine: nothing installed, only what the repository holds.
    std::fs::remove_dir_all(s.path("home")).unwrap();
    let out = s.saule(&proj, &["install"]);
    assert!(out.status.success(), "{}", stderr(&out));

    let lock = std::fs::read_to_string(proj.join("saule.lock")).unwrap();
    assert!(lock.contains(&pinned), "the pin must not move: {lock}");
    s.main_is("from \"uikit\" import who", "println(who())");
    let out = s.saule(&proj, &["run"]);
    assert!(!stdout(&out).contains("moved"), "{}", stdout(&out));
}

#[test]
fn updating_moves_the_lock_and_removing_drops_it() {
    let s = Scratch::new("lock-moved");
    publish_branch(&s);
    let proj = s.project(&[]);
    assert!(s.saule(&proj, &["install", "acme@uikit"]).status.success());

    move_branch(&s, "moved");
    let head = head_of(&s.path("repos/uikit"));
    let out = s.saule(&proj, &["update"]);
    assert!(out.status.success(), "{}", stdout(&out));
    let lock = std::fs::read_to_string(proj.join("saule.lock")).unwrap();
    assert!(lock.contains(&head), "{lock}");

    let out = s.saule(&proj, &["remove", "uikit"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(!proj.join("saule.lock").exists(), "nothing left to pin");
}

#[test]
fn a_locked_commit_the_repository_no_longer_has_says_what_to_do() {
    let s = Scratch::new("lock-gone");
    publish_branch(&s);
    let proj = s.project(&[]);
    assert!(s.saule(&proj, &["install", "acme@uikit"]).status.success());
    let lock_path = proj.join("saule.lock");
    let lock = std::fs::read_to_string(&lock_path).unwrap();
    let head = head_of(&s.path("repos/uikit"));
    std::fs::write(&lock_path, lock.replace(&head, &"0".repeat(40))).unwrap();
    std::fs::remove_dir_all(s.path("home")).unwrap();

    let out = s.saule(&proj, &["install"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("saule update"), "{}", stderr(&out));
}

#[test]
fn update_tracks_a_branch_by_commit() {
    let s = Scratch::new("update-branch");
    let files = library("uikit");
    for (rel, body) in as_files(&files) {
        s.write(&format!("repos/uikit/{rel}"), body);
    }
    let dir = s.path("repos/uikit");
    git(&dir, &["init", "-q"]);
    git(&dir, &["add", "-A"]);
    let commit = |msg: &str| {
        git(
            &dir,
            &[
                "-c",
                "user.email=test@example.com",
                "-c",
                "user.name=test",
                "commit",
                "-qm",
                msg,
            ],
        )
    };
    commit("first");

    let proj = s.project(&[]);
    // No tags, so this lands on the default branch.
    assert!(s.saule(&proj, &["install", "acme@uikit"]).status.success());
    assert!(
        s.saule(&proj, &["update", "--check"]).status.success(),
        "nothing has moved yet"
    );

    // Move the branch on.
    s.write(
        "repos/uikit/src/init.sau",
        "export fn who() -> string\n  return \"moved\"\nend\n",
    );
    git(&dir, &["add", "-A"]);
    commit("second");

    let out = s.saule(&proj, &["update", "--check"]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));

    let out = s.saule(&proj, &["update"]);
    assert!(out.status.success(), "{}", stderr(&out));
    s.main_is("from \"uikit\" import who", "println(who())");
    assert_eq!(stdout(&s.saule(&proj, &["run"])), "moved\n");
}

/// A path dependency is used where it lies, so there is nothing to update and
/// saying so beats an empty report.
#[test]
fn update_leaves_path_dependencies_alone() {
    let s = Scratch::new("update-paths-only");
    s.write(
        "shared/saule.config",
        "name: \"shared\"\nkind: \"library\"\n",
    );
    let proj = s.project(&["../shared"]);

    let out = s.saule(&proj, &["update"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("declares no packages"),
        "{}",
        stdout(&out)
    );
}

/// A recorded package that was never installed is not "up to date", and the
/// report says which command fixes it.
#[test]
fn update_reports_a_package_that_is_not_installed() {
    let s = Scratch::new("update-missing");
    let proj = s.project(&["acme@absent:v1"]);

    let out = s.saule(&proj, &["update", "--check"]);
    let text = stdout(&out);
    assert!(text.contains("missing"), "{text}");
    assert!(text.contains("saule install"), "{text}");
}

/// A package that cannot be reached at all exits 2, distinct from the 1 an
/// out-of-date package gets — a release script wants to tell "behind" from "I
/// could not find out".
#[test]
fn update_check_exits_two_when_a_package_cannot_be_reached() {
    let s = Scratch::new("update-unreachable");
    let files = library("uikit");
    s.publish("uikit", &as_files(&files));
    let proj = s.project(&[]);
    assert!(
        s.saule(&proj, &["install", "acme@uikit:v1"])
            .status
            .success()
    );

    // The receipt still points at it, but the repository is gone.
    std::fs::remove_dir_all(s.path("repos/uikit")).expect("remove the repository");

    let out = s.saule(&proj, &["update", "--check"]);
    assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
    assert!(stdout(&out).contains("unknown"), "{}", stdout(&out));
}

/// Updating outside a project has no `dependencies:` to read or rewrite.
#[test]
fn update_outside_a_project_says_so() {
    let s = Scratch::new("update-no-project");
    let out = s.saule(&s.root.clone(), &["update"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("not inside a Saule project"),
        "{}",
        stderr(&out)
    );
}

// ─── what packages need (#75) ───────────────────────────────────────────────

/// A library that imports another, and lists it in its own config.
fn needing(name: &str, needs: &str, entry: &str) -> Vec<(&'static str, String)> {
    vec![
        (
            "saule.config",
            format!(
                "name: \"{name}\"\nkind: \"library\"\nsrc_dirs: [\"src\"]\n\
                 dependencies: [\"{entry}\"]\n"
            ),
        ),
        (
            "src/init.sau",
            format!(
                "from \"{needs}\" import who\nexport fn both() -> string\n  \
                 return \"{name}+\" .. who()\nend\n"
            ),
        ),
    ]
}

/// A new commit in `repo`, saying `says`, tagged `tag`.
fn tag_again(s: &Scratch, repo: &str, says: &str, tag: &str) {
    let dir = s.path(&format!("repos/{repo}"));
    s.write(
        &format!("repos/{repo}/src/init.sau"),
        &format!("export fn who() -> string\n  return \"{says}\"\nend\n"),
    );
    git(&dir, &["add", "-A"]);
    git(
        &dir,
        &[
            "-c",
            "user.email=t@e.com",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            says,
        ],
    );
    git(&dir, &["tag", tag]);
}

#[test]
fn a_package_brings_what_it_depends_on() {
    let s = Scratch::new("transitive");
    s.publish("numsol", &as_files(&library("numsol")));
    s.publish(
        "zenith",
        &as_files(&needing("zenith", "numsol", "acme@numsol:v1")),
    );
    let proj = s.project(&["acme@zenith:v1"]);

    let out = s.saule(&proj, &["install"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("2 installed"), "{}", stdout(&out));
    let lock = s.read("proj/saule.lock");
    assert!(lock.contains("github.com/acme/numsol v1 "), "{lock}");
    assert!(lock.contains("github.com/acme/zenith v1 "), "{lock}");

    s.main_is("from \"zenith\" import both", "println(both())");
    let run = s.saule(&proj, &["run"]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(stdout(&run), "zenith+numsol\n");

    // Removing it takes what only it needed out of the lock too.
    assert!(s.saule(&proj, &["remove", "zenith"]).status.success());
    assert!(!s.path("proj/saule.lock").exists() || !s.read("proj/saule.lock").contains("numsol"));
}

#[test]
fn installing_one_package_installs_what_it_needs() {
    let s = Scratch::new("transitive-one");
    s.publish("numsol", &as_files(&library("numsol")));
    s.publish(
        "zenith",
        &as_files(&needing("zenith", "numsol", "acme@numsol:v1")),
    );
    let proj = s.project(&[]);

    let out = s.saule(&proj, &["install", "acme@zenith:v1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(s.path("home/packages/github.com/acme/numsol/v1").is_dir());
    let config = s.read("proj/saule.config");
    assert!(
        !config.contains("numsol"),
        "only what was asked is recorded: {config}"
    );
    assert!(s.read("proj/saule.lock").contains("acme/numsol"));
}

#[test]
fn the_highest_version_anything_asks_for_is_installed() {
    let s = Scratch::new("transitive-highest");
    s.publish("numsol", &as_files(&library("numsol")));
    tag_again(&s, "numsol", "numsol two", "v2");
    s.publish(
        "zenith",
        &as_files(&needing("zenith", "numsol", "acme@numsol:v2")),
    );
    let proj = s.project(&["acme@numsol:v1", "acme@zenith:v1"]);

    let out = s.saule(&proj, &["install"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("raised    acme/numsol v1 -> v2, for acme/zenith"),
        "{}",
        stdout(&out)
    );
    assert!(
        s.read("proj/saule.lock")
            .contains("github.com/acme/numsol v2 ")
    );
    s.main_is("from \"zenith\" import both", "println(both())");
    assert_eq!(stdout(&s.saule(&proj, &["run"])), "zenith+numsol two\n");

    // And again: nothing is fetched back and forth.
    let again = s.saule(&proj, &["install"]);
    assert!(
        stdout(&again).contains("0 installed, 2 already present"),
        "{}",
        stdout(&again)
    );
}

#[test]
fn a_path_inside_a_fetched_package_is_an_error_that_names_it() {
    let s = Scratch::new("transitive-path");
    s.publish(
        "zenith",
        &as_files(&needing("zenith", "numsol", "../numsol")),
    );
    let proj = s.project(&["acme@zenith:v1"]);

    let out = s.saule(&proj, &["install"]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("package `acme/zenith` depends on `../numsol`"),
        "{err}"
    );
}

#[test]
fn a_folder_dependency_brings_the_packages_it_lists() {
    let s = Scratch::new("transitive-folder");
    s.publish("numsol", &as_files(&library("numsol")));
    for (rel, body) in needing("zenith", "numsol", "acme@numsol:v1") {
        s.write(&format!("zenith/{rel}"), &body);
    }
    let proj = s.project(&["../zenith"]);

    let out = s.saule(&proj, &["install"]);
    assert!(out.status.success(), "{}", stderr(&out));
    s.main_is("from \"zenith\" import both", "println(both())");
    assert_eq!(stdout(&s.saule(&proj, &["run"])), "zenith+numsol\n");
}

#[test]
fn two_packages_of_one_name_are_told_apart_with_as() {
    let s = Scratch::new("transitive-as");
    s.publish("json-a", &as_files(&library("json")));
    s.publish("json-b", &as_files(&library("json")));
    let proj = s.project(&[]);

    assert!(
        s.saule(&proj, &["install", "acme@json-a:v1"])
            .status
            .success()
    );
    let clash = s.saule(&proj, &["install", "acme@json-b:v1"]);
    assert!(clash.status.success(), "{}", stderr(&clash));
    assert!(
        stderr(&clash).contains("both imported as `json`"),
        "{}",
        stderr(&clash)
    );

    let out = s.saule(&proj, &["install", "acme@json-b:v1", "--as", "jsonb"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("from \"jsonb\" import *"),
        "{}",
        stdout(&out)
    );
    assert!(!stderr(&out).contains("both imported"), "{}", stderr(&out));
    let config = s.read("proj/saule.config");
    assert!(
        config.contains("aliases: [\"acme@json-b=jsonb\"]"),
        "{config}"
    );

    s.main_is(
        "from \"json\" import who\nfrom \"jsonb\" import who as other",
        "println(who() .. \" \" .. other())",
    );
    let run = s.saule(&proj, &["run"]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(stdout(&run), "json json\n");
}
