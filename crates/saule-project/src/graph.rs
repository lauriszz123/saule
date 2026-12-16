//! Every project a project's imports can reach: its `dependencies:`, and
//! theirs, and so on (#75).
//!
//! A library that depends on another brings it along. Its user lists the
//! library alone, and `import numsol` inside `zenith` finds `numsol` because
//! `zenith`'s own `saule.config` names it. The graph is walked breadth
//! first, so a project's own entries are reached before anything they
//! bring in:
//!
//! * A package (`owner@repo`) is the one copy installed for it, whichever
//!   version each project asked for: `saule install` settles on the highest
//!   and installs that, so there is only ever one to find here.
//! * A path is resolved from the folder of the project that lists it. Only
//!   a project on this machine may list one: in a fetched package it is a
//!   folder on its author's computer, and an error.
//! * Every project is named by its own `name:`, or by an `aliases:` entry
//!   (`owner@repo=name`) in any config of the graph, the project's own
//!   first. Two projects reached under one name are an error, unless only
//!   one of them is the project's own entry: a project's own entry stands in for
//!   anything of that name further down, which is how a library being
//!   worked on in a sibling folder replaces the published one.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::info::Dependency;
use crate::spec::{self, PackageSpec};

/// One `dependencies:` entry still to be followed.
struct Want {
    /// The folder of the project that lists it, where a path starts from.
    base: PathBuf,
    raw: String,
    /// The fetched package that lists it, if a package does.
    package: Option<PackageSpec>,
    /// Listed by the project itself, not by one of its dependencies.
    direct: bool,
}

/// A project reached, before it is named.
struct Reached {
    own_name: String,
    root: PathBuf,
    src_dirs: Vec<PathBuf>,
    package: Option<PackageSpec>,
    direct: bool,
}

/// Every project `config` (at `project_root`) reaches, named as imports
/// see them. `strict` fails on the first entry that cannot be resolved,
/// as a run wants; otherwise such an entry is left out, as an editor wants,
/// so the rest of the workspace still resolves.
pub fn resolve_graph(
    project_root: &Path,
    config: &Config,
    strict: bool,
) -> Result<Vec<Dependency>, String> {
    let mut aliases: Vec<(PackageSpec, String)> = config
        .aliases
        .iter()
        .filter_map(|raw| spec::parse_alias(raw))
        .collect();
    let mut queue: VecDeque<Want> = config
        .dependencies
        .iter()
        .map(|raw| Want {
            base: project_root.to_path_buf(),
            raw: raw.clone(),
            package: None,
            direct: true,
        })
        .collect();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut reached: Vec<Reached> = Vec::new();

    while let Some(want) = queue.pop_front() {
        let found = match reach(&want) {
            Ok(found) => found,
            Err(why) if strict => return Err(why),
            Err(_) => continue,
        };
        // A compiled package: found by the loader's own scan, nothing here.
        let Some((root, package)) = found else {
            continue;
        };
        if !seen.insert(root.clone()) {
            continue;
        }
        let config_path = root.join(crate::CONFIG_FILE);
        let dep_config = match Config::read(&config_path) {
            Ok(c) => c,
            Err(e) if strict => {
                return Err(format!(
                    "dependency `{}` at `{}` has no readable `{}`: {e}",
                    want.raw,
                    root.display(),
                    crate::CONFIG_FILE
                ));
            }
            Err(_) => continue,
        };
        aliases.extend(
            dep_config
                .aliases
                .iter()
                .filter_map(|raw| spec::parse_alias(raw)),
        );
        // What a package lists is a package's; what a folder on this
        // machine lists is listed on this machine.
        let lister = package.clone();
        for raw in &dep_config.dependencies {
            queue.push_back(Want {
                base: root.clone(),
                raw: raw.clone(),
                package: lister.clone(),
                direct: false,
            });
        }
        reached.push(Reached {
            own_name: dep_config.name_or_dir(&root),
            src_dirs: crate::src_dirs_or_default(&root, &dep_config),
            root,
            package,
            direct: want.direct,
        });
    }

    let mut out: Vec<Dependency> = Vec::new();
    let mut direct: Vec<bool> = Vec::new();
    for r in reached {
        let name = r
            .package
            .as_ref()
            .and_then(|p| aliases.iter().find(|(a, _)| a.same_package(p)))
            .map(|(_, name)| name.clone())
            .unwrap_or(r.own_name);
        if let Some(at) = out.iter().position(|d| d.name == name) {
            if direct[at] && !r.direct {
                // The project's own entry stands in for it.
                continue;
            }
            if strict {
                return Err(format!(
                    "two dependencies are both imported as `{name}`: `{}` and `{}`.\n  \
                     Give one of them another name: `saule install <owner>@<repo> --as <name>`",
                    out[at].root.display(),
                    r.root.display()
                ));
            }
            continue;
        }
        out.push(Dependency {
            name,
            root: r.root,
            src_dirs: r.src_dirs,
        });
        direct.push(r.direct);
    }
    Ok(out)
}

