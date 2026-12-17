//! Local-only resource preferences and recoverable catalog edits.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt as _;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::backend;
use super::Release;

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Registry {
    pub root: Option<PathBuf>,
    libraries: BTreeMap<PathBuf, Library>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Library {
    pub selected: Option<String>,
    names: BTreeMap<String, String>,
    deleted: BTreeSet<String>,
}

impl Library {
    pub(crate) fn hidden_groups(&self, rows: &[Release]) -> BTreeSet<String> {
        rows.iter()
            .filter(|r| self.deleted.contains(&r.id))
            .map(|r| r.group.clone())
            .collect()
    }

    pub(crate) fn name<'a>(&'a self, group: &str, rows: &[Release]) -> Option<&'a str> {
        self.names
            .get(group)
            .or_else(|| {
                rows.iter()
                    .filter(|row| row.group == group)
                    .find_map(|row| self.names.get(&row.id))
            })
            .map(String::as_str)
    }

    pub(crate) fn rename(&mut self, release: &Release, rows: &[Release], name: &str) -> Result<()> {
        let name = name.trim();
        ensure!(
            !name.chars().any(char::is_control) && name.chars().count() <= 64,
            "名称最多 64 个字符且不能包含控制字符"
        );
        for row in rows.iter().filter(|row| row.group == release.group) {
            self.names.remove(&row.id);
        }
        self.names.remove(&release.group);
        if !name.is_empty() {
            self.names.insert(release.group.clone(), name.to_owned());
        }
        Ok(())
    }

    pub(crate) fn hide(&mut self, release: &Release, rows: &[Release]) {
        for row in rows.iter().filter(|row| row.group == release.group) {
            self.deleted.insert(row.id.clone());
            if self.selected.as_ref() == Some(&row.id) {
                self.selected = None;
            }
        }
    }

    pub(crate) fn restore(&mut self, release: &Release, rows: &[Release]) {
        for row in rows.iter().filter(|row| row.group == release.group) {
            self.deleted.remove(&row.id);
        }
    }
}

impl Registry {
    pub(crate) fn known_roots(&self) -> impl Iterator<Item = &Path> {
        self.root.as_deref().into_iter().chain(self.libraries.keys().map(PathBuf::as_path))
    }

    pub(crate) fn load(repo: &Path) -> Result<Self> {
        let path = repo.join("run/native-gpui/resource-library.json");
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            result => ensure!(
                result?.is_file() && path.canonicalize()? == path,
                "资源清单必须是仓库内的普通文件"
            ),
        }
        Ok(
            serde_json::from_value(backend::read_json(&path, 1024 * 1024)?)
                .context("资源清单格式错误，未覆盖原文件")?,
        )
    }

    pub(crate) fn library(&self, root: &Path) -> Library {
        self.libraries.get(root).cloned().unwrap_or_default()
    }

    pub(crate) fn edit(
        &mut self,
        repo: &Path,
        root: &Path,
        edit: impl FnOnce(&mut Library) -> Result<()>,
    ) -> Result<()> {
        let dir = backend::subdirs(repo, &["run", "native-gpui"])?;
        ensure!(
            dir == repo.join("run/native-gpui"),
            "资源清单目录指向其他位置"
        );
        let path = dir.join("resource-library.lock");
        if let Ok(meta) = path.symlink_metadata() {
            ensure!(
                meta.is_file() && path.canonicalize()? == path,
                "资源清单锁指向其他位置"
            );
        }
        let mut lock = OpenOptions::new();
        lock.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        lock.share_mode(0);
        let _guard = lock.open(path).context("另一个窗口正在保存资源库")?;
        let mut next = Self::load(repo)?;
        next.root = Some(root.to_owned());
        edit(next.libraries.entry(root.to_owned()).or_default())?;
        let bytes = serde_json::to_vec_pretty(&next)?;
        ensure!(bytes.len() <= 1024 * 1024, "本机资源清单过大");
        let target = dir.join("resource-library.json");
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let tmp = dir.join(format!(
            "resource-library-{}-{stamp}.tmp",
            std::process::id()
        ));
        let mut file = OpenOptions::new().create_new(true).write(true).open(&tmp)?;
        let wrote = file.write_all(&bytes).and_then(|_| file.sync_all());
        drop(file);
        if let Err(error) = wrote.and_then(|_| fs::rename(&tmp, &target)) {
            let _ = fs::remove_file(&tmp);
            return Err(error).context("保存本机资源选择失败");
        }
        *self = next;
        Ok(())
    }
}
