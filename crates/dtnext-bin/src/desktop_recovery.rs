//! Desktop-only recovery: never turn a preview or a live backup into a replacement.
//! Cold data comes from a committed player snapshot, not the WAL. Hot backups are
//! made by the running shard; after shutdown we can stage one in a brand new slot.
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::resources::sha256;
use dtnext_state::PlayerState;
use dtnext_store::{PlayerStore, committed_local_backup, committed_local_player};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

mod maxed_base;
pub(super) use maxed_base::{Scope as MaxedBaseScope, apply as apply_maxed_base};

const LIMIT: usize = 8 * 1024 * 1024;
const STAMP: &str = "desktop-commit.json";
const DB: &str = "state/logs/shard-0/state.redb";
const MAXED_DB: &str = "accounts/players/shard-0/state.redb";

fn hex(id: &str, n: usize) -> bool {
    id.len() == n
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn named_slot(id: &str) -> bool {
    id.strip_prefix("slot-").is_some_and(|v| hex(v, 16))
}

fn safe_dir(path: &Path) -> Result<()> {
    ensure!(
        path.symlink_metadata()?.is_dir() && path.canonicalize()? == path,
        "副本目录不可重定向"
    );
    Ok(())
}

fn same_file(path: &Path) -> Result<()> {
    ensure!(
        path.symlink_metadata()?.is_file() && path.canonicalize()? == path,
        "快照文件不可重定向"
    );
    Ok(())
}

fn payload(path: &Path, limit: usize) -> Result<Vec<u8>> {
    same_file(path)?;
    ensure!(path.metadata()?.len() <= limit as u64, "快照超出上限");
    let data = fs::read(path)?;
    ensure!(data.len() <= limit, "快照在读取时发生变化");
    Ok(data)
}

fn create(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}

fn now() -> Result<std::time::Duration> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?)
}

fn lease(work: &Path, name: &str) -> Result<File> {
    let path = work.join(name);
    if path.try_exists()? {
        same_file(&path)?;
    }
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(0);
    }
    let file = opts.open(&path).context("此档尚未完全停服，或正在备份")?;
    file.try_lock().context("此档仍在使用")?;
    Ok(file)
}

fn player(path: &Path) -> Result<Option<(u64, Vec<u8>)>> {
    same_file(path)?;
    same_file(&path.with_extension("redb.format"))?;
    let Some((seq, parts)) = committed_local_player(path)? else {
        return Ok(None);
    };
    let mut state = PlayerState::from_parts(parts)?;
    let raw = state.storage_bytes();
    ensure!(
        !raw.is_empty() && raw.len() <= LIMIT,
        "存档超过 8 MiB 备份限制"
    );
    Ok(Some((seq, raw)))
}

/// Only a byte-identical committed snapshot may inherit this content identity.
/// Changing the selection in the GUI cannot relabel an older file.
pub(super) fn stamp(work: &Path, maxed: bool, release: &str, package: &str) -> Result<()> {
    let path = work.join(if maxed { MAXED_DB } else { DB });
    if !path.try_exists()? {
        return Ok(());
    }
    let Some((seq, raw)) = player(&path)? else {
        return Ok(());
    };
    let meta = json!({"schema":1,"packageHash":package,"release":release,"sequence":seq,
        "checksum":sha256(&raw),"at":now()?.as_secs()});
    let pending = work.join(format!(".commit-{}.tmp", now()?.as_nanos()));
    create(&pending, &serde_json::to_vec(&meta)?)?;
    let dst = work.join(STAMP);
    if dst.try_exists()? {
        same_file(&dst)?;
    }
    fs::rename(pending, dst)?;
    Ok(())
}

