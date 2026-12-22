//! `saule install` for a whole dependency graph (#75): what the project
//! lists, and then what each of those lists, until nothing new is asked for.
//!
//! A package is installed once, at one version, however many projects in
//! the graph ask for it. There are no version ranges: an entry's version is
//! the least it will take, so the highest version anything asks for is the
//! one installed, and `saule.lock` records it with every other package of
//! the graph. Installing a package can show it needs another at a higher
//! version than was installed already; that one is installed again, and so
//! on until every package is at the version it was settled on.
//!
//! A folder on this machine (a path entry) is not installed, but what its
//! own `saule.config` lists is, its paths taken from its own folder. A
//! fetched package may list only packages: a path in one is a folder on
//! its author's computer.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use saule_project::Config;
use saule_project::home::{self, ReceiptKind};
use saule_project::spec::{Dependency, PackageSpec};

use super::lock::Lock;

/// What installing a graph came to.
pub(super) struct Settled {
    /// Packages fetched (one installed again at a higher version counts
    /// again).
    pub(super) installed: usize,
    pub(super) present: usize,
    /// Every package of the graph, at the version it was settled on.
    pub(super) packages: Vec<PackageSpec>,
}

/// One `dependencies:` entry still to be followed.
struct Want {
    /// The folder of the project that lists it, where a path starts from.
    base: PathBuf,
    raw: String,
    /// The package that lists it, if a package does.
    package: Option<PackageSpec>,
}

/// What identifies a package whatever version it is at.
fn key(spec: &PackageSpec) -> String {
    format!("{}/{}/{}", spec.host.domain(), spec.owner, spec.repo)
}

/// Install `entries` (listed by the project at `root`) and everything they
/// need. `lock` gives the commit of each package it pins, and is told the
/// commit of each one installed. `offline`, each must be installed at its
/// pinned commit already.
pub(super) fn install_graph(
    root: &Path,
    entries: &[String],
    lock: &mut Lock,
    offline: bool,
) -> Result<Settled, String> {
    let mut queue: VecDeque<Want> = entries
        .iter()
        .map(|raw| Want {
            base: root.to_path_buf(),
            raw: raw.clone(),
            package: None,
        })
        .collect();
    let mut chosen: BTreeMap<String, PackageSpec> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    // The version each package is installed at, once it is.
    let mut done: BTreeMap<String, String> = BTreeMap::new();
    let mut folders: HashSet<PathBuf> = HashSet::new();
    let mut settled = Settled {
        installed: 0,
        present: 0,
        packages: Vec::new(),
    };

    loop {
        while let Some(want) = queue.pop_front() {
            match Dependency::parse(&want.raw)? {
                Dependency::Path(path) => {
                    if let Some(package) = &want.package {
                        return Err(format!(
                            "package `{}` depends on `{path}`, a folder on its author's \
                             computer: a package can depend only on packages (`owner@repo`)",
                            package.slug()
                        ));
                    }
                    for (dir, raw) in folder_needs(&want.base, &path, &mut folders) {
                        queue.push_back(Want {
                            base: dir,
                            raw,
                            package: None,
                        });
                    }
                }
                Dependency::Package(spec) => {
                    choose(&mut chosen, &mut order, spec, want.package.as_ref(), lock)
                }
            }
        }

        let pending: Vec<String> = order
            .iter()
            .filter(|k| {
                let wanted = chosen[*k].reference.as_ref();
                match (done.get(*k), wanted) {
                    (None, _) => true,
                    (Some(have), Some(wanted)) => have != wanted,
                    (Some(_), None) => false,
                }
            })
            .cloned()
            .collect();
        if pending.is_empty() {
            break;
        }
        for k in pending {
            let spec = chosen[&k].clone();
            let (receipt, fetched) = super::ensure(&spec, lock, offline)?;
            if fetched {
                settled.installed += 1;
            } else {
                settled.present += 1;
            }
            // Settled on what was installed: a package asked for at no
            // version is at the newest, and asking for an older one later
            // does not take it back.
            let at = receipt.reference.clone();
            done.insert(k.clone(), at.clone());
            if let Some(spec) = chosen.get_mut(&k) {
                spec.reference = Some(at.clone());
            }
            if matches!(receipt.kind, ReceiptKind::Source) {
                let dir = home::source_package_path(&spec, &at);
                for raw in Config::read_in(&dir)
                    .map(|c| c.dependencies)
                    .unwrap_or_default()
                {
                    queue.push_back(Want {
                        base: dir.clone(),
                        raw,
                        package: Some(spec.clone()),
                    });
                }
            }
        }
    }

    settled.packages = order.iter().map(|k| chosen[k].clone()).collect();
    Ok(settled)
}

