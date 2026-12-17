//! 代理槽仍只保留一条。被替换的原文随同一隐藏分区落盘；旧档不倒推资源身份。
use super::{BATTLE_REPLAYS, LAST_BATTLE, PENDING_BATTLE};
use crate::RuleError;
use crate::ext::{EXT, ext_get, ext_remove, ext_set};
use anyhow::{Context, Result, ensure};
use base64::Engine as _;
use dtnext_data::{Package, resources::sha256};
use dtnext_state::PlayerState;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io::{Cursor, Read},
};

const HISTORY: &str = "replayArchive";
const SOURCE: &str = "replaySources";
const JOURNAL_LIMIT: u64 = 16 * 1024 * 1024;
pub const ENCODED_LIMIT: u64 = 32 * 1024 * 1024;
// redb 只读快照分区限 8 MiB；为内部编码与其他玩法留空间，不自动逐出历史记录。
const SAVE_LIMIT: usize = 6 * 1024 * 1024;

pub fn valid_stage(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 120
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'#'))
}

pub fn valid_hash(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(super) fn origin(package: Option<&Package>) -> Value {
    let Some(pkg) = package.filter(|p| valid_hash(&p.content_hash)) else {
        return Value::Null;
    };
    json!({
        "contentHash": pkg.content_hash,
        "customContentHash": pkg.custom_content_summary().map(|(hash, _)| hash),
        "release": pkg.release,
    })
}

/// None 是缺少可比来源，并非版本一致。老凭证没有来源时沿用原有结算规则；
/// 两个已知版本冲突时才拒绝。定制内容明确为空和历史上未记录该字段不同。
pub(super) fn origin_matches(recorded: &Value, package: &Package) -> Option<bool> {
    let content = recorded["contentHash"].as_str().filter(|id| valid_hash(id))?;
    if !valid_hash(&package.content_hash) {
        return None;
    }
    if content != package.content_hash.as_str() {
        return Some(false);
    }

    let custom_match = match recorded.get("customContentHash") {
        Some(Value::Null) => Some(package.custom_content_summary().is_none()),
        Some(Value::String(hash)) if valid_hash(hash) => {
            Some(package.custom_content_summary().is_some_and(|(current, _)| current == hash.as_str()))
        }
        _ => None,
    };
    let release_match = match (recorded.get("release"), package.release.as_ref()) {
        (Some(Value::Null), None) => Some(true),
        (Some(recorded), Some(current)) => recorded["releaseId"].as_str()
            .filter(|id| valid_hash(id) && valid_hash(&current.release_id))
            .map(|id| id == current.release_id.as_str()),
        _ => None,
    };
    if custom_match == Some(false) || release_match == Some(false) {
        Some(false)
    } else {
        custom_match.zip(release_match).map(|(custom, release)| custom && release)
    }
}

pub struct Journal {
    pub bytes: Vec<u8>,
    pub stage: String,
    pub saved_at: Option<i64>,
}

fn timestamp(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|t| *t >= 0)
}

// zip 2.x 以文件名建索引，重名的 default_entry 会被后一个覆盖。核对原始目录条数。
fn open_zip(bytes: &[u8]) -> Result<zip::ZipArchive<Cursor<&[u8]>>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).context("录像不是可用的原生 ZIP")?;
    let end = bytes
        .len()
        .checked_sub(22 + archive.comment().len())
        .context("录像 ZIP 尾部截断")?;
    let tail = &bytes[end..];
    let count = u16::from_le_bytes([tail[10], tail[11]]) as usize;
    ensure!(
        tail.starts_with(b"PK\x05\x06")
            && archive.offset() == 0
            && count == archive.len()
            && tail[4..8] == [0; 4]
            && tail[8..10] == tail[10..12]
            && archive.central_directory_start()
                + u64::from(u32::from_le_bytes(tail[12..16].try_into()?))
                == end as u64,
        "录像 ZIP 目录异常或包含重复条目"
    );
    let entry = archive
        .by_name("default_entry")
        .context("录像缺少 default_entry")?;
    let start = usize::try_from(entry.header_start())?;
    let header = bytes.get(start..).context("录像 ZIP 条目截断")?;
    ensure!(
        header.len() >= 43
            && header[26..28] == [13, 0]
            && &header[30..43] == b"default_entry"
            && entry.is_file()
            && entry.size() <= JOURNAL_LIMIT,
        "录像 Journal 条目无效或超过读取限制"
    );
    drop(entry);
    Ok(archive)
}