fn write_backup(work: &Path, db: &Path) -> Result<Value> {
    let (seq, raw) = player(db)?.context("此档还没有已提交的普通玩家数据")?;
    let checksum = sha256(&raw);
    let proof: Option<Value> = payload(&work.join(STAMP), 4096)
        .ok()
        .and_then(|data| dtnext_json::from_slice::<Value>(&data).ok())
        .filter(|v| {
            v["schema"] == 1
                && v["sequence"] == seq
                && v["checksum"] == checksum
                && v["packageHash"].as_str().is_some_and(|p| hex(p, 64))
        });
    let stamp = now()?;
    let id = format!("cold-{:032x}", stamp.as_nanos());
    let mut meta = json!({"id":id,"size":raw.len(),"createdAt":stamp.as_secs(),
        "snapshotSeq":seq,"checksum":checksum,"kind":"cold"});
    if let Some(origin) = proof {
        for key in ["packageHash", "release", "at"] {
            meta[key] = origin[key].clone();
        }
    }
    let folder = work.join("recovery");
    if !folder.try_exists()? {
        fs::create_dir(&folder)?;
    }
    safe_dir(&folder)?;
    ensure!(
        fs::read_dir(&folder)?.take(64).count() < 64,
        "离线备份已满 64 份，请先另存旧备份"
    );
    let staging = folder.join(format!(".{id}.pending"));
    fs::create_dir(&staging)?;
    let archive = staging.join("player.bin");
    create(&archive, &raw)?;
    ensure!(
        payload(&archive, LIMIT)? == raw,
        "写后校验失败，未发布此备份"
    );
    create(&staging.join("index.json"), &serde_json::to_vec(&meta)?)?;
    fs::rename(&staging, folder.join(id))?;
    Ok(meta)
}

fn inventory(work: &Path, db: &Path) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    if db.try_exists()? {
        same_file(db)?;
        same_file(&db.with_extension("redb.format"))?;
        if let Some(bytes) = committed_local_backup(db, None)? {
            for row in dtnext_json::from_slice::<Vec<Value>>(&bytes)?
                .into_iter()
                .take(8)
            {
                let id = row["id"]
                    .as_str()
                    .filter(|n| hex(n, 32))
                    .context("在线备份编号无效")?;
                rows.push(json!({"kind":"live","id":format!("live-{id}"),"createdAt":row["createdAt"],
                    "packageHash":row["packageHash"],"size":row["size"],"checksum":row["checksum"]}));
            }
        }
    }
    let folder = work.join("recovery");
    if folder.try_exists()? {
        safe_dir(&folder)?;
        for entry in fs::read_dir(&folder)?.take(128) {
            let path = entry?.path();
            let Some(id) = path
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| s.strip_prefix("cold-").is_some_and(|n| hex(n, 32)))
            else {
                continue;
            };
            safe_dir(&path)?;
            let v: Value = dtnext_json::from_slice(&payload(&path.join("index.json"), 4096)?)?;
            ensure!(
                v["kind"] == "cold" && v["id"] == id,
                "离线备份索引不一致，已停止"
            );
            rows.push(json!({"kind":"cold","id":id,"createdAt":v["createdAt"],"at":v["at"],
                "packageHash":v["packageHash"],"release":v["release"],"snapshotSeq":v["snapshotSeq"],
                "size":v["size"],"checksum":v["checksum"]}));
        }
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r["createdAt"].as_i64()));
    Ok(rows)
}

