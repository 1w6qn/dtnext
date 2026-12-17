//! Conservative references for the recycle preview. Store only observed
//! identities from accepted projections, never a player dump or recorded inputs.
use crate::{backend, save_profiles::Slot};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const LIMIT: u64 = 4 * 1024 * 1024;

#[derive(Default, Serialize, Deserialize, PartialEq)]
struct Usage {
    used: BTreeSet<String>,
    recordings: BTreeSet<(String, String, String)>,
    unknown: usize,
    complete: bool,
}

fn file(root: &Path, slot: &Slot) -> PathBuf {
    let id = dtnext_data::resources::sha256(slot.id.as_bytes());
    root.join(format!("{id}.json"))
}

fn load(path: &Path) -> Result<Usage> {
    if !path.try_exists()? {
        return Ok(Usage::default());
    }
    ensure!(path.symlink_metadata()?.is_file() && path.canonicalize()? == path);
    Ok(serde_json::from_value(backend::read_json(path, LIMIT)?)?)
}

fn label(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect()
}

pub(crate) fn remember(
    repo: &Path,
    slot: &Slot,
    live: Option<&str>,
    overview: &Value,
) -> Result<()> {
    let root = backend::subdirs(repo, &["run", "native-gpui", "resource-use"])?;
    ensure!(root == repo.join("run/native-gpui/resource-use"));
    let path = file(&root, slot);
    let mut index = load(&path)?;
    let before = serde_json::to_vec(&index)?;
    if let Some(id) = live.filter(|id| backend::hex64(id)) {
        index.used.insert(id.to_owned());
    }
    index.complete = false;
    if let Some(rows) = overview["replays"].as_array() {
        index.complete = true;
        index.unknown = 0;
        index.recordings.clear();
        for replay in rows {
            let origin = &replay["origin"]["release"]["releaseId"];
            if let Some(id) = origin.as_str().filter(|id| backend::hex64(id)) {
                index.recordings.insert((
                    id.to_owned(),
                    label(&replay["stageId"]),
                    label(&replay["recordId"]),
                ));
            } else {
                index.unknown += 1;
            }
        }
    }
    let data = serde_json::to_vec(&index)?;
    if data == before {
        return Ok(());
    }
    ensure!(data.len() as u64 <= LIMIT, "录像索引过大");
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let pending = root.join(format!("{}-{stamp}.pending", std::process::id()));
    let mut writer = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&pending)?;
    writer.write_all(&data)?;
    writer.sync_all()?;
    drop(writer);
    fs::rename(pending, path)?;
    Ok(())
}

#[derive(Default)]
pub(crate) struct Preview {
    pub lines: Vec<String>,
    pub protected: bool,
}

fn directory(path: &Path) -> Result<bool> {
    if !path.try_exists()? {
        return Ok(false);
    }
    ensure!(
        path.symlink_metadata()?.is_dir() && path.canonicalize()? == path,
        "依赖目录指向其他位置"
    );
    Ok(true)
}

pub(crate) fn preview(
    repo: &Path,
    slots: &[Slot],
    aliases: &BTreeSet<String>,
    package: &str,
    roots: &[PathBuf],
) -> Result<Preview> {
    ensure!(backend::hex64(package) && !aliases.is_empty());
    let mut result = Preview::default();
    for slot in slots {
        let index = load(&file(&repo.join("run/native-gpui/resource-use"), slot))?;
        if !index.used.is_disjoint(aliases) {
            result
                .lines
                .push(format!("存档 · {} 曾使用此发布", slot.name));
        } else if index.used.is_empty() && slot.snapshot_path(repo).try_exists()? {
            result
                .lines
                .push(format!("存档 · {} 的历史版本未知", slot.name));
        }
        for (id, stage, record) in &index.recordings {
            if aliases.contains(id) {
                result
                    .lines
                    .push(format!("录像 · {} · {} · {}", slot.name, stage, record));
                result.protected = true;
            }
        }
        if index.unknown > 0 {
            result.lines.push(format!(
                "{} 有 {} 条录像未记录资源版本",
                slot.name, index.unknown
            ));
        }
        if !index.complete && slot.snapshot_path(repo).try_exists()? {
            result
                .lines
                .push(format!("{} 的录像尚未完整索引，请保留原始文件", slot.name));
        }
    }
    for id in aliases {
        ensure!(backend::hex64(id));
        for base in ["run/native-gpui/service", "run/native-gui"] {
            for kind in ["normal", "maxed"] {
                let path = repo.join(base).join(id).join(kind);
                if directory(&path)? {
                    result
                        .lines
                        .push(format!("旧存档 · {base}/{}/{kind}", &id[..10]));
                    result.protected = true;
                }
            }
        }
    }
    for root in roots {
        let folder = root.join(package);
        if !directory(&folder)? {
            continue;
        }
        for entry in fs::read_dir(&folder)? {
            let activity = entry?.path();
            let name = activity
                .file_name()
                .and_then(|v| v.to_str())
                .unwrap_or_default();
            if !name.starts_with("act-") || !directory(&activity)? {
                continue;
            }
            for entry in fs::read_dir(&activity)? {
                let slot = entry?.path();
                let key = slot
                    .file_name()
                    .context("活动存档标识无效")?
                    .to_string_lossy();
                if key.starts_with("slot-") && directory(&slot)? {
                    result.protected = true;
                    result
                        .lines
                        .push(format!("活动 · {} · {}", &name[4..], &key[5..]));
                }
            }
        }
    }
    if result.lines.is_empty() {
        result
            .lines
            .push("已知索引没有匹配项。外部存档或未打开过的录像可能仍需此包。".into());
    }
    Ok(result)
}
