//! 官服账号、卡池计数与录像索引的只读展示摘要。

use dtnext_data::Package;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

fn number(value: &Value) -> i64 {
    value.as_i64().unwrap_or(0)
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// 账号类标识在官服载荷里可能是数字，也可能是字符串。
pub(super) fn id_text(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(value) if value.as_u64().is_some() => value.as_u64().unwrap_or_default().to_string(),
        _ => String::new(),
    }
}

/// 只读摘要：账号概况、抽卡保底、可导出录像的关卡。
pub(super) fn summarize(user: &Value, package: Option<&Package>) -> Value {
    let status = user.get("status").cloned().unwrap_or_else(|| json!({}));
    let characters = package.and_then(|package| package.keys("character_table", "Characters"));
    let mut six_star = 0;
    let mut elite2 = 0;
    let mut operators = 0;
    if let Some(chars) = user["troop"]["chars"].as_object() {
        operators = chars.len();
        for character in chars.values() {
            if number(&character["evolvePhase"]) >= 2 {
                elite2 += 1;
            }
            let Some(id) = character.get("charId").and_then(Value::as_str) else {
                continue;
            };
            let rarity = package
                .and_then(|package| package.record("character_table", "Characters", id))
                .and_then(|record| record.i64("Rarity"));
            if rarity == Some(5) {
                six_star += 1;
            }
        }
    }
    let mut cleared = 0;
    let mut replays = Vec::new();
    if let Some(stages) = user["dungeon"]["stages"].as_object() {
        for (stage_id, stage) in stages {
            if number(&stage["completeTimes"]) > 0 {
                cleared += 1;
            }
            if number(&stage["hasBattleReplay"]) <= 0 {
                continue;
            }
            let record =
                package.and_then(|package| package.record("stage_table", "Stages", stage_id));
            replays.push(json!({
                "stageId": stage_id,
                "code": record.as_ref().and_then(|record| record.str("Code")).unwrap_or(stage_id),
                "name": record.as_ref().and_then(|record| record.str("Name")).unwrap_or(""),
            }));
        }
    }
    replays.sort_by(|a, b| text(a, "code").cmp(text(b, "code")));
    let replay_count = replays.len();
    replays.truncate(60);

    let account = json!({
        "uid": id_text(&status, "uid"),
        "nickname": text(&status, "nickname"),
        "level": number(&status["level"]),
        "exp": number(&status["exp"]),
        "ap": number(&status["ap"]),
        "maxAp": number(&status["maxAp"]),
        "gold": number(&status["gold"]),
        "originium": number(&status["androidDiamond"]),
        "orundum": number(&status["diamondShard"]),
        "socialPoint": number(&status["socialPoint"]),
        "hggShard": number(&status["hggShard"]),
        "lggShard": number(&status["lggShard"]),
        "recruitLicense": number(&status["recruitLicense"]),
        "gachaTicket": number(&status["gachaTicket"]),
        "registerTs": number(&status["registerTs"]),
        "lastOnlineTs": number(&status["lastOnlineTs"]),
        "operators": operators,
        "sixStar": characters.map(|_| six_star),
        "elite2": elite2,
        "clearedStages": cleared,
        "replayStages": replay_count,
    });

    let gacha = summarize_gacha(user, package);
    json!({
        "account": account,
        "gacha": gacha,
        "replays": replays,
        "stageCount": replay_count,
    })
}

/// 抽卡保底：官方没有逐抽历史接口，这里只有各池的保底计数。
fn summarize_gacha(user: &Value, package: Option<&Package>) -> Vec<Value> {
    let gacha = &user["gacha"];
    let mut pools: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    for (field, section) in [
        ("normal", "normal"),
        ("attain", "attain"),
        ("single", "single"),
        ("limit", "limit"),
    ] {
        let Some(section) = gacha.get(section).and_then(Value::as_object) else {
            continue;
        };
        for (pool_id, values) in section {
            if !pools.contains_key(pool_id) {
                pools.insert(pool_id.clone(), base_pool(pool_id, package));
            }
            let Some(pool) = pools.get_mut(pool_id) else {
                continue;
            };
            match field {
                "normal" => {
                    pool.insert("pulls".into(), json!(number(&values["cnt"])));
                    pool.insert("fiveStarMax".into(), json!(number(&values["maxCnt"])));
                    pool.insert(
                        "fiveStarUsed".into(),
                        json!(values["avail"].as_bool().unwrap_or(false)),
                    );
                }
                "attain" => {
                    pool.insert(
                        "attain6Count".into(),
                        json!(number(&values["attain6Count"])),
                    );
                }
                "single" => {
                    pool.insert(
                        "singleEnsureCnt".into(),
                        json!(number(&values["singleEnsureCnt"])),
                    );
                    let id = text(values, "singleEnsureChar");
                    let name = package
                        .and_then(|package| package.record("character_table", "Characters", id))
                        .and_then(|record| record.str("Name"))
                        .unwrap_or(id);
                    pool.insert("singleEnsureChar".into(), json!(name));
                }
                _ => {
                    pool.insert("freeRemaining".into(), json!(number(&values["leastFree"])));
                }
            }
        }
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or_default();
    let mut out: Vec<Value> = pools
        .into_iter()
        .map(|(_, mut pool)| {
            let open = match (
                pool.get("openTs").and_then(Value::as_i64),
                pool.get("endTs").and_then(Value::as_i64),
            ) {
                (Some(open), Some(end)) if open > 0 && end > 0 => Some(open <= now && end > now),
                _ => None,
            };
            pool.insert("open".into(), json!(open));
            Value::Object(pool)
        })
        .collect();
    out.sort_by(|a, b| {
        let rank = |pool: &Value| match pool["open"].as_bool() {
            Some(true) => 0,
            None => 1,
            Some(false) => 2,
        };
        rank(a)
            .cmp(&rank(b))
            .then(number(&b["pulls"]).cmp(&number(&a["pulls"])))
            .then(text(a, "poolId").cmp(text(b, "poolId")))
    });
    out
}

fn base_pool(id: &str, package: Option<&Package>) -> Map<String, Value> {
    let mut pool = Map::new();
    pool.insert("poolId".into(), json!(id));
    pool.insert("name".into(), json!(id));
    if let Some(record) =
        package.and_then(|package| package.record("gacha_table", "GachaPoolClient", id))
    {
        pool.insert(
            "name".into(),
            json!(record.str("GachaPoolName").unwrap_or(id)),
        );
        pool.insert("openTs".into(), json!(record.i64("OpenTime").unwrap_or(0)));
        pool.insert("endTs".into(), json!(record.i64("EndTime").unwrap_or(0)));
    }
    pool
}
