#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use redb::{ReadOnlyDatabase, ReadableDatabase, ReadableTableMetadata, TableDefinition};
use serde::{Deserialize, Serialize};

const MAX_CATALOG_BYTES: u64 = 128 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Template {
    Normal,
    Maxed,
}

impl Template {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Normal => "普通",
            Self::Maxed => "满配测试",
        }
    }
    pub(crate) fn maxed(self) -> bool {
        self == Self::Maxed
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Slot {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) template: Template,
    #[serde(default)]
    pub(crate) removed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_played: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    chapter: Option<String>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub(crate) trial: Option<Trial>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    official_origins: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    imported: BTreeMap<String, i64>,
}

#[derive(Clone,Serialize,Deserialize)]
pub(crate) struct Trial {
    pub(crate) source:String,
    pub(crate) backup:String,
    pub(crate) checksum:String,
    pub(crate) package:String,
    #[serde(default)]
    pub(crate) viewed:bool,
}
impl Slot {
    pub(crate) fn short_id(&self) -> &str {
        self.id.get(self.id.len().saturating_sub(6)..).unwrap_or(&self.id)
    }

    pub(crate) fn summary(&self) -> String {
        let origin = if self.trial.is_some() { "测试恢复副本".to_owned() } else { self.official_origin("1").map(|uid|
            format!("官服副本 {}", crate::pages::official::masked_uid(uid))
        ).unwrap_or_else(|| "本机".into()) };
        let at = self.last_played.and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
            .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|| "暂无记录".into());
        let chapter = self.chapter.as_deref().unwrap_or("待同步");
        format!("{} · {origin} · 主线 {chapter} · 上次使用 {at} · #{}", self.template.label(), self.short_id())
    }

    pub(crate) fn named_summary(&self) -> String {
        format!("「{}」 · {}", self.name, self.summary())
    }

    pub(crate) fn imported_at(&self, uid: &str) -> Option<i64> {
        self.imported.get(uid).copied()
    }

    pub(crate) fn official_origin(&self, uid: &str) -> Option<&str> {
        self.official_origins.get(uid).map(String::as_str)
    }

    pub(crate) fn local_maxed_display_source(&self) -> bool {
        self.template.maxed() && !self.removed && self.trial.is_none()
            && self.official_origins.is_empty() && self.imported.is_empty()
    }

    pub(crate) fn legacy(&self) -> bool {
        matches!(self.id.as_str(), "normal" | "maxed")
    }
    pub(crate) fn work_dir(&self, repo: &Path) -> PathBuf {
        repo.join("run/native-gpui/service/shared").join(&self.id)
    }
    pub(crate) fn snapshot_path(&self, repo: &Path) -> PathBuf {
        self.work_dir(repo).join(if self.template.maxed() {
            "accounts/players/shard-0/state.redb"
        } else {
            "state/logs/shard-0/state.redb"
        })
    }

    pub(crate) fn ensure_not_hosted(&self, repo: &Path) -> Result<()> {
        let host = self.work_dir(repo).join("host.lock");
        if host.try_exists()? {
            ensure!(host.canonicalize()? == host && host.is_file(), "托管锁路径异常");
            let mut opts = OpenOptions::new();
            opts.read(true);
            #[cfg(windows)]
            opts.share_mode(0);
            let file = opts.open(host).context("此档仍在托管中，请在服务页接回后正常停服")?;
            file.try_lock().context("此档仍有服务占用")?;
        }
        Ok(())
    }

    fn idle_lease(&self, repo: &Path) -> Result<Option<fs::File>> {
        self.ensure_not_hosted(repo)?;
        let lock_path = self.work_dir(repo).join("launcher.lock");
        if !lock_path.try_exists()? {
            return Ok(None);
        }
        ensure!(lock_path.canonicalize()? == lock_path, "存档锁指向其他位置");
        let mut lock = OpenOptions::new();
        lock.read(true);
        #[cfg(windows)]
        lock.share_mode(0);
        let file = lock.open(lock_path).context("此存档正在另一窗口运行，不能移入回收区")?;
        Ok(Some(file))
    }
}

