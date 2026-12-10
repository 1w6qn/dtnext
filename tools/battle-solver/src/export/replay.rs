use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{array, decode_json, read_bytes, read_json, text};
use crate::report_action::Direction;

const SUPPORTED_STAGE: &str = "main_01-07";

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn populated(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64() != Some(0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
    }
}

fn uint(value: &Value, maximum: u64, label: &str) -> Result<u64> {
    value
        .as_u64()
        .filter(|value| *value <= maximum)
        .with_context(|| format!("{label} 无效"))
}

fn token_cards(report: &Value, owners: &BTreeMap<String, u64>) -> Result<BTreeMap<u64, Value>> {
    let native = &report["native"];
    let feedback = if populated(&report["feedback"]) {
        &report["feedback"]
    } else {
        &native["feedback"]
    };
    let evidence = [
        &report["nativeTokenCards"],
        &native["nativeTokenCards"],
        &feedback["tokenCards"],
    ]
    .into_iter()
    .find(|v| populated(v));
    let evidence = evidence
        .map(|value| value.as_array().context("原生召唤牌证据列表无效"))
        .transpose()?;
    let mut cards = BTreeMap::new();
    for card in evidence.into_iter().flatten() {
        let uid = uint(&card["uniqueId"], (1 << 31) - 1, "召唤牌 uniqueId")?;
        let id = text(card, "charId")?;
        let owner = text(card, "ownerCharId")?;
        let owner_uid = card["ownerUniqueId"]
            .as_u64()
            .context("召唤牌 ownerUniqueId 无效")?;
        ensure!(
            id.starts_with("token_") && owners.get(owner) == Some(&owner_uid),
            "原生召唤牌证据与本局编队身份不符"
        );
        let identity =
            json!({"charId":id,"uniqueId":uid,"ownerCharId":owner,"ownerUniqueId":owner_uid});
        ensure!(
            cards.get(&uid).is_none_or(|prior| prior == &identity),
            "原生召唤牌 UID 的身份不唯一"
        );
        cards.insert(uid, identity);
    }
    Ok(cards)
}

fn stage_cards(report: &Value) -> Result<BTreeMap<u64, Value>> {
    let evidence = [
        &report["nativeStageCards"],
        &report["native"]["nativeStageCards"],
    ]
    .into_iter()
    .find(|v| populated(v));
    let mut cards = BTreeMap::new();
    let evidence = evidence
        .map(|value| value.as_array().context("关卡道具牌证据列表无效"))
        .transpose()?
        .map(Vec::as_slice)
        .unwrap_or_default();
    ensure!(evidence.len() <= 12, "关卡道具牌证据列表无效");
    let extra = if populated(&report["modeInput"]) {
        match report["stageId"].as_str() {
            Some("level_recalrune_01-01") => Some("trap_012_mine"),
            Some("level_recalrune_01-03") => Some("trap_006_antidr"),
            Some("level_recalrune_02-02") => Some("trap_087_allady"),
            _ => None,
        }
    } else {
        None
    };
    for card in evidence {
        let uid = uint(&card["uniqueId"], (1 << 31) - 1, "关卡道具牌 uniqueId")?;
        let id = text(card, "charId")?;
        ensure!(
            !cards.contains_key(&uid) && (id == "trap_049_candle" || Some(id) == extra),
            "关卡道具牌身份无效"
        );
        cards.insert(uid, json!({"charId":id,"uniqueId":uid}));
    }
    Ok(cards)
}

