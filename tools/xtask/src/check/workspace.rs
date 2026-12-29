use super::XTASK_MANIFEST;
use crate::cargo;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    env,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(crate) struct WorkspacePackages {
    pub(super) members: HashMap<PathBuf, String>,
    dependents: HashMap<String, BTreeSet<String>>,
}

impl WorkspacePackages {
    fn read(&mut self, manifest: &str) -> Result<()> {
        let output = cargo()?
            .args([
                "metadata",
                "--offline",
                "--no-deps",
                "--format-version",
                "1",
                "--manifest-path",
                manifest,
            ])
            .output()?;
        ensure!(
            output.status.success(),
            "无法读取 Cargo 工作区 {manifest}。\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let metadata: Value = serde_json::from_slice(&output.stdout)?;
        let root = env::current_dir()?;
        for package in metadata["packages"]
            .as_array()
            .context("缺少工作区包列表")?
        {
            let name = package["name"].as_str().context("缺少 Cargo 包名")?;
            let path = package["manifest_path"]
                .as_str()
                .context("缺少 Cargo 清单路径")?;
            let relative = Path::new(path).strip_prefix(&root)?;
            self.members.insert(relative.to_owned(), name.to_owned());
            for dependency in package["dependencies"]
                .as_array()
                .context("缺少 Cargo 依赖列表")?
            {
                if dependency["path"]
                    .as_str()
                    .is_some_and(|p| Path::new(p).starts_with(&root))
                {
                    let target = dependency["name"].as_str().context("缺少 Cargo 依赖名")?;
                    self.dependents
                        .entry(target.into())
                        .or_default()
                        .insert(name.into());
                }
            }
        }
        Ok(())
    }

    fn include_tools(&mut self) -> Result<()> {
        self.read(XTASK_MANIFEST)?;
        self.read(crate::gui::MANIFEST)
    }

    pub(super) fn local_changes(&self, file: &str) -> Result<Option<BTreeSet<String>>> {
        let before = String::from_utf8(crate::git(&["show", &format!("HEAD:{file}")])?)?;
        let after = std::fs::read_to_string(file)?.replace("\r\n", "\n");
        Ok(if file == "Cargo.toml" {
            self.added_members(&before, &after)
        } else {
            self.lock_changes(&before, &after)
        })
    }

    // 仅识别本仓库逐行列出的新增成员。移除成员、修改共享配置等仍检查整个工作区。
    fn added_members(&self, before: &str, after: &str) -> Option<BTreeSet<String>> {
        fn split(text: &str) -> Option<(&str, BTreeSet<&str>, &str)> {
            let (prefix, rest) = text.split_once("\nmembers = [\n")?;
            let (members, suffix) = rest.split_once("\n]")?;
            Some((prefix, members.lines().collect(), suffix))
        }
        let (head, old, tail) = split(before)?;
        let (prefix, new, suffix) = split(after)?;
        if head != prefix || tail != suffix || !old.is_subset(&new) {
            return None;
        }
        new.difference(&old)
            .map(|line| {
                let dir = line.trim().strip_prefix('"')?.strip_suffix("\",")?;
                self.members
                    .get(&Path::new(dir).join("Cargo.toml"))
                    .cloned()
            })
            .collect()
    }

    // 锁文件只改本地包的依赖列表时可按包检查。外部包的版本、特性统一等可能波及多个成员。
    fn lock_changes(&self, before: &str, after: &str) -> Option<BTreeSet<String>> {
        let mut old = before.split("\n[[package]]\n");
        let mut new = after.split("\n[[package]]\n");
        if old.next() != new.next() {
            return None;
        }
        let old = old.collect::<BTreeSet<_>>();
        let new = new.collect::<BTreeSet<_>>();
        old.symmetric_difference(&new)
            .map(|entry| {
                if entry.lines().any(|line| line.starts_with("source = ")) {
                    return None;
                }
                let name = entry
                    .lines()
                    .next()?
                    .strip_prefix("name = \"")?
                    .strip_suffix('"')?;
                self.members
                    .values()
                    .find(|member| *member == name)
                    .cloned()
            })
            .collect()
    }

    pub(crate) fn primary() -> Result<Self> {
        let mut workspace = Self::default();
        workspace.read("Cargo.toml")?;
        Ok(workspace)
    }

    pub(super) fn load(cache: &mut Option<Self>) -> Result<&mut Self> {
        if let Some(packages) = cache {
            return Ok(packages);
        }
        Ok(cache.insert(Self::primary()?))
    }

    pub(super) fn direct_dependents(
        &mut self,
        selected: &mut BTreeSet<String>,
        whole_workspace: bool,
    ) -> Result<BTreeSet<String>> {
        if whole_workspace {
            selected.extend(self.members.values().cloned());
        }
        self.include_tools()?;
        let mut dependents = BTreeSet::new();
        for package in &*selected {
            if let Some(callers) = self.dependents.get(package) {
                dependents.extend(callers.difference(selected).cloned());
            }
        }
        Ok(dependents)
    }

    pub(crate) fn all() -> Result<Self> {
        let mut workspace = Self::primary()?;
        workspace.include_tools()?;
        Ok(workspace)
    }

    pub(crate) fn owner(&self, file: &str) -> Option<&str> {
        if super::contract_input(Path::new(file)) {
            return Some("dtnext-contract");
        }
        Path::new(file).ancestors().skip(1).find_map(|dir| {
            self.members
                .get(&dir.join("Cargo.toml"))
                .map(String::as_str)
        })
    }

    pub(crate) fn dependency_counts(&self) -> BTreeMap<&str, (usize, usize)> {
        let mut counts = BTreeMap::new();
        for package in self.members.values() {
            let mut seen = BTreeSet::from([package]);
            let mut pending = vec![package];
            while let Some(name) = pending.pop() {
                if let Some(callers) = self.dependents.get(name) {
                    pending.extend(callers.iter().filter(|caller| seen.insert(caller)));
                }
            }
            let direct = self.dependents.get(package).map_or(0, BTreeSet::len);
            counts.insert(package.as_str(), (seen.len() - 1, direct));
        }
        counts
    }
}