/// Where `want` is, and the package it is if it is one. `None` for a
/// compiled package.
fn reach(want: &Want) -> Result<Option<(PathBuf, Option<PackageSpec>)>, String> {
    match spec::Dependency::parse(&want.raw)? {
        spec::Dependency::Path(path) => {
            if let Some(package) = &want.package {
                return Err(format!(
                    "package `{}` depends on `{path}`, a folder on its author's computer: \
                     a package can depend only on packages (`owner@repo`)",
                    package.slug()
                ));
            }
            let expanded = crate::expand_tilde(&path);
            let root = if expanded.is_absolute() {
                expanded
            } else {
                want.base.join(expanded)
            };
            let root = root
                .canonicalize()
                .map_err(|e| format!("dependency `{}`: {e}", want.raw))?;
            Ok(Some((root, None)))
        }
        spec::Dependency::Package(spec) => {
            let needed_by = match &want.package {
                Some(by) => format!(" (needed by `{}`)", by.slug()),
                None if !want.direct => format!(" (needed by `{}`)", want.base.display()),
                None => String::new(),
            };
            let Some(receipt) = crate::home::Receipt::read(&spec) else {
                let run = if want.direct {
                    format!("saule install {}", spec.to_entry())
                } else {
                    "saule install".to_string()
                };
                return Err(format!(
                    "package `{}`{needed_by} is not installed — run `{run}`",
                    spec.slug()
                ));
            };
            match receipt.kind {
                crate::home::ReceiptKind::Native { .. } => Ok(None),
                crate::home::ReceiptKind::Source => {
                    let root = crate::home::source_package_path(&spec, &receipt.reference);
                    if !root.is_dir() {
                        return Err(format!(
                            "package `{}`{needed_by} is recorded as installed but `{}` is \
                             missing — run `saule install`",
                            spec.slug(),
                            root.display()
                        ));
                    }
                    Ok(Some((root, Some(spec))))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Scratch;

    fn names(deps: &[Dependency]) -> Vec<&str> {
        deps.iter().map(|d| d.name.as_str()).collect()
    }

    fn library(s: &Scratch, dir: &str, name: &str, deps: &[&str]) {
        let list: Vec<String> = deps.iter().map(|d| format!("\"{d}\"")).collect();
        s.write(
            &format!("{dir}/saule.config"),
            &format!("name: \"{name}\"\ndependencies: [{}]\n", list.join(", ")),
        );
    }

    #[test]
    fn a_dependency_brings_its_own_from_its_own_folder() {
        let s = Scratch::new("graph-chain");
        library(&s, "libs/zenith", "zenith", &["../numsol"]);
        library(&s, "libs/numsol", "numsol", &["deep"]);
        library(&s, "libs/numsol/deep", "deep", &[]);
        let config = Config::parse("dependencies: [\"libs/zenith\"]");

        let deps = resolve_graph(&s.root(), &config, true).expect("resolve");
        assert_eq!(names(&deps), ["zenith", "numsol", "deep"]);
        assert_eq!(deps[1].root, s.canonical("libs/numsol"));
    }

    #[test]
    fn a_project_reached_twice_is_listed_once() {
        let s = Scratch::new("graph-diamond");
        library(&s, "a", "a", &["../shared"]);
        library(&s, "b", "b", &["../shared"]);
        library(&s, "shared", "shared", &[]);
        let config = Config::parse("dependencies: [\"a\", \"b\"]");
        let deps = resolve_graph(&s.root(), &config, true).expect("resolve");
        assert_eq!(names(&deps), ["a", "b", "shared"]);
    }

    #[test]
    fn two_dependencies_of_one_name_are_an_error_that_says_what_to_do() {
        let s = Scratch::new("graph-clash");
        library(&s, "a", "a", &["../one/json"]);
        library(&s, "b", "b", &["../two/json"]);
        library(&s, "one/json", "json", &[]);
        library(&s, "two/json", "json", &[]);
        let config = Config::parse("dependencies: [\"a\", \"b\"]");

        let err = resolve_graph(&s.root(), &config, true).unwrap_err();
        assert!(err.contains("both imported as `json`"), "{err}");
        assert!(err.contains("--as <name>"), "{err}");
        // An editor still gets the rest, and the first `json`.
        let lenient = resolve_graph(&s.root(), &config, false).unwrap();
        assert_eq!(names(&lenient), ["a", "b", "json"]);
    }

    #[test]
    fn two_of_the_projects_own_entries_of_one_name_are_an_error_too() {
        let s = Scratch::new("graph-clash-direct");
        library(&s, "one/json", "json", &[]);
        library(&s, "two/json", "json", &[]);
        let config = Config::parse("dependencies: [\"one/json\", \"two/json\"]");
        let err = resolve_graph(&s.root(), &config, true).unwrap_err();
        assert!(err.contains("both imported as `json`"), "{err}");
    }

    #[test]
    fn the_projects_own_entry_stands_in_for_one_further_down() {
        let s = Scratch::new("graph-stand-in");
        library(&s, "zenith", "zenith", &["../published/numsol"]);
        library(&s, "published/numsol", "numsol", &[]);
        library(&s, "work/numsol", "numsol", &[]);
        let config = Config::parse("dependencies: [\"zenith\", \"work/numsol\"]");

        let deps = resolve_graph(&s.root(), &config, true).expect("resolve");
        assert_eq!(names(&deps), ["zenith", "numsol"]);
        assert_eq!(deps[1].root, s.canonical("work/numsol"));
    }

    #[test]
    fn a_missing_dependency_further_down_fails_a_run_not_an_editor() {
        let s = Scratch::new("graph-missing");
        library(&s, "a", "a", &["../gone"]);
        let config = Config::parse("dependencies: [\"a\"]");
        assert!(resolve_graph(&s.root(), &config, true).is_err());
        assert_eq!(
            names(&resolve_graph(&s.root(), &config, false).unwrap()),
            ["a"]
        );
    }
}