fn is_legacy_snapshot(path: &Path) -> Result<bool> {
    for marker in [
        path.with_extension("redb.format"),
        path.with_extension("redb.format.new"),
    ] {
        if !matches!(marker.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
            return Ok(false);
        }
    }
    if path.canonicalize()? != path {
        return Ok(false);
    }
    let db = ReadOnlyDatabase::open(path)?;
    let tx = db.begin_read()?;
    let meta = tx.open_table(TableDefinition::<&str, &[u8]>::new("shard_meta"))?;
    if meta.get("player_store_format")?.is_some() {
        return Ok(false);
    }
    tx.open_table(TableDefinition::<&str, &[u8]>::new("aux"))?;
    tx.open_table(TableDefinition::<&str, &[u8]>::new("parts"))?;
    let players = tx.open_table(TableDefinition::<&str, &[u8]>::new("player_meta"))?;
    // A v2 initialization interrupted before writing its marker can have empty tables.
    // Only recycle a store with evidence that it had already committed player state.
    let has_snapshot = meta.get("snapshot_seq")?.is_some_and(|row| row.value().len() == 8);
    Ok(has_snapshot || !players.is_empty()?)
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Profiles {
    revision: u64,
    selected: String,
    pub(crate) slots: Vec<Slot>,
}

impl Profiles {
    pub(crate) fn defaults(maxed: bool) -> Self {
        Self {
            revision: 0,
            selected: if maxed { "maxed" } else { "normal" }.into(),
            slots: [
                (Template::Normal, "normal", "普通档"),
                (Template::Maxed, "maxed", "满配测试档"),
            ]
            .into_iter()
            .map(|(template, id, name)| Slot {
                id: id.into(),
                name: name.into(),
                template,
                removed: false,
                last_played: None,
                chapter: None,
                trial: None,
                official_origins: Default::default(), imported: BTreeMap::new(),
            })
            .collect(),
        }
    }

    pub(crate) fn active(&self) -> &Slot {
        self.slots
            .iter()
            .find(|slot| slot.id == self.selected && !slot.removed)
            .expect("active save validated")
    }

    fn valid_name(name: &str) -> bool {
        !name.trim().is_empty()
            && name == name.trim()
            && name.chars().count() <= 32
            && !name.chars().any(char::is_control)
    }

    fn valid(&self) -> bool {
        let mut ids = std::collections::HashSet::new();
        self.slots.len() <= 128
            && self
                .slots
                .iter()
                .any(|s| s.id == self.selected && !s.removed)
            && self.slots.iter().all(|s| {
                let valid_id = match s.id.as_str() {
                    "normal" => s.template == Template::Normal,
                    "maxed" => s.template == Template::Maxed,
                    id => id.strip_prefix("slot-").is_some_and(|key| {
                        key.len() == 16
                            && key
                                .bytes()
                                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                    }),
                };
                valid_id
                    && ids.insert(&s.id)
                    && Self::valid_name(&s.name)
                    && s.chapter.as_deref().is_none_or(Self::valid_name)
                    && s.last_played.is_none_or(|t| chrono::DateTime::from_timestamp(t, 0).is_some())
                    && s.trial.as_ref().is_none_or(|v| v.source.len()<=21 && v.backup.len()<=37
                        && crate::backend::hex64(&v.checksum) && crate::backend::hex64(&v.package))
                    && s.imported.iter().all(|(uid, at)| s.official_origins.contains_key(uid)
                        && *at > 0 && chrono::DateTime::from_timestamp(*at, 0).is_some())
                    && s.official_origins.len() <= 128
                    && s.official_origins.iter().all(|(local, source)| {
                        local.len() <= 64
                            && crate::history_key(local)
                            && crate::pages::official::official_uid(source)
                    })
            })
            && ids.contains(&"normal".to_owned())
            && ids.contains(&"maxed".to_owned())
    }

    pub(crate) fn load(repo: &Path, maxed: bool) -> Result<Self> {
        let path = repo.join("run/native-gpui/save-library.json");
        let file = match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::defaults(maxed)),
            other => other?,
        };
        ensure!(
            file.is_file() && file.len() <= MAX_CATALOG_BYTES && path.canonicalize()? == path,
            "存档库目录指向外部或目录清单格式无效"
        );
        let data: Self = dtnext_json::from_slice(&fs::read(path)?)?;
        ensure!(data.valid(), "存档库清单无效；未覆盖原清单");
        Ok(data)
    }

    pub(crate) fn catalog_lock(repo: &Path) -> Result<std::fs::File> {
        let root = crate::backend::subdirs(repo, &["run", "native-gpui"])?;
        ensure!(root == repo.join("run/native-gpui"), "存档库目录指向外部");
        let path = root.join("save-library.lock");
        if path.try_exists()? {
            ensure!(
                path.canonicalize()? == path && path.is_file(),
                "存档库锁指向其他位置"
            );
        }
        let mut lock = OpenOptions::new();
        lock.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        lock.share_mode(0);
        lock.open(path).context("其他窗口正在操作存档库")
    }

    pub(crate) fn update(
        &mut self,
        repo: &Path,
        action: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let _lease = Self::catalog_lock(repo)?;
        self.update_locked(repo, action)
    }

    fn update_locked(
        &mut self,
        repo: &Path,
        action: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let root = repo.join("run/native-gpui");
        ensure!(
            Self::load(repo, false)?.revision == self.revision,
            "另一个窗口修改了存档库，请重新打开应用"
        );
        let mut next = self.clone();
        next.revision = self.revision.checked_add(1).context("存档库修订超限")?;
        action(&mut next)?;
        ensure!(next.valid(), "存档名称或清单无效");
        let target = root.join("save-library.json");
        let tmp = root.join(format!(
            "save-library-{}-{}.tmp",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        let bytes = serde_json::to_vec_pretty(&next)?;
        ensure!(
            bytes.len() as u64 <= MAX_CATALOG_BYTES,
            "存档库清单超过大小上限"
        );
        let mut file = OpenOptions::new().create_new(true).write(true).open(&tmp)?;
        let result = file.write_all(&bytes).and_then(|_| file.sync_all());
        drop(file);
        let result = result.and_then(|_| fs::rename(&tmp, &target));
        if let Err(error) = result {
            let _ = fs::remove_file(&tmp);
            return Err(error).context("无法保存存档库清单");
        }
        *self = next;
        Ok(())
    }

    pub(crate) fn recycle_legacy(&mut self, repo: &Path) -> Result<usize> {
        let mut candidates = self.slots.iter()
            .filter(|slot| !slot.removed)
            .filter_map(|slot| {
                let path = slot.snapshot_path(repo);
                (path.is_file() && !path.with_extension("redb.format").exists()).then_some((slot, path))
            })
            .peekable();
        if candidates.peek().is_none() {
            return Ok(0);
        }
        let _catalog_lease = Self::catalog_lock(repo)?;
        let retired: BTreeMap<_, _> = candidates.filter_map(|(slot, path)| {
            let lease = slot.idle_lease(repo).ok()?;
            matches!(is_legacy_snapshot(&path), Ok(true)).then(|| (slot.id.clone(), lease))
        }).collect();
        if retired.is_empty() {
            return Ok(0);
        }

        self.update_locked(repo, |next| {
            let template = next.active().template;
            for slot in &mut next.slots {
                if retired.contains_key(&slot.id) {
                    slot.removed = true;
                }
            }
            if retired.contains_key(&next.selected) {
                if let Some(slot) = next.slots.iter().find(|slot| !slot.removed && slot.template == template) {
                    next.selected = slot.id.clone();
                } else {
                    next.create(repo, template)?;
                }
            }
            Ok(())
        })?;
        Ok(retired.len())
    }

    pub(crate) fn set_official_origin(
        &mut self,
        profile: &str,
        uid: &str,
        source: Option<&str>,
    ) -> Result<()> {
        let slot = self
            .slots
            .iter_mut()
            .find(|slot| slot.id == profile && !slot.removed)
            .context("本机存档已不在清单内")?;
        if let Some(source) = source {
            slot.official_origins.insert(uid.to_owned(), source.to_owned());
            slot.imported.insert(uid.to_owned(), chrono::Utc::now().timestamp());
        } else {
            slot.official_origins.remove(uid);
            slot.imported.remove(uid);
        }
        Ok(())
    }

    /// Record only evidence for the selected local player. Merely switching slots
    /// or viewing a template is never a play event. Changes stay in the catalog.
    pub(crate) fn record_progress(&mut self, repo: &Path, stage: Option<&str>, played: bool) -> Result<()> {
        let now = chrono::Local::now().timestamp();
        let stage = stage.filter(|s| Self::valid_name(s));
        let played = played && self.active().last_played.is_none_or(|t| now.saturating_sub(t) >= 60);
        if !played && stage.is_none_or(|s| self.active().chapter.as_deref() == Some(s)) {
            return Ok(());
        }
        self.update(repo, |next| {
            let target = next.slots.iter_mut().find(|s| s.id == next.selected && !s.removed)
                .context("存档已变更")?;
            if let Some(stage) = stage { target.chapter = Some(stage.to_owned()); }
            if played { target.last_played = Some(now); }
            Ok(())
        })
    }

    pub(crate) fn select(&mut self, id: &str) -> Result<()> {
        ensure!(
            self.slots.iter().any(|s| s.id == id && !s.removed),
            "该存档不在列表中"
        );
        self.selected = id.into();
        Ok(())
    }

    pub(crate) fn revision(&self) -> u64 { self.revision }

    /// A detached stage may outlive an aborted receipt. Such a directory must
    /// never be reused, but must not permanently consume the next revision.
    pub(crate) fn fresh_slot_id(&self, repo: &Path) -> Result<String> {
        use std::hash::BuildHasher as _;
        ensure!(self.slots.len() < 128, "存档库已满");
        self.revision.checked_add(1).context("存档库修订超限")?;
        let root = repo.join("run/native-gpui/service/shared");
        let seed = std::collections::hash_map::RandomState::new();
        for attempt in 0..32u32 {
            let suffix = seed.hash_one((self.revision, std::process::id(), attempt));
            let id = format!("slot-{suffix:016x}");
            if self.slots.iter().any(|s| s.id == id) { continue; }
            match root.join(&id).symlink_metadata() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(id),
                Err(e) => return Err(e.into()),
                Ok(_) => continue,
            }
        }
        anyhow::bail!("无法取得空闲存档目录，未覆盖已有内容")
    }

    pub(crate) fn add_trial(&mut self, id:&str, receipt:&serde_json::Value) -> Result<()> {
        ensure!(id.strip_prefix("slot-").is_some_and(|v| v.len() == 16 &&
            v.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())) &&
            !self.slots.iter().any(|s| s.id == id) && self.active().id == receipt["source"]
            && id == receipt["copy"], "原档选择或副本编号已变更");
        let field=|key:&str| receipt[key].as_str().map(str::to_owned).context("缺少副本来源");
        let trial=Trial { source:field("source")?,backup:field("backup")?,
            checksum:field("checksum")?,package:field("package")?,viewed:false };
        self.slots.push(Slot { id:id.to_owned(),name:format!("恢复副本 · {}", &id[id.len()-6..]),
            template:Template::Normal,removed:false,last_played:None,chapter:None,trial:Some(trial),
            official_origins:Default::default(), imported: BTreeMap::new() });
        Ok(())
    }

    pub(crate) fn reviewed(&self, backup:&str, checksum:&str, package:&str) -> bool {
        self.slots.iter().any(|slot| !slot.removed && slot.trial.as_ref().is_some_and(|t|
            t.viewed && t.source==self.selected && t.backup==format!("live-{backup}")
            && t.checksum==checksum && t.package==package))
    }

    pub(crate) fn mark_trial_read(&mut self, repo:&Path) -> Result<()> {
        if self.active().trial.as_ref().is_none_or(|t|t.viewed) { return Ok(()); }
        self.update(repo,|next| {
            let slot=next.slots.iter_mut().find(|s|s.id==next.selected).context("副本已不在目录")?;
            slot.trial.as_mut().context("来源已变更")?.viewed=true;
            Ok(())
        })
    }

    pub(crate) fn create(&mut self, repo: &Path, template: Template) -> Result<()> {
        ensure!(self.slots.len() < 128, "存档库已达到 128 个条目");
        let slot = Slot {
            id: self.fresh_slot_id(repo)?,
            name: format!("{}档 {}", template.label(), self.slots.len() + 1),
            template,
            removed: false,
            last_played: None,
            chapter: None,
            trial: None,
            official_origins: Default::default(), imported: BTreeMap::new(),
        };
        ensure!(
            !slot.work_dir(repo).try_exists()?,
            "同名存档目录已经存在，未覆盖"
        );
        self.selected = slot.id.clone();
        self.slots.push(slot);
        Ok(())
    }

    pub(crate) fn rename_active(&mut self, name: &str) -> Result<()> {
        let name = name.trim();
        ensure!(Self::valid_name(name), "请输入 1–32 个字符的存档名");
        self.slots
            .iter_mut()
            .find(|s| s.id == self.selected)
            .unwrap()
            .name = name.into();
        Ok(())
    }

    pub(crate) fn trash_active(&mut self, repo: &Path) -> Result<()> {
        let next = self
            .slots
            .iter()
            .find(|s| !s.removed && s.id != self.selected)
            .context("请至少保留一个可用存档")?
            .id
            .clone();
        let _slot_lease = self.active().idle_lease(repo)?;
        self.slots
            .iter_mut()
            .find(|s| s.id == self.selected)
            .unwrap()
            .removed = true;
        self.selected = next;
        Ok(())
    }

    pub(crate) fn restore(&mut self, id: &str) -> Result<()> {
        let slot = self
            .slots
            .iter_mut()
            .find(|s| s.id == id && s.removed)
            .context("回收区没有此存档")?;
        slot.removed = false;
        self.selected = id.into();
        Ok(())
    }
}