pub fn decode(encoded: &str, expected: Option<&str>) -> Result<Journal> {
    let encoded = encoded.trim();
    ensure!(
        !encoded.is_empty() && (encoded.len() as u64) <= ENCODED_LIMIT,
        "录像为空或超过读取限制"
    );
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .context("录像不是有效 base64")?;
    let mut archive = open_zip(&bytes)?;
    let entry = archive.by_name("default_entry")?;
    let size = entry.size();
    let mut bytes = Vec::new();
    entry
        .take(JOURNAL_LIMIT + 1)
        .read_to_end(&mut bytes)
        .context("录像 Journal 损坏")?;
    ensure!(bytes.len() as u64 == size, "录像 Journal 长度不符");
    // Value 会吞掉重名键；先用带字段的结构体排除多义关卡和多份日志。
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    #[allow(dead_code)]
    struct Fields {
        stage_id: Option<String>,
        metadata: Option<Box<Fields>>,
        journal: Option<Box<Fields>>,
        squad: Option<Vec<serde::de::IgnoredAny>>,
        logs: Option<Vec<serde::de::IgnoredAny>>,
    }
    serde_json::from_slice::<Fields>(&bytes).context("录像 Journal 字段重复或类型无效")?;
    let value: Value = serde_json::from_slice(&bytes).context("录像 Journal 不是有效 JSON")?;
    let journal = value.get("journal").unwrap_or(&value);
    let meta = &journal["metadata"];
    let stage = meta["stageId"]
        .as_str()
        .filter(|s| valid_stage(s))
        .context("录像缺少有效的 metadata.stageId")?;
    ensure!(
        expected.is_none_or(|s| s == stage)
            && [
                value.get("stageId"),
                journal.get("stageId"),
                value.pointer("/metadata/stageId")
            ]
            .into_iter()
            .flatten()
            .all(|s| s.as_str() == Some(stage)),
        "录像关卡与所选关卡不符"
    );
    ensure!(
        journal["squad"].is_array() && journal["logs"].is_array(),
        "录像 Journal 缺少有效编队或操作列表"
    );
    let saved_at = timestamp(&meta["saveTime"]).or_else(|| timestamp(&value["timestamp"]));
    Ok(Journal {
        bytes,
        stage: stage.to_owned(),
        saved_at,
    })
}

pub(super) fn validate_save(
    state: &mut PlayerState,
    stage: &str,
    replay: &str,
) -> Result<(), RuleError> {
    let mut ext = Vec::new();
    state.append_partition_json(EXT, &mut ext);
    if ext.len().saturating_add(replay.len()) > SAVE_LIMIT
        && state
            .get_str(&[EXT, "battle", BATTLE_REPLAYS, stage])
            .as_deref()
            != Some(replay)
    {
        return Err(RuleError::bad_request("录像归档空间不足，未覆盖已有录像"));
    }
    decode(replay, Some(stage)).map_err(|e| RuleError::bad_request(e.to_string()))?;
    Ok(())
}

fn digest(stage: &str, encoded: &str, source: &Value) -> String {
    // 固定字段顺序，不依赖状态树或 JSON 对象迭代顺序。
    let origin = &source["origin"];
    let release = &origin["release"];
    sha256(
        json!([
            stage,
            sha256(encoded.as_bytes()),
            source["battleId"],
            source["startedAt"],
            origin["contentHash"],
            origin["customContentHash"],
            release["releaseId"],
            release["resVersion"],
            release["clientVersion"]
        ])
        .to_string()
        .as_bytes(),
    )
}

pub(crate) fn migrate_legacy(
    state: &mut PlayerState,
    stage: &str,
    encoded: &str,
) -> Result<(), RuleError> {
    match state
        .get_str(&[EXT, "battle", BATTLE_REPLAYS, stage])
        .filter(|s| !s.trim().is_empty())
    {
        None => {
            ext_remove(state, &["battle", SOURCE, stage])?;
            ext_set(state, &["battle", BATTLE_REPLAYS, stage], json!(encoded))?;
        }
        Some(current) if current != encoded => {
            let key = digest(stage, encoded, &Value::Null);
            ext_set(
                state,
                &["battle", HISTORY, stage, &key],
                json!({"encoded":encoded,"source":null}),
            )?;
        }
        _ => {}
    }
    Ok(())
}

pub(crate) fn retire(state: &mut PlayerState, stage: &str) -> Result<(), RuleError> {
    let source = ext_get(state, &["battle", SOURCE, stage]).unwrap_or_default();
    let encoded = state
        .get_str(&[EXT, "battle", BATTLE_REPLAYS, stage])
        .filter(|s| !s.trim().is_empty());
    if let Some(encoded) = encoded {
        let key = digest(stage, &encoded, &source);
        ext_set(
            state,
            &["battle", HISTORY, stage, &key],
            json!({"encoded": encoded, "source": source}),
        )?;
    }
    ext_remove(state, &["battle", SOURCE, stage])?;
    Ok(())
}

