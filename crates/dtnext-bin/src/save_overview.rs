use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub fn print_snapshot(path: &Path, uid: &str) -> Result<()> {
    ensure!(path.is_absolute() && path.is_file(), "请选择已有的本地存档快照");
    ensure!(!uid.is_empty() && uid.len() <= 64 && uid.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'), "存档 UID 无效");
    let Some((seq, rows)) = dtnext_store::read_player_snapshot(path, uid, &["status", "troop"])? else {
        println!("{}", json!({"found": false, "source":"snapshot"}));
        return Ok(());
    };
    let read = |name| -> Result<Value> {
        match rows.iter().find(|(key, _)| key == name) {
            Some((_, bytes)) => Ok(serde_json::from_slice(bytes).with_context(|| format!("无法读取 {name} 分区"))?),
            None => Ok(Value::Null),
        }
    };
    let status = read("status")?;
    let troop = read("troop")?;
    let roster = troop["chars"].as_object();
    let operators: Vec<_> = roster.into_iter().flatten().take(600).filter_map(|(_, row)| {
        Some(json!({
            "id": row["charId"].as_str()?,
            "level": row["level"].as_i64(),
            "phase": row["evolvePhase"].as_i64(),
        }))
    }).collect();
    println!("{}", json!({
        "found": true, "source": "snapshot", "snapshotSeq": seq, "uid": uid,
        "name": status["nickName"].as_str(), "level": status["level"].as_i64(),
        "gold": status["gold"].as_i64(), "orundum": status["diamondShard"].as_i64(),
        "ap": status["ap"].as_i64(), "stage": status["mainStageProgress"].as_str(),
        "operatorCount": roster.map(|chars| chars.len()), "operators": operators,
    }));
    Ok(())
}
