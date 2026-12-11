//! Validate a package before publishing the exact commit that was checked.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use saule_project::{Config, spec::Dependency};
use serde_json::{Value, json};

use super::{config_path, fail};
use crate::cli::PublishArgs;

pub(crate) fn cmd_publish(args: PublishArgs) {
    if let Err(err) = publish(args) {
        fail(err);
    }
}

fn publish(args: PublishArgs) -> Result<(), String> {
    let cwd = std::env::current_dir().map_err(|e| format!("finding current directory: {e}"))?;
    let root = saule_project::find_root(&cwd)
        .ok_or("not inside a Saule project: no `saule.config` found")?;
    let root = root
        .canonicalize()
        .map_err(|e| format!("opening project: {e}"))?;
    let path = config_path(&root);
    let source =
        fs::read_to_string(&path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    let config = Config::parse(&source);
    let name = config
        .name
        .as_deref()
        .or(args.name.as_deref())
        .ok_or("missing `name` in saule.config; set it or run `saule publish <name>`")?;
    if !valid_name(name) {
        return Err(format!("`{name}` is not a valid package import name"));
    }
    if config.name.is_some()
        && args
            .name
            .as_deref()
            .is_some_and(|supplied| supplied != name)
    {
        return Err(format!("saule.config already names this package `{name}`"));
    }
    let version = config
        .version
        .as_deref()
        .ok_or("missing `version` in saule.config")?;
    let version = semver::Version::parse(version).map_err(|e| {
        format!("invalid package version `{version}`: expected SemVer (e.g. 1.2.0): {e}")
    })?;
    for dep in &config.dependencies {
        if matches!(Dependency::parse(dep)?, Dependency::Path(_)) {
            return Err(format!(
                "local path dependency `{dep}` cannot be published; use a package reference instead"
            ));
        }
    }

    let git_root = git(&root, &["rev-parse", "--show-toplevel"])?;
    if Path::new(git_root.trim()).canonicalize().ok().as_deref() != Some(root.as_path()) {
        return Err("saule.config must be at the Git repository root to publish".into());
    }
    ensure_clean(&root)?;
    if config.name.is_none() {
        if args.dry_run {
            return Err(format!(
                "saule.config is missing `name`; run `saule publish {name}` to set it, then commit the change"
            ));
        }
        if fs::symlink_metadata(&path)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink()
        {
            return Err("refusing to edit a symlinked saule.config".into());
        }
        fs::write(&path, format!("name: \"{name}\"\n{source}"))
            .map_err(|e| format!("writing {}: {e}", path.display()))?;
        println!(
            "Set `name: {name}` in saule.config. Commit the change, then run `saule publish` again."
        );
        return Ok(());
    }
    let branch = git(&root, &["symbolic-ref", "--quiet", "--short", "HEAD"])
        .map_err(|_| "publish requires a branch, not a detached HEAD")?;
    let remote = git(
        &root,
        &[
            "for-each-ref",
            "--format=%(upstream:remotename)",
            &format!("refs/heads/{}", branch.trim()),
        ],
    )?;
    let remote = remote.trim();
    if remote.is_empty() || remote == "." {
        return Err("the current branch needs an upstream on a GitHub remote".into());
    }
    let head = git(&root, &["rev-parse", "HEAD"])?;
    let head = head.trim();
    let urls = git(
        &root,
        &["remote", "get-url", "--push", "--all", "--", remote],
    )?;
    let mut urls = urls.lines();
    let url = urls.next().ok_or("the upstream remote has no push URL")?;
    if urls.next().is_some() {
        return Err("publish requires a remote with exactly one push URL".into());
    }
    let repo =
        github_repo(url).ok_or("the upstream push URL must point to a github.com repository")?;
    // Ask GitHub about the repository before Git touches the remote: for a
    // private or missing one, `git ls-remote` would stop at a credentials
    // prompt and say nothing about why.
    let token = if args.no_release {
        None
    } else {
        Some(release_token(&root)?)
    };
    let endpoint = format!("https://api.github.com/repos/{repo}");
    let metadata = github(&endpoint, token.as_deref(), None).map_err(|err| {
        if err.ends_with(": Not Found") {
            format!(
                "{repo} was not found on GitHub, or is not public; Saule packages must be publicly installable"
            )
        } else {
            err
        }
    })?;
    if metadata["private"].as_bool() != Some(false) {
        return Err(format!(
            "{repo} is not public; Saule packages must be publicly installable"
        ));
    }
    if token.is_some() && metadata["permissions"]["push"].as_bool() == Some(false) {
        return Err(format!(
            "the GitHub token does not have push access to {repo}"
        ));
    }

    let tag = format!("v{version}");
    let tag_ref = format!("refs/tags/{tag}");
    let duplicate =
        || format!("version {version} is already tagged; bump `version` in saule.config");
    if !git(&root, &["for-each-ref", "--format=%(refname)", "refs/tags"])?
        .lines()
        .all(|r| r != tag_ref)
    {
        return Err(duplicate());
    }
    if !git(&root, &["ls-remote", "--refs", "--", url, &tag_ref])?
        .trim()
        .is_empty()
    {
        return Err(duplicate());
    }

    for key in ["repo", "description", "license"] {
        if !source.lines().any(|line| {
            line.split_once(':').is_some_and(|(k, v)| {
                k.trim() == key && !v.trim().trim_matches(['\"', '\'']).is_empty()
            })
        }) {
            eprintln!("warning: saule.config has no `{key}` metadata");
        }
    }
    crate::check::cmd_check(Some(root.clone()), false, false);
    let files = git(&root, &["ls-files", "-z"])?;
    crate::fmt::warn_unformatted(
        files
            .split_terminator('\0')
            .map(|file| root.join(file))
            .filter(|path| saule_project::is_source_file(path)),
    );

    if args.dry_run {
        println!(
            "Validated {name} {version}. Would push {tag} to {repo}{}.",
            if args.no_release {
                ""
            } else {
                " and create a GitHub Release"
            }
        );
        return Ok(());
    }

    ensure_clean(&root)?;
    if git(&root, &["rev-parse", "HEAD"])?.trim() != head {
        return Err("HEAD changed during validation; run publish again".into());
    }
    git(
        &root,
        &[
            "tag",
            "-a",
            "-m",
            &format!("{name} {version}"),
            "--",
            &tag,
            head,
        ],
    )?;
    if let Err(err) = git(&root, &["push", "--no-follow-tags", "--", url, &tag_ref]) {
        return Err(format!(
            "{err}\nLocal tag `{tag}` was created. Check whether the remote accepted it before retrying or deleting it."
        ));
    }
    if let Some(token) = token {
        let payload = json!({"tag_name": tag, "name": tag});
        match github(
            &format!("{endpoint}/releases"),
            Some(&token),
            Some(&payload),
        ) {
            Ok(release) => println!(
                "Created release: {}",
                release["html_url"].as_str().unwrap_or(&tag)
            ),
            Err(err) => {
                return Err(format!(
                    "{err}\nTag `{tag}` was pushed to {repo}. Create the release manually; do not republish the tag.\nInstall: saule install {}",
                    repo.replace('/', "@")
                ));
            }
        }
    }
    println!(
        "Published {name} {version}.\nInstall: saule install {}",
        repo.replace('/', "@")
    );
    Ok(())
}

fn ensure_clean(root: &Path) -> Result<(), String> {
    if !git(
        root,
        &[
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
    )?
    .is_empty()
    {
        return Err(
            "working tree is not clean; commit or stash your changes before publishing".into(),
        );
    }
    Ok(())
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("running git {}: {e}", args[0]))?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args[0],
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn valid_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

fn github_repo(url: &str) -> Option<&str> {
    let slug = [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ]
    .iter()
    .find_map(|prefix| url.strip_prefix(prefix))?
    .trim_end_matches('/');
    let slug = slug.strip_suffix(".git").unwrap_or(slug);
    let (owner, repo) = slug.split_once('/')?;
    let safe = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    };
    (safe(owner) && safe(repo)).then_some(slug)
}

fn release_token(root: &Path) -> Result<String, String> {
    let token = std::env::var("GITHUB_TOKEN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            let out = Command::new("gh")
                .args(["auth", "token", "--hostname", "github.com"])
                .current_dir(root)
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()?;
            out.status
                .success()
                .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        })
        .ok_or("set GITHUB_TOKEN, sign in with `gh auth login`, or use --no-release")?;
    let token = token.trim();
    if token.is_empty()
        || !token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return Err("invalid GitHub token".into());
    }
    Ok(token.to_owned())
}

