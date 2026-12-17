//! 历史槽属于原内容包和入口。发现时只读已提交的时钟，选择后再由服务端核对期次。
use std::{collections::BTreeMap, fs, path::{Path, PathBuf}};

use anyhow::{Context as _, Result, ensure};
use dtnext_data::manifest::PackageManifest;
use gpui::Context;
use redb::{ReadOnlyDatabase, ReadableDatabase, TableDefinition};

use super::{Activity, HistoryPage, Phase, actions::read_catalog};
use crate::{Desktop, Field, backend, catalog::resources, history_key, launch_path, launch_value};

#[derive(Clone)]
pub(super) struct Package {
    pub(super) path: PathBuf,
    pub(super) label: String,
}

#[derive(Clone)]
pub(super) struct Slot {
    pub(super) root: PathBuf,
    pub(super) standalone: bool,
    pub(super) hash: String,
    pub(super) activity: String,
    pub(super) name: String,
    pub(super) time: Result<i64, String>,
    pub(super) package: Option<Package>,
}

impl Slot {
    pub(super) fn source(&self) -> &'static str {
        if !launch_value("HISTORYROOT").is_empty() {
            "指定目录"
        } else if self.standalone {
            "独立历史入口"
        } else {
            "原桌面入口"
        }
    }

    fn open(&self, repo: &Path) -> Result<Activity> {
        let package = self.package.as_ref().context("请先补回原内容包")?;
        let report = read_catalog(repo, &package.path)?;
        ensure!(report.content_hash == self.hash, "原内容包已变化，请刷新存档列表");
        let row = report.activities.into_iter().find(|row| row.id == self.activity)
            .context("原包未列出这个已结束的活动期次")?;
        let clock = self.time.as_ref().map_err(|reason| anyhow::anyhow!("{reason}"))?;
        ensure!((row.start..=row.reward_end).contains(clock), "原存档时钟已超出该期的作战或领奖时段");
        Ok(row)
    }
}

#[derive(Default)]
pub(super) struct SavedSlots {
    pub(super) rows: Vec<Slot>,
    pub(super) opened: Option<(Slot, Activity)>,
    pub(super) needs_refresh: bool,
    pub(super) loading: bool,
    pub(super) error: Option<String>,
}

impl HistoryPage {
    pub(super) fn restored_slot(&self) -> Option<&Slot> {
        self.saved.as_ref()?.opened.as_ref().map(|(slot, _)| slot)
    }
}

fn directories(root: &Path, prefix: &str, valid: fn(&str) -> bool) -> Result<Vec<(String, PathBuf)>> {
    let mut rows = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|s| s.strip_prefix(prefix)).filter(|s| valid(s)) else {
            continue;
        };
        let path = entry.path();
        if entry.file_type()?.is_dir() && path.canonicalize().is_ok_and(|actual| actual == path) {
            rows.push((id.to_owned(), path));
        }
    }
    Ok(rows)
}

fn read_clock(dir: &Path) -> Result<i64> {
    let path = dir.join("config.redb");
    ensure!(path.canonicalize()? == path, "存档时钟路径无效");
    let db = ReadOnlyDatabase::open(path)?;
    let tx = db.begin_read()?;
    let table = tx.open_table(TableDefinition::<&str, &[u8]>::new("config"))?;
    let value = table.get("history/frozen_time")?.context("缺少漫游时钟")?;
    let time = std::str::from_utf8(value.value())?.parse::<i64>()?;
    ensure!(time > 0, "无效的漫游时钟");
    Ok(time)
}

impl SavedSlots {
    fn scan_root(&mut self, root: &Path, standalone: bool) -> Result<()> {
        if !root.try_exists()? {
            return Ok(());
        }
        ensure!(root.canonicalize()? == root, "存档根目录不能指向其他位置");
        for (hash, package) in directories(root, "", backend::hex64)? {
            for (activity, edition) in directories(&package, "act-", history_key)? {
                for (name, dir) in directories(&edition, "slot-", history_key)? {
                    self.rows.push(Slot {
                        root: root.to_owned(),
                        standalone,
                        hash: hash.clone(),
                        activity: activity.clone(),
                        name,
                        time: read_clock(&dir).map_err(|_| "无法读取时钟，请检查该槽是否正在运行或已损坏".to_owned()),
                        package: None,
                    });
                }
            }
        }
        Ok(())
    }

