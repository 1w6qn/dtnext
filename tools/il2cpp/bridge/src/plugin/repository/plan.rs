use super::store::{check_capacity, Packages, MAX_PACKAGES};
use anyhow::{bail, ensure, Context, Result};
use dtnext_plugins::repository::{
    self as repo, DependencyGraph, PackageVersion, Release, Verified,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Install,
    Update,
}

pub(super) struct Replacement<'a> {
    pub(super) release: &'a Release,
    pub(super) explicit: bool,
}

pub(super) struct InstallPlan<'a> {
    pub(super) downloads: Vec<Replacement<'a>>,
    pub(super) promoted: bool,
    pub(super) removed: Vec<String>,
}

pub(super) fn install<'a>(
    packages: &Packages,
    index: &'a Verified,
    id: &str,
    requested: Option<&str>,
    action: Action,
) -> Result<InstallPlan<'a>> {
    check_generation(packages, index)?;
    let version = target_version(packages, &index.index, id, requested, action)?;
    let mut resolver = Resolver {
        packages,
        index,
        selected: BTreeMap::new(),
        downloads: BTreeMap::new(),
    };
    resolver.resolve(id, version)?;

    let new_root = (action == Action::Install).then_some(id);
    let mut graph = installed_graph(packages);
    let mut downloads = Vec::new();
    for (name, release) in resolver.downloads {
        graph.insert(
            name,
            PackageVersion {
                version: &release.version,
                dependencies: &release.dependencies,
            },
        );
        downloads.push(Replacement {
            release,
            explicit: new_root == Some(name) || packages.get(name).is_some_and(|p| p.explicit),
        });
    }
    retain_required(&mut graph, packages, new_root);
    ensure!(
        graph.contains_key(id),
        "automatic plugin no longer has an installed dependant"
    );
    Ok(InstallPlan {
        downloads,
        promoted: new_root.is_some() && packages.contains_key(id),
        removed: validate_remaining(packages, &graph)?,
    })
}

fn check_generation(packages: &Packages, index: &Verified) -> Result<()> {
    for (id, old) in packages {
        if old.publisher == index.publisher {
            ensure!(
                index.index.generation > old.generation
                    || (index.index.generation == old.generation
                        && index.digest == old.index_sha256),
                "repository index replay or generation conflict with installed {id}"
            );
        }
    }
    Ok(())
}

fn target_version<'a>(
    packages: &'a Packages,
    index: &'a repo::Index,
    id: &str,
    requested: Option<&str>,
    action: Action,
) -> Result<&'a str> {
    let previous = packages.get(id);
    match (action, previous) {
        (Action::Update, None) => bail!("plugin is not installed: {id}"),
        (Action::Install, Some(old)) => {
            ensure!(!old.explicit, "plugin already installed; use update");
            let current = old.bundle.version();
            ensure!(
                requested.is_none_or(|v| v == current),
                "dependency is installed at {current}; install without --version to keep it, or use update"
            );
            Ok(current)
        }
        _ => {
            let release = index
                .release(id, requested)
                .context("plugin or version is not in the signed index")?;
            if let Some(old) = previous {
                ensure!(
                    repo::version(&release.version) > repo::version(old.bundle.version()),
                    "installed version is already as new or newer"
                );
            }
            Ok(&release.version)
        }
    }
}

struct Resolver<'store, 'index> {
    packages: &'store Packages,
    index: &'index Verified,
    selected: BTreeMap<&'store str, &'store str>,
    downloads: BTreeMap<&'index str, &'index Release>,
}

impl<'store, 'index: 'store> Resolver<'store, 'index> {
    fn resolve(&mut self, id: &'store str, version: &'store str) -> Result<()> {
        if let Some(&other) = self.selected.get(id) {
            ensure!(
                other == version,
                "conflicting exact versions for {id}: {other} and {version}"
            );
            return Ok(());
        }
        ensure!(
            self.selected.len() < MAX_PACKAGES,
            "too many plugin dependencies"
        );
        self.selected.insert(id, version);
        for (dep, required) in self.dependencies(id, version)? {
            self.resolve(dep, required)
                .with_context(|| format!("{id} {version} requires {dep} {required}"))?;
        }
        Ok(())
    }

    fn dependencies(&mut self, id: &str, version: &str) -> Result<&'store repo::Dependencies> {
        let release = self.index.index.release(id, Some(version));
        if let Some(old) = self.packages.get(id) {
            ensure!(
                old.publisher == self.index.publisher,
                "plugin publisher does not match installed publisher: {id}"
            );
            let current = old.bundle.version();
            if current == version {
                ensure!(
                    release.is_none_or(|r| r.sha256 == old.artifact_sha256),
                    "signed index changes the artifact for installed {id} {version}"
                );
                return Ok(old.bundle.dependencies());
            }
            ensure!(
                repo::version(version) > repo::version(current),
                "{id} requires {version}, but {current} is installed; automatic downgrade is not allowed"
            );
        }
        let release = release
            .with_context(|| format!("required {id} {version} is not in the signed index"))?;
        self.downloads.insert(&release.id, release);
        Ok(&release.dependencies)
    }
}

pub(super) fn uninstall(packages: &Packages, id: &str, cascade: bool) -> Result<Vec<String>> {
    ensure!(packages.contains_key(id), "plugin is not installed: {id}");
    let mut graph = installed_graph(packages);
    let mut pending = vec![id];
    while let Some(removed) = pending.pop() {
        if graph.remove(removed).is_none() {
            continue;
        }
        for (&other, node) in &graph {
            if node.dependencies.contains_key(removed) {
                ensure!(
                    cascade,
                    "cannot uninstall {id}: required by {other}; use --cascade to remove dependants too"
                );
                pending.push(other);
            }
        }
    }
    retain_required(&mut graph, packages, None);
    validate_remaining(packages, &graph)
}

fn installed_graph(packages: &Packages) -> DependencyGraph<'_> {
    packages
        .iter()
        .map(|(id, p)| {
            let node = PackageVersion {
                version: p.bundle.version(),
                dependencies: p.bundle.dependencies(),
            };
            (id.as_str(), node)
        })
        .collect()
}

fn retain_required<'a>(
    graph: &mut DependencyGraph<'a>,
    packages: &'a Packages,
    new_root: Option<&'a str>,
) {
    let mut pending: Vec<_> = packages
        .iter()
        .filter(|(_, p)| p.explicit)
        .map(|(id, _)| id.as_str())
        .chain(new_root)
        .collect();
    let mut live = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if live.insert(id) {
            if let Some(node) = graph.get(id) {
                pending.extend(node.dependencies.keys().map(String::as_str));
            }
        }
    }
    graph.retain(|id, _| live.contains(*id));
}

fn validate_remaining(packages: &Packages, graph: &DependencyGraph<'_>) -> Result<Vec<String>> {
    check_capacity(graph.len())?;
    repo::validate_graph(graph).map_err(anyhow::Error::msg)?;
    Ok(packages
        .keys()
        .filter(|id| !graph.contains_key(id.as_str()))
        .cloned()
        .collect())
}