fn stage(work: &Path, db: &Path, row: &Value, args: &Value) -> Result<Value> {
    let pack = row["packageHash"]
        .as_str()
        .filter(|p| hex(p, 64))
        .context("原包缺少可信记录，只保留备份，不替换当前档")?;
    ensure!(
        args["package"] == pack,
        "缺少匹配内容包 {pack}，请先导入或切换资源"
    );
    let id = row["id"].as_str().context("备份编号无效")?;
    let checksum = row["checksum"]
        .as_str()
        .filter(|p| hex(p, 64))
        .context("缺少备份摘要")?;
    ensure!(
        args["checksum"] == checksum,
        "备份自清单读取后已变化，请重新核对"
    );
    let raw = if let Some(key) = id.strip_prefix("live-") {
        committed_local_backup(db, Some(key))?.context("在线备份已不存在")?
    } else {
        payload(&work.join("recovery").join(id).join("player.bin"), LIMIT)?
    };
    ensure!(
        row["size"] == raw.len() && sha256(&raw) == checksum,
        "备份摘要不符，未写入副本"
    );
    let state = PlayerState::from_save_shared(raw.into())?;
    let mut rows = state.snapshot_partitions(true);
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    ensure!(
        rows.iter().any(|r| r.0 == "status")
            && rows.iter().all(|(key, data)| !key.is_empty()
                && !key.chars().any(char::is_control)
                && dtnext_json::from_slice::<Value>(data).is_ok()),
        "备份玩家分区格式无效"
    );
    let target = args["copy"]
        .as_str()
        .filter(|id| named_slot(id))
        .context("测试档编号无效")?;
    let output = work.parent().context("缺少存档目录")?.join(target);
    fs::create_dir(&output).context("同名测试档已存在，未覆盖")?;
    safe_dir(&output)?;
    let path = output.join(DB);
    fs::create_dir_all(path.parent().unwrap())?;
    let store = PlayerStore::redb(&path, 2 * 1024 * 1024)?;
    store.save_player_durable("1", 0, &rows, &[])?;
    store.flush_durable(0)?;
    drop(store);
    ensure!(
        committed_local_player(&path)?.is_some_and(|(seq, read)| seq == 0 && read.len()==rows.len()
            && read.iter().zip(&rows).all(|((name,a),(expected,b))| name==expected && (
                a==b || matches!((dtnext_json::from_slice::<Value>(a),dtnext_json::from_slice::<Value>(b)),
                    (Ok(one),Ok(two)) if one==two)))),

        "测试副本重开不一致，不加入存档清单"
    );
    stamp(&output, false, row["release"].as_str().unwrap_or(""), pack)?;
    let receipt = json!({"schema":1,"source":work.file_name().and_then(|s|s.to_str()),
        "backup":id,"copy":target,"package":pack,"checksum":checksum,"partitions":rows.len()});
    create(
        &output.join("recovered.json"),
        &serde_json::to_vec(&receipt)?,
    )?;
    Ok(receipt)
}

pub(super) fn run(request: &str) -> Result<()> {
    ensure!(request.len() < 2048, "备份请求过大");
    let args: Value = dtnext_json::from_slice(request.as_bytes())?;
    let work: PathBuf = std::env::current_dir()?.canonicalize()?;
    let slot = work
        .file_name()
        .and_then(|s| s.to_str())
        .context("缺少本机档位")?;
    ensure!(
        args["slot"] == slot
            && (named_slot(slot) || matches!(slot, "normal" | "maxed"))
            && work
                .parent()
                .is_some_and(|p| p.ends_with("run/native-gpui/service/shared")),
        "仅允许在当前桌面档位执行"
    );
    if args["action"] == "preview-maxed-base" {
        let preview = maxed_base::preview(&work, slot, &args)?;
        println!("{}", json!({"schema":1,"slot":slot,"action":"preview-maxed-base","managedBase":preview}));
        return Ok(());
    }
    if args["action"] == "preview-maxed-layout" {
        let layout = maxed_base::preview_full(&work, slot)?;
        println!("{}", json!({"schema":1,"slot":slot,"action":"preview-maxed-layout","managedBase":layout}));
        return Ok(());
    }
    let _window = lease(&work, "launcher.lock")?;
    let _host = lease(&work, "host.lock")?;
    let db = work.join(if args["maxed"] == true { MAXED_DB } else { DB });
    let mut report = json!({"schema":1,"slot":slot,"action":args["action"]});
    match args["action"].as_str() {
        Some("create") => report["created"] = write_backup(&work, &db)?,
        Some("list") => {}
        Some("stage") => {
            let rows = inventory(&work, &db)?;
            let selected = rows
                .iter()
                .find(|r| r["id"] == args["backup"])
                .context("备份已变化，请刷新")?;
            report["trial"] = stage(&work, &db, selected, &args)?;
        }
        _ => bail!("未知备份操作"),
    }
    if report["trial"].is_null() {
        report["entries"] = json!(inventory(&work, &db)?);
    }
    println!("{}", report);
    Ok(())
}