    fn match_packages(&mut self, repo: &Path, releases: Vec<resources::Release>) {
        let mut packages = BTreeMap::new();
        let mut register = |path: PathBuf, label: String| {
            let manifest = path.join("manifest.json");
            if path.canonicalize().is_ok_and(|p| p == path)
                && manifest.canonicalize().is_ok_and(|p| p == manifest)
                && let Ok(data) = PackageManifest::load(&path)
                && backend::hex64(&data.content_hash)
            {
                packages.entry(data.content_hash).or_insert(Package { path, label });
            }
        };
        if let Ok(Some(path)) = launch_path("PACKAGE") {
            register(path, "指定内容包".to_owned());
        }
        for release in releases {
            register(release.package, format!("{} · {}", release.client, release.assets));
        }
        for hash in self.rows.iter().map(|row| &row.hash).collect::<std::collections::BTreeSet<_>>() {
            register(repo.join("data/pkg").join(hash), "独立内容包".to_owned());
        }
        for slot in &mut self.rows {
            slot.package = packages.get(&slot.hash).cloned();
        }
    }
}

impl Desktop {
    pub(super) fn load_history_slots(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.history.saved.as_ref().is_some_and(|v| v.loading) {
            return;
        }
        let roots = if launch_value("HISTORYROOT").is_empty() {
            vec![false, true]
        } else {
            vec![self.history.standalone]
        }.into_iter().map(|standalone| (standalone, self.history_root(standalone))).collect::<Vec<_>>();
        let repo = self.repo.clone();
        let registry = self.resources.registry.clone();
        let library = self.value(Field::ReleaseRoot, cx);
        let selected = self.release().ok().map(|r| r.id.clone());
        self.history.slot_generation += 1;
        let generation = self.history.slot_generation;
        self.history.saved = Some(SavedSlots { loading: true, ..Default::default() });
        self.history.flow.clear();
        self.search_select.close();
        let task = cx.background_executor().spawn(async move {
            let mut saved = SavedSlots::default();
            for (standalone, root) in roots {
                if let Err(error) = root.and_then(|path| saved.scan_root(&path, standalone)) {
                    saved.error = Some(format!("存档目录读取不完整，请检查路径和访问权限。{error}"));
                }
            }
            if !saved.rows.is_empty() {
                saved.rows.sort_by(|a, b| (&a.hash, &a.activity, &a.name, a.standalone)
                    .cmp(&(&b.hash, &b.activity, &b.name, b.standalone)));
                // 用户补回发布后只刷新历史槽候选，不改变本机服务选择，也不使用回收区的发布。
                let releases = backend::local(&library).and_then(|root| {
                    let mut list = resources::releases(&root)?.all;
                    let hidden = registry.library(&root).hidden_groups(&list);
                    list.retain(|row| !hidden.contains(&row.group));
                    list.sort_by_key(|row| Some(&row.id) != selected.as_ref());
                    Ok(list)
                }).unwrap_or_default();
                saved.match_packages(&repo, releases);
            }
            saved
        });
        cx.spawn(async move |weak, cx| {
            let saved = task.await;
            let _ = weak.update(cx, |ui, cx| {
                if ui.history.slot_generation == generation && ui.history.saved.as_ref().is_some_and(|s| s.loading) {
                    ui.history.saved = Some(saved);
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn open_history_slot(&mut self, slot: Slot, cx: &mut Context<Self>) {
        let Some(saved) = &mut self.history.saved else { return };
        if self.tasks.busy() || saved.loading {
            return;
        }
        saved.loading = true;
        saved.error = None;
        self.history.slot_generation += 1;
        let generation = self.history.slot_generation;
        let repo = self.repo.clone();
        let task = cx.background_executor().spawn(async move {
            let result = slot.open(&repo);
            (slot, result)
        });
        cx.spawn(async move |weak, cx| {
            let (slot, result) = task.await;
            let _ = weak.update(cx, |ui, cx| {
                if ui.history.slot_generation != generation { return; }
                let Some(saved) = &mut ui.history.saved else { return };
                saved.loading = false;
                match result {
                    Ok(row) => {
                        saved.opened = Some((slot, row));
                        ui.history.phase = Phase::Resume;
                        ui.history.advanced = false;
                        ui.history.flow.clear();
                    }
                    Err(error) => saved.error = Some(format!("无法选回原包。{error:#}")),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