/// Take `spec` into `chosen`: the first time it is asked for, at the
/// version asked or the higher one `saule.lock` settled on last time (so a
/// package raised by something further down is not first installed lower
/// again); after that, raised to `spec`'s version where that is higher.
fn choose(
    chosen: &mut BTreeMap<String, PackageSpec>,
    order: &mut Vec<String>,
    spec: PackageSpec,
    by: Option<&PackageSpec>,
    lock: &Lock,
) {
    let k = key(&spec);
    let Some(have) = chosen.get(&k) else {
        let spec = match lock.get(&spec) {
            Some(l)
                if spec
                    .reference
                    .as_ref()
                    .is_some_and(|r| higher(&l.reference, r)) =>
            {
                PackageSpec {
                    reference: Some(l.reference.clone()),
                    ..spec
                }
            }
            _ => spec,
        };
        chosen.insert(k.clone(), spec);
        order.push(k);
        return;
    };
    let Some(wanted) = &spec.reference else {
        return;
    };
    if have.reference.as_ref().is_none_or(|h| higher(wanted, h)) {
        let by = by
            .map(|p| format!(", for {}", p.slug()))
            .unwrap_or_default();
        println!(
            "  raised    {} {} -> {wanted}{by}",
            spec.slug(),
            have.reference.as_deref().unwrap_or("newest")
        );
        chosen.insert(k, spec);
    }
}

/// Whether version `a` is above `b`.
fn higher(a: &str, b: &str) -> bool {
    saule_version::compare(a, b) == Ordering::Greater
}

/// What the project in folder `path` (from `base`) lists, each with the
/// folder its paths start from; nothing for a folder already followed, or
/// one that is not there (running says so, with the import that needs it).
fn folder_needs(
    base: &Path,
    path: &str,
    followed: &mut HashSet<PathBuf>,
) -> Vec<(PathBuf, String)> {
    let expanded = saule_project::expand_tilde(path);
    let dir = if expanded.is_absolute() {
        expanded
    } else {
        base.join(expanded)
    };
    let Ok(dir) = dir.canonicalize() else {
        return Vec::new();
    };
    if !followed.insert(dir.clone()) {
        return Vec::new();
    }
    Config::read_in(&dir)
        .map(|c| c.dependencies)
        .unwrap_or_default()
        .into_iter()
        .map(|raw| (dir.clone(), raw))
        .collect()
}

/// Every package the project at `root`, listing `entries`, needs as things
/// are installed now: what `saule.lock` keeps after one of them is removed.
pub(super) fn installed_packages(root: &Path, entries: &[String]) -> Vec<PackageSpec> {
    let mut queue: VecDeque<(PathBuf, String)> = entries
        .iter()
        .map(|raw| (root.to_path_buf(), raw.clone()))
        .collect();
    let mut folders: HashSet<PathBuf> = HashSet::new();
    let mut found: Vec<PackageSpec> = Vec::new();
    while let Some((base, raw)) = queue.pop_front() {
        match Dependency::parse(&raw) {
            Ok(Dependency::Path(path)) => queue.extend(folder_needs(&base, &path, &mut folders)),
            Ok(Dependency::Package(spec)) => {
                if found.iter().any(|f| f.same_package(&spec)) {
                    continue;
                }
                if let Some(receipt) = home::Receipt::read(&spec)
                    && matches!(receipt.kind, ReceiptKind::Source)
                {
                    let dir = home::source_package_path(&spec, &receipt.reference);
                    for raw in Config::read_in(&dir)
                        .map(|c| c.dependencies)
                        .unwrap_or_default()
                    {
                        queue.push_back((dir.clone(), raw));
                    }
                }
                found.push(spec);
            }
            Err(_) => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(raw: &str) -> PackageSpec {
        Dependency::parse(raw)
            .unwrap()
            .as_package()
            .unwrap()
            .clone()
    }

    #[test]
    fn the_highest_version_asked_for_wins() {
        let lock = Lock::default();
        let mut chosen = BTreeMap::new();
        let mut order = Vec::new();
        choose(
            &mut chosen,
            &mut order,
            spec("acme@numsol:v1.2"),
            None,
            &lock,
        );
        choose(
            &mut chosen,
            &mut order,
            spec("acme@numsol:v1.10"),
            None,
            &lock,
        );
        choose(
            &mut chosen,
            &mut order,
            spec("acme@numsol:v1.4"),
            None,
            &lock,
        );
        choose(&mut chosen, &mut order, spec("acme@numsol"), None, &lock);
        assert_eq!(order.len(), 1);
        assert_eq!(chosen[&order[0]].reference.as_deref(), Some("v1.10"));
    }

    #[test]
    fn a_version_asked_for_wins_over_none_and_none_takes_nothing_back() {
        let lock = Lock::default();
        let mut chosen = BTreeMap::new();
        let mut order = Vec::new();
        choose(&mut chosen, &mut order, spec("acme@numsol"), None, &lock);
        assert_eq!(chosen[&order[0]].reference, None);
        choose(&mut chosen, &mut order, spec("acme@numsol:v2"), None, &lock);
        assert_eq!(chosen[&order[0]].reference.as_deref(), Some("v2"));
    }
}
