mod resources;

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::backend;
pub(crate) use resources::{acquire, import, select_release, verify};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Slot {
    pub id: String,
    pub name: String,
    pub template: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chapter: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Release {
    pub id: String,
    pub version: String,
    pub client: String,
    pub package: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Library {
    pub slots: Vec<Slot>,
    pub selected_slot: Option<String>,
    pub releases: Vec<Release>,
    pub selected_release: Option<String>,
    pub root: PathBuf,
    pub schemas: Option<PathBuf>,
}

pub fn load(repo: &Path) -> Result<Library> {
    let saves: Saves = SAVES.read(repo)?;
    saves.validate()?;
    let mut library = Library {
        selected_slot: (!saves.selected.is_empty()).then_some(saves.selected),
        slots: saves
            .slots
            .into_iter()
            .filter(|s| !s.removed)
            .map(|s| s.slot)
            .collect(),
        ..Library::default()
    };
    resources::scan(repo, &mut library)?;
    Ok(library)
}

struct Catalog {
    name: &'static str,
    limit: u64,
}

impl Catalog {
    fn path(&self, repo: &Path) -> PathBuf {
        repo.join("run/native-gpui").join(self.name)
    }

    fn read<T: Default + DeserializeOwned>(&self, repo: &Path) -> Result<T> {
        let path = self.path(repo);
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(T::default()),
            meta => ensure!(
                meta?.is_file() && path.canonicalize()? == path,
                "清单路径异常"
            ),
        }
        serde_json::from_slice(&backend::read_limit(&path, self.limit)?)
            .with_context(|| format!("无法解析 {}", self.name))
    }

    fn update<T: Default + DeserializeOwned + Serialize>(
        &self,
        repo: &Path,
        edit: impl FnOnce(&mut T) -> Result<()>,
    ) -> Result<()> {
        let dir = backend::subdirs(repo, &["run", "native-gpui"])?;
        ensure!(dir == repo.join("run/native-gpui"), "清单目录指向其他位置");
        let path = self.path(repo);
        let lock = path.with_extension("lock");
        if let Ok(meta) = lock.symlink_metadata() {
            ensure!(
                meta.is_file() && lock.canonicalize()? == lock,
                "清单锁路径异常"
            );
        }
        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
        let _guard = options.open(lock).context("其他窗口正在修改清单")?;
        #[cfg(not(windows))]
        _guard.try_lock().context("其他窗口正在修改清单")?;
        let mut catalog = self.read(repo)?;
        edit(&mut catalog)?;
        let bytes = serde_json::to_vec_pretty(&catalog)?;
        ensure!(bytes.len() as u64 <= self.limit, "清单超过大小上限");
        crate::native::atomic(&path, &bytes)
    }
}

const SAVES: Catalog = Catalog {
    name: "save-library.json",
    limit: 128 * 1024,
};

#[derive(Default, Deserialize, Serialize)]
struct Saves {
    revision: u64,
    selected: String,
    slots: Vec<Entry>,
}

#[derive(Deserialize, Serialize)]
struct Entry {
    #[serde(flatten)]
    slot: Slot,
    #[serde(default)]
    removed: bool,
    // 保留上次游玩时间、导入来源和恢复副本等不参与列表展示的数据。
    #[serde(flatten)]
    metadata: BTreeMap<String, serde_json::Value>,
}

impl Saves {
    fn validate(&self) -> Result<()> {
        ensure!(self.slots.len() <= 128, "存档库已达到 128 个条目");
        let mut ids = HashSet::new();
        for Entry { slot, .. } in &self.slots {
            let id = &slot.id;
            ensure!(
                matches!(slot.template.as_str(), "normal" | "maxed")
                    && (id == &slot.template
                        || id.strip_prefix("slot-").is_some_and(|s| {
                            s.len() == 16
                                && s.bytes()
                                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                        }))
                    && ids.insert(id),
                "存档编号或模板无效"
            );
            let name = &slot.name;
            ensure!(
                name.trim() == name
                    && (1..=32).contains(&name.chars().count())
                    && !name.chars().any(char::is_control),
                "请输入 1–32 个字符的存档名"
            );
        }
        ensure!(
            self.slots
                .iter()
                .any(|s| !s.removed && s.slot.id == self.selected)
                || (self.selected.is_empty() && self.slots.iter().all(|s| s.removed)),
            "当前存档不在列表中"
        );
        Ok(())
    }

    fn edit(repo: &Path, edit: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        SAVES.update(repo, |saves: &mut Self| {
            saves.revision = saves.revision.checked_add(1).context("存档库修订超限")?;
            edit(saves)?;
            saves.validate()
        })
    }
}

pub fn select_slot(repo: &Path, id: &str) -> Result<()> {
    Saves::edit(repo, |saves| {
        saves.selected = id.into();
        Ok(())
    })
}

pub fn trial_package(repo: &Path, id: &str) -> Result<Option<String>> {
    let saves: Saves = SAVES.read(repo)?;
    let entry = saves
        .slots
        .iter()
        .find(|s| !s.removed && s.slot.id == id)
        .context("该存档不在列表中")?;
    entry
        .metadata
        .get("trial")
        .filter(|value| !value.is_null())
        .map(|trial| {
            trial["package"]
                .as_str()
                .filter(|v| backend::hex64(v))
                .map(str::to_owned)
                .context("恢复副本缺少有效的内容包指纹")
        })
        .transpose()
}

pub fn create_slot(repo: &Path, name: &str, maxed: bool) -> Result<()> {
    Saves::edit(repo, |saves| {
        let id = format!("slot-{:016x}", uuid::Uuid::new_v4().as_u128() as u64);
        let path = repo.join("run/native-gpui/service/shared").join(&id);
        ensure!(!path.try_exists()?, "存档目录已存在，未覆盖");
        saves.selected = id.clone();
        saves.slots.push(Entry {
            slot: Slot {
                id,
                name: name.trim().into(),
                template: if maxed { "maxed" } else { "normal" }.into(),
                chapter: None,
            },
            removed: false,
            metadata: BTreeMap::new(),
        });
        Ok(())
    })
}

pub fn rename_slot(repo: &Path, id: &str, name: &str) -> Result<()> {
    Saves::edit(repo, |saves| {
        let entry = saves
            .slots
            .iter_mut()
            .find(|s| !s.removed && s.slot.id == id)
            .context("该存档不在列表中")?;
        entry.slot.name = name.trim().into();
        Ok(())
    })
}