fn github(url: &str, token: Option<&str>, payload: Option<&Value>) -> Result<Value, String> {
    // Pass credentials through curl's stdin config, never through argv.
    let mut cmd = Command::new("curl");
    cmd.args([
        "-q",
        "--silent",
        "--show-error",
        "--fail-with-body",
        "--max-time",
        "30",
        "--header",
        "Accept: application/vnd.github+json",
        "--config",
        "-",
        "--url",
        url,
    ]);
    if let Some(payload) = payload {
        cmd.args([
            "--header",
            "Content-Type: application/json",
            "--data",
            &payload.to_string(),
        ]);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("running curl for GitHub: {e}"))?;
    if let Some(mut stdin) = child.stdin.take()
        && let Some(token) = token
        && let Err(err) = writeln!(stdin, "header = \"Authorization: Bearer {token}\"")
    {
        drop(stdin);
        let _ = child.wait();
        return Err(format!("passing credentials to curl: {err}"));
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("waiting for GitHub: {e}"))?;
    if !out.status.success() {
        let message = serde_json::from_slice::<Value>(&out.stdout)
            .ok()
            .and_then(|response| response["message"].as_str().map(str::to_owned));
        return Err(format!(
            "GitHub request failed for {url}: {}",
            message.unwrap_or_else(|| String::from_utf8_lossy(&out.stderr).trim().to_string())
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("reading GitHub response: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_supported_remote_urls() {
        for url in [
            "https://github.com/owner/my.lib.git",
            "git@github.com:owner/my.lib.git",
            "ssh://git@github.com/owner/my.lib",
        ] {
            assert_eq!(github_repo(url), Some("owner/my.lib"));
        }
        for url in [
            "https://github.com.evil/owner/repo",
            "https://github.com/owner/repo/extra",
            "https://github.com/owner/..",
            "https://github.com/owner/repo?query",
        ] {
            assert_eq!(github_repo(url), None);
        }
    }

    #[test]
    fn validates_import_names() {
        for name in ["numsol", "my-lib", "_name", "log2"] {
            assert!(valid_name(name));
        }
        for name in ["", "1log", "a/b", "a b", "-demo"] {
            assert!(!valid_name(name));
        }
    }
}
