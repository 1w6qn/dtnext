use super::{decode_partition, snapshot_scope, validate_snapshot};
use anyhow::{ensure, Context, Result};
use dtnext_rules::battle::archive;
use serde_json::{json, Value};
use std::{
    fs::OpenOptions,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

fn partition(rows: &[(String, Vec<u8>)], name: &str) -> Result<Value> {
    match rows.iter().find(|(key, _)| key == name) {
        Some((_, bytes)) => decode_partition(name, bytes),
        None => Ok(Value::Null),
    }
}

fn checked_replay_output(path: &Path) -> Result<PathBuf> {
    ensure!(
        path.is_absolute()
            && path
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json")),
        "录像输出必须是新建的绝对路径 JSON 文件"
    );
    let repo = std::env::current_dir()?.canonicalize()?;
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        ensure!(
            matches!(repo.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)
                if (b'D'..=b'Z').contains(&drive.to_ascii_uppercase()))),
            "请从非系统盘的 DoctorateNext 仓库运行"
        );
    }
    let name = path.file_name().context("录像输出缺少文件名")?;
    ensure!(
        !name
            .to_str()
            .context("录像输出文件名无效")?
            .contains([':', '\r', '\n']),
        "录像输出文件名无效"
    );
    let parent = path.parent().context("录像输出缺少目录")?.canonicalize()?;
    ensure!(
        parent.is_dir()
            && [repo.join("tmp"), repo.join("run/native-gpui/reports")]
                .into_iter()
                .filter_map(|root| root.canonicalize().ok())
                .any(|root| root.starts_with(&repo) && parent.starts_with(root)),
        "录像输出须在本仓库 tmp 或桌面报告目录"
    );
    Ok(parent.join(name))
}

fn write_replay(journal: &archive::Journal, out: &Path, mut receipt: Value) -> Result<()> {
    let output = checked_replay_output(out)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&output)
        .context("无法创建录像报告，已有文件不会覆盖")?;
    if let Err(error) = file
        .write_all(&journal.bytes)
        .and_then(|()| file.sync_all())
    {
        drop(file);
        let _ = std::fs::remove_file(&output);
        return Err(error).context("写入录像报告失败");
    }
    receipt["stageId"] = json!(journal.stage);
    receipt["savedAt"] = json!(journal.saved_at);
    receipt["status"] = json!("exported");
    receipt["journalSha256"] = json!(dtnext_data::resources::sha256(&journal.bytes));
    receipt["path"] = json!(output);
    println!("{receipt}");
    Ok(())
}

fn check_resources(root: &Path, origin: &Value, stage: &str) -> Result<()> {
    let release = &origin["release"];
    let id = release["releaseId"]
        .as_str()
        .context("此录像没有已验证的开战发布，不能匹配资源")?;
    let verified = dtnext_data::resources::OpenedRelease::open(root, id)
        .context("开战时的资源发布缺失或校验失败")?;
    let pkg = verified.package.context("录像资源发布没有内容包")?;
    ensure!(
        origin["contentHash"] == pkg.content_hash
            && origin["customContentHash"].is_null()
            && json!(pkg.release) == *release,
        "录像资源身份不符或含额外自定义内容"
    );
    ensure!(
        pkg.record("stage_table", "Stages", stage).is_some()
            || pkg.record("retro_table", "StageList", stage).is_some(),
        "资源包缺少录像关卡"
    );
    Ok(())
}

pub fn export_replay(
    path: &Path,
    uid: &str,
    stage: &str,
    record: Option<&str>,
    resources: Option<&Path>,
    out: &Path,
) -> Result<()> {
    validate_snapshot(path, uid)?;
    ensure!(archive::valid_stage(stage), "录像关卡 ID 无效");
    let scope = snapshot_scope(path)?;
    let (seq, rows) = dtnext_store::read_player_snapshot(path, uid, &["dungeon", "dnExt"])?
        .context("快照里没有指定玩家")?;
    let dungeon = partition(&rows, "dungeon")?;
    let history = partition(&rows, "dnExt")?;
    let records = archive::recordings(&dungeon, &history["battle"], &scope, uid, Some(stage));
    let selected = archive::select(records, record)?;
    let mut receipt = selected.row;
    let journal = archive::decode(selected.encoded, Some(stage))?;
    if let Some(root) = resources {
        check_resources(root, &receipt["origin"], stage)?;
    }
    receipt["resourceCheck"] = json!(if resources.is_some() {
        "verified"
    } else {
        "notChecked"
    });
    receipt["uid"] = json!(uid);
    receipt["seq"] = json!(seq);
    write_replay(&journal, out, receipt)
}

pub fn decode_replay_stdin(out: &Path, stage: Option<&str>) -> Result<()> {
    let mut encoded = String::new();
    io::stdin()
        .lock()
        .take(archive::ENCODED_LIMIT + 1)
        .read_to_string(&mut encoded)?;
    ensure!(
        (encoded.len() as u64) <= archive::ENCODED_LIMIT,
        "录像超过读取限制"
    );
    let journal = archive::decode(&encoded, stage)?;
    write_replay(
        &journal,
        out,
        json!({"origin":null,"resourceCheck":"notChecked"}),
    )
}