// This reconstructs only the archived wire request for equality checking. It
// never runs a battle, derives an outcome, or accepts a new replay for scoring.
fn compile_request(report: &Value, canonical_level: &str) -> Result<Value> {
    let stage = text(report, "stageId")?;
    ensure!(
        matches!(
            report["goal"].as_str().unwrap_or("perfect"),
            "clear" | "perfect"
        ),
        "未知的通关目标"
    );
    ensure!(
        report["expectedEnemies"].as_u64().is_some_and(|n| n > 0),
        "缺少关卡刷怪总数"
    );
    let members = array(report, "squad")?;
    ensure!(
        (1..=12).contains(&members.len()),
        "原生编队需要 1 至 12 名干员"
    );
    let actions = array(report, "actions")?;
    ensure!(actions.len() <= 10_000, "候选动作超过原生回放限制");
    let mut squad = Vec::new();
    let mut players = Vec::new();
    let mut actor_ids = BTreeMap::new();
    for (index, member) in members.iter().enumerate() {
        let id = text(member, "charId")?;
        ensure!(!actor_ids.contains_key(id), "编队中重复出现 {id}");
        ensure!(
            member["isAssistChar"] != true,
            "原生复验不支持助战干员 {id}"
        );
        let mut slot = Map::new();
        for key in [
            "charId",
            "skinId",
            "tmplId",
            "level",
            "phase",
            "potentialRank",
            "favorBattlePhase",
            "skillIndex",
            "skillId",
            "uniequipLevel",
        ] {
            slot.insert(
                key.into(),
                member
                    .get(key)
                    .with_context(|| format!("{id} 缺少 {key}"))?
                    .clone(),
            );
        }
        let slot_id = match member.get("instId") {
            Some(value) => uint(value, (1 << 31) - 1, "编队实例号")?,
            None => u64::try_from(index + 1)?,
        };
        ensure!(slot_id >= 1, "{id} 的编队实例号无效");
        slot.insert("charInstId".into(), slot_id.into());
        slot.insert(
            "skillLvl".into(),
            member.get("skillLevel").context("缺少技能等级")?.clone(),
        );
        slot.insert("isAssistChar".into(), false.into());
        let module = member.get("uniequipId").context("缺少模组身份")?;
        slot.insert(
            "uniequipId".into(),
            if module.is_null() {
                "".into()
            } else {
                module.clone()
            },
        );
        let no_skill = slot["skillId"].as_str().is_none_or(|s| s.is_empty());
        let skill_index = slot["skillIndex"].as_i64();
        if no_skill && matches!(skill_index, None | Some(-1)) && stage != SUPPORTED_STAGE {
            slot.insert("skillIndex".into(), (-1).into());
            slot.insert("skillLvl".into(), 0.into());
        } else {
            ensure!(
                !no_skill && skill_index.is_some_and(|n| n >= 0),
                "{id} 缺少原生回放支持的技能槽"
            );
        }
        let slot = Value::Object(slot);
        players.push(json!({"squadIndex":index,"charInstId":slot_id,"charId":id,"charIdSource":"squad.charId","squad":slot}));
        squad.push(slot);
        actor_ids.insert(id.to_owned(), (1 << 31) | slot_id);
    }
    let tokens = token_cards(report, &actor_ids)?;
    let cards = stage_cards(report)?;
    let mut positions = BTreeMap::new();
    let mut logs = Vec::new();
    for raw in actions {
        let id = text(raw, "charId")?;
        let kind = text(raw, "type")?;
        let direction = Direction::from_report(&raw["direction"]);
        let pos = || -> Result<Value> {
            Ok(
                json!({"row":raw.get("row").context("操作缺少行坐标")?,"col":raw.get("col").context("操作缺少列坐标")?}),
            )
        };
        let (opcode, direction, tile, signature) = if kind == "stageDeploy" {
            let uid = uint(&raw["uniqueId"], (1 << 31) - 1, "道具牌 uniqueId")?;
            let card = cards
                .get(&uid)
                .context("关卡道具部署需要实际原生牌组身份")?;
            ensure!(
                stage != SUPPORTED_STAGE && card["charId"] == id,
                "关卡道具部署身份不符"
            );
            (
                0,
                direction.context("缺少有效部署朝向")?.journal_code(),
                pos()?,
                card.clone(),
            )
        } else if matches!(kind, "tokenDeploy" | "tokenRetreat") {
            let uid = uint(&raw["uniqueId"], (1 << 31) - 1, "召唤物 uniqueId")?;
            let card = tokens.get(&uid).context("缺少自有召唤物原生见证")?;
            ensure!(
                stage != SUPPORTED_STAGE
                    && ["charId", "ownerCharId", "ownerUniqueId"]
                        .into_iter()
                        .all(|key| raw[key] == card[key]),
                "召唤物操作须与自有召唤物原生见证完全一致"
            );
            let deploy = kind == "tokenDeploy";
            (
                if deploy { 0 } else { 1 },
                if deploy {
                    direction.context("缺少有效部署朝向")?.journal_code()
                } else {
                    0
                },
                pos()?,
                json!({"uniqueId":uid,"charId":id}),
            )
        } else {
            let uid = actor_ids
                .get(id)
                .with_context(|| format!("动作引用了编队以外的干员 {id}"))?;
            let (opcode, facing, tile) = if kind == "deploy" {
                let tile = pos()?;
                positions.insert(id, tile.clone());
                (
                    0,
                    direction.context("缺少有效部署朝向")?.journal_code(),
                    tile,
                )
            } else {
                ensure!(
                    matches!(kind, "skill" | "retreat"),
                    "不支持的候选动作 {kind}"
                );
                let tile = if kind == "skill" {
                    positions.get(id).cloned()
                } else {
                    positions.remove(id)
                }
                .with_context(|| format!("{id} 的 {kind} 动作缺少对应部署"))?;
                ensure!(
                    ["row", "col"]
                        .into_iter()
                        .all(|axis| raw[axis].is_null() || raw[axis] == tile[axis]),
                    "{id} 的 {kind} 位置与部署格不一致"
                );
                (if kind == "skill" { 2 } else { 1 }, 0, tile)
            };
            (opcode, facing, tile, json!({"uniqueId":uid,"charId":id}))
        };
        logs.push(json!({"timestamp":raw["at"],"op":opcode,"direction":direction,"pos":tile,"signiture":signature}));
    }
    let duration = logs
        .last()
        .and_then(|log| log["timestamp"].as_f64())
        .map_or(1.0, |at| at.ceil().max(1.0));
    let duration = if duration <= i64::MAX as f64 {
        json!(duration as i64)
    } else {
        json!(duration)
    };
    Ok(
        json!({"schemaVersion":1,"operation":"simulateReplay","stageId":stage,"levelId":canonical_level,"randomSeed":report["seed"],"players":players,
        "journal":{"metadata":{"stageId":stage,"levelId":canonical_level,"standardPlayTime":duration},"randomSeed":report["seed"],"squad":squad,"logs":logs,"runeList":report.get("runeList").cloned().unwrap_or_else(|| json!([]))}}),
    )
}