pub(super) fn record(
    state: &mut PlayerState,
    stage: &str,
    battle_id: &str,
    encoded: &str,
) -> Result<(), RuleError> {
    let token = [PENDING_BATTLE, LAST_BATTLE]
        .into_iter()
        .filter_map(|key| ext_get(state, &["battle", key]))
        .find(|row| row["battleId"] == battle_id && row["stageId"] == stage)
        .ok_or_else(|| RuleError::bad_request("录像开战凭证不匹配"))?;
    let mut source =
        json!({"battleId": battle_id, "startedAt": token["ts"], "origin": token["replayOrigin"]});
    let key = digest(stage, encoded, &source);
    source["digest"] = json!(key);
    if ext_get(state, &["battle", SOURCE, stage]).as_ref() == Some(&source)
        && state
            .get_str(&[EXT, "battle", BATTLE_REPLAYS, stage])
            .as_deref()
            == Some(encoded)
    {
        return Ok(());
    }
    if state
        .get_str(&[EXT, "battle", BATTLE_REPLAYS, stage])
        .as_deref()
        == Some(encoded)
    {
        let mut ext = Vec::new();
        state.append_partition_json(EXT, &mut ext);
        if ext.len().saturating_add(encoded.len()) > SAVE_LIMIT {
            return Err(RuleError::bad_request("录像归档空间不足，未覆盖已有录像"));
        }
    }
    retire(state, stage)?;
    ext_set(state, &["battle", SOURCE, stage], source)?;
    Ok(())
}

pub struct Recording<'a> {
    pub row: Value,
    pub encoded: &'a str,
}

pub fn recordings<'a>(
    dungeon: &'a Value,
    battle: &'a Value,
    scope: &str,
    uid: &str,
    selected: Option<&str>,
) -> Vec<Recording<'a>> {
    let mut stages = BTreeSet::new();
    for map in [
        &battle[BATTLE_REPLAYS],
        &dungeon["battleReplays"],
        &battle[HISTORY],
        &dungeon["stages"],
    ] {
        if let Some(map) = map.as_object() {
            stages.extend(
                map.keys()
                    .filter(|id| valid_stage(id) && selected.is_none_or(|s| s == *id)),
            );
        }
    }
    let mut result = Vec::new();
    for stage in stages {
        let mut seen = BTreeSet::new();
        let mut add = |encoded: &'a str, source: &Value, current: bool, stored: Option<&str>| {
            let hash = digest(stage, encoded, source);
            let id = sha256(json!([scope, uid, hash]).to_string().as_bytes());
            if !seen.insert(id.clone()) {
                return;
            }
            let mut row = json!({"stageId": stage, "recordId": id, "current": current});
            let integrity = (source.is_null() || source["digest"] == hash)
                && stored.is_none_or(|key| key == hash);
            let status = if !integrity {
                "corrupt"
            } else if encoded.trim().is_empty() {
                "missing"
            } else if encoded.len() > 8 * 1024 * 1024 {
                "tooLarge"
            } else {
                row["origin"] = source["origin"].clone();
                row["startedAt"] = source["startedAt"].clone();
                row["battleId"] = source["battleId"].clone();
                // 索引不批量解压。选定记录后再按原生格式和目标关卡校验。
                "unchecked"
            };
            row["status"] = json!(status);
            result.push(Recording { row, encoded });
        };
        if dungeon["stages"][stage]["hasBattleReplay"].as_i64() == Some(1) {
            let current = battle[BATTLE_REPLAYS][stage]
                .as_str()
                .filter(|s| !s.trim().is_empty());
            let legacy = dungeon["battleReplays"][stage]
                .as_str()
                .filter(|s| !s.trim().is_empty());
            if let Some(encoded) = current {
                add(encoded, &battle[SOURCE][stage], true, None);
            }
            if let Some(encoded) = legacy.filter(|s| Some(*s) != current) {
                add(encoded, &Value::Null, current.is_none(), None);
            }
            if current.is_none() && legacy.is_none() {
                add("", &Value::Null, true, None);
            }
        }
        if let Some(rows) = battle[HISTORY][stage].as_object() {
            for (key, value) in rows {
                add(
                    value["encoded"].as_str().unwrap_or_default(),
                    &value["source"],
                    false,
                    Some(key),
                );
            }
        }
    }
    result.sort_by(|a, b| {
        let key = |v: &Value| (v["current"].as_bool(), v["startedAt"].as_i64());
        a.row["stageId"]
            .as_str()
            .cmp(&b.row["stageId"].as_str())
            .then_with(|| key(&b.row).cmp(&key(&a.row)))
            .then_with(|| a.row["recordId"].as_str().cmp(&b.row["recordId"].as_str()))
    });
    result
}

pub fn select<'a>(records: Vec<Recording<'a>>, record: Option<&str>) -> Result<Recording<'a>> {
    let mut found = records.into_iter().filter(|r| match record {
        Some(id) => valid_hash(id) && r.row["recordId"] == id,
        None => r.row["current"] == true,
    });
    let item = found.next().context("未找到指定录像，请刷新存档后重选")?;
    ensure!(found.next().is_none(), "录像记录重复");
    match item.row["status"].as_str() {
        Some("unchecked") => Ok(item),
        Some("missing") => anyhow::bail!("录像正文缺失"),
        Some("tooLarge") => anyhow::bail!("录像超过读取限制"),
        _ => anyhow::bail!("录像来源或正文已损坏"),
    }
}