fn evicted_summon(logs: &[Value], index: usize, actors: &BTreeMap<u64, &str>) -> bool {
    let record = &logs[index];
    if record["op"] != 1
        || !record["signiture"]["uniqueId"]
            .as_u64()
            .is_some_and(|uid| ((1 << 30)..(1 << 31)).contains(&uid))
        || !record["signiture"]["charId"]
            .as_str()
            .is_some_and(|id| id.starts_with("token_"))
    {
        return false;
    }
    [
        index.checked_sub(1),
        index.checked_add(1).filter(|i| *i < logs.len()),
    ]
    .into_iter()
    .flatten()
    .any(|i| {
        let other = &logs[i];
        other["op"] == 0
            && other["timestamp"] == record["timestamp"]
            && other["pos"] == record["pos"]
            && other["signiture"]["uniqueId"]
                .as_u64()
                .and_then(|uid| actors.get(&uid))
                .is_some_and(|id| other["signiture"]["charId"] == *id)
    })
}

fn recorded_logs(report: &Value, request: &Value, generation: &Path) -> Result<Value> {
    let original = read_json(&generation.join("request.json"))?;
    ensure!(
        ["stageId", "levelId", "randomSeed"]
            .into_iter()
            .all(|key| original[key] == request[key])
            && ["squad", "runeList"]
                .into_iter()
                .all(|key| original["journal"][key] == request["journal"][key]),
        "候选生成记录与严格复放的关卡、种子或编队不一致"
    );
    let feedback = read_json(&generation.join("solver-feedback.json"))?;
    let records = array(&feedback, "logs")?;
    let actors = array(&request["journal"], "squad")?
        .iter()
        .map(|member| {
            Ok((
                (1 << 31) | member["charInstId"].as_u64().context("无效的原生实例号")?,
                text(member, "charId")?,
            ))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let commands = array(&request["journal"], "logs")?;
    let mut in_plan = Vec::new();
    for (index, record) in records.iter().enumerate() {
        let offset = in_plan.len();
        if report["maxActions"].as_u64() == Some(offset as u64)
            || report["maxSeconds"]
                .as_f64()
                .is_some_and(|max| record["timestamp"].as_f64().is_some_and(|at| at > max))
        {
            break;
        }
        let matches = commands.get(offset).is_some_and(|command| {
            command.as_object().is_some_and(|command| {
                command
                    .iter()
                    .all(|(key, value)| record.get(key) == Some(value))
            })
        });
        if evicted_summon(records, index, &actors) && !matches {
            continue;
        }
        in_plan.push(record.clone());
    }
    ensure!(
        in_plan.len() == commands.len(),
        "原生 Journal 的玩家操作数与严格复放不一致"
    );
    for (index, (record, command)) in in_plan.iter().zip(commands).enumerate() {
        ensure!(
            command.as_object().is_some_and(|command| command
                .iter()
                .all(|(key, value)| record.get(key) == Some(value)))
                && record["extraInfo"] == command["extraInfo"],
            "第 {} 条原生操作与严格复放不一致",
            index + 1
        );
    }
    Ok(in_plan.into())
}

fn utc_timestamp(seconds: i64) -> Result<String> {
    ensure!(
        (1..=253_402_300_799).contains(&seconds),
        "原生结算缺少有效的保存时间"
    );
    // Gregorian civil date from Unix days, with the same UTC range as DateTime.
    let days = seconds / 86400;
    let z = days + 719468;
    let era = z / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    let rem = seconds % 86400;
    Ok(format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    ))
}

pub(super) fn build(report: &Value, proof: &Path) -> Result<String> {
    let native = &report["native"];
    ensure!(
        report["status"] == "verified"
            && native["status"] == "verified"
            && !populated(&native["strictReplayRequired"])
            && native["won"] == true,
        "导出 BattleReplay 需要已由原生复放确认通关的解答"
    );
    let strict_replayed = populated(&native["strictReplayed"]);
    let strict = if strict_replayed {
        proof.join("strict")
    } else {
        proof.into()
    };
    let request_bytes = read_bytes(&strict.join("request.json"))?;
    let output_bytes = read_bytes(&strict.join("native-result.json"))?;
    let result = read_json(&strict.join("result.json"))?;
    let provenance = &result["provenance"];
    ensure!(
        provenance.is_object()
            && provenance == &native["provenance"]
            && provenance["requestSha256"] == sha256(&request_bytes)
            && provenance["nativeOutputSha256"] == sha256(&output_bytes),
        "原生请求或结果的 SHA-256 与求解证据不一致"
    );
    let request = decode_json(&request_bytes)?;
    let output = decode_json(&output_bytes)?;
    ensure!(
        result["status"] == "completed"
            && result["battleStatsProduced"] == true
            && output["source"] == "native-il2cpp"
            && output["completed"] == true
            && output["diagnostics"]["pendingLogs"] == 0
            && output["diagnostics"]["retryLogs"] == 0
            && output.get("nativeAutoDeploy").is_none()
            && output["outcome"]["gameResult"] == 1,
        "所选证据缺少完整执行所有操作的原生通关结果"
    );
    let stage = text(&request, "stageId")?;
    let level = text(&request, "levelId")?;
    ensure!(
        text(report, "levelId")?.eq_ignore_ascii_case(level) && text(report, "stageId")? == stage,
        "解答与严格复放的关卡不一致"
    );
    let compiled = compile_request(report, level)?;
    ensure!(
        ["stageId", "levelId", "randomSeed", "players", "journal"]
            .into_iter()
            .all(|key| request[key] == compiled[key]),
        "解答的种子、编队或操作与严格复放输入不一致"
    );
    let mut journal = request["journal"].clone();
    if strict_replayed {
        journal["logs"] = recorded_logs(report, &request, &proof.join("generation"))?;
    }
    let mut metadata = output["outcome"].clone();
    ensure!(metadata.is_object(), "原生结算缺少元数据");
    for key in [
        "remainingCost",
        "remainingLifePoint",
        "killedEnemiesCnt",
        "missedEnemiesCnt",
        "validKilledEnemiesCnt",
    ] {
        ensure!(metadata[key].as_i64().is_some(), "原生结算缺少有效的 {key}");
    }
    ensure!(
        metadata["standardPlayTime"]
            .as_f64()
            .is_some_and(|at| at > 0.0 && at <= 3600.0),
        "原生结算缺少有效的游戏内时长"
    );
    for key in ["stageId", "levelId"] {
        ensure!(
            metadata.get(key).is_some()
                && output[key] == request[key]
                && (metadata[key].is_null() || metadata[key] == request[key]),
            "原生结算的 {key} 与严格复放输入不一致"
        );
        metadata[key] = request[key].clone();
    }
    let seconds = metadata["saveTime"]
        .as_i64()
        .context("原生结算缺少有效的保存时间")?;
    metadata["saveTime"] = utc_timestamp(seconds)?.into();
    journal["metadata"] = metadata;
    let header = &request["replayHeader"];
    ensure!(
        !stage.starts_with("camp_") || header.get("campaignOnlyVersion").is_some(),
        "剿灭录像缺少原始 campaignOnlyVersion"
    );
    let mut replay = json!({"campaignOnlyVersion":header.get("campaignOnlyVersion").cloned().unwrap_or_else(|| 0.into()),"timestamp":header.get("timestamp").cloned().unwrap_or_else(|| seconds.to_string().into()),"journal":journal});
    if !header["battleMeta"].is_null() {
        replay["battleMeta"] = header["battleMeta"].clone();
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "default_entry",
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default()),
    )?;
    zip.write_all(&serde_json::to_vec(&replay)?)?;
    Ok(STANDARD.encode(zip.finish()?.into_inner()))
}
