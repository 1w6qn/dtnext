use super::{simulation, Context};
use crate::{config::merge, protocol::md5};
use aes::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
use anyhow::{ensure, Context as _, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use md5::{Digest, Md5};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
};
use zip::ZipArchive;

mod copilot;
mod native;

const STATS_HASH: &str = "62AE221E4C5D4CAD4B851D7380F4ED2C";

fn envelope(payload: &Value, login: i64) -> Result<String> {
    let key = Md5::digest(format!("pM6Umv*^hVQuB6t&{login}"));
    let iv = rand::random::<[u8; 16]>();
    let mut buf = serde_json::to_vec(payload)?;
    let n = buf.len();
    buf.resize(n + 16, 0);
    let encrypted = cbc::Encryptor::<aes::Aes128>::new(&key, &iv.into())
        .encrypt_padded_mut::<Pkcs7>(&mut buf, n)
        .map_err(|_| anyhow::anyhow!("战报封装失败"))?;
    Ok(hex::encode(encrypted) + &hex::encode(iv))
}

fn login_time(ctx: &Context) -> Result<i64> {
    ctx.data["pushFlags"]["status"]
        .as_i64()
        .filter(|t| *t > 0)
        .context("当前会话缺少 pushFlags.status")
}

pub(super) fn finish(
    ctx: &Context,
    mode: &str,
    result: &Value,
    battle_id: &str,
    begin_ts: i64,
) -> Result<Value> {
    ensure!(result["win"] == true, "战斗未通过，无可用结算数据");
    let login = login_time(ctx)?;
    let time = result["completeTime"]
        .as_f64()
        .filter(|v| v.is_finite() && *v > 0.0)
        .context("战斗时长未知")?;
    let killed = result["killedEnemies"].as_u64().context("战斗缺少击杀数")?;
    let left = result["remainingLife"]
        .as_i64()
        .context("战斗缺少剩余生命值")?;
    let mut stats = json!({
        "unnatrualRecoveredCost":0,"charStats":[],"enemyStats":[],"skillTrigStats":[],
        "charAdvancedStats":{},"enemyAdvancedStats":{},"runeAdvancedStats":[],"rlBuffAdvancedStats":[],
        "extraBattleInfoStats":{},"extraBattleInfoSubStats":[],"charList":{},"enemyList":{},"runeList":[],"rlBuffList":[],
        "checkKilledCnt":1,"totalHeal":0,"totalDamage":0,"fixedPlayTime":(time*2000.0).round() as u64,
        "restartCompleteTimeList":[],"extraInfo":{},"extraBattleInfo":{},"clientAntiCheatLog":{},"idList":[],
        "packedRuneDataList":null,"autoReplayCancelled":0
    });
    ensure!(result["stats"].is_object(), "战斗缺少统计");
    merge(&mut stats, &result["stats"]);
    if let Some(old) = result["statsBeginTs"].as_i64() {
        if let Some(chars) = stats["charList"].as_object_mut() {
            for row in chars.values_mut() {
                if let Some(ts) = row[2][0].as_f64() {
                    row[2][0] = json!(ts + (begin_ts - old) as f64);
                }
            }
        }
    }
    merge(
        &mut stats,
        &json!({"beginTs":begin_ts,"endTs":ctx.now().max(begin_ts),
        "access":md5(format!("{STATS_HASH}{login}")).to_uppercase(),"hash":STATS_HASH,
        "packageName":"com.hypergryph.arknights","killedEnemiesCnt":killed,"leftHp":left}),
    );
    let complete = &result["completeTime"];
    let tag = STANDARD.encode(
        battle_id
            .bytes()
            .map(|b| b.wrapping_add(7))
            .collect::<Vec<_>>(),
    );
    let mut payload = json!({"battleId":battle_id,"completeState":3,
        "killCnt":killed,"battleData":{"completeTime":complete,"stats":stats,"isCheat":tag}});
    if matches!(mode, "quest" | "campaign") {
        merge(
            &mut payload,
            &json!({"interrupt":0,"giveUp":0,"percent":100,
            "validKillCnt":result["validKilledEnemiesCnt"].as_u64().unwrap_or(killed),"currentIndex":0,"platform":1}),
        );
    }
    let mut body = json!({"data":envelope(&payload,login)?});
    if mode != "tower" {
        body["battleData"] = json!({"stats":{},"isCheat":tag,"completeTime":complete});
    }
    if mode == "roguelike" {
        body["battleLog"] = json!("");
        body["rlv2Data"] = json!({"battleSnapshot":""});
    }
    Ok(body)
}

pub(super) fn simulate(
    ctx: &mut Context,
    mode: &str,
    stage_id: &str,
    squad: &Value,
    buffs: &Value,
) -> Result<Value> {
    let begin = ctx.now();
    let result = simulation::solve(ctx, mode, stage_id, squad, buffs)?;
    ensure!(
        result["win"] == true,
        "{stage_id} 模拟未通过，漏怪 {}，剩余生命 {}",
        result["missedEnemies"],
        result["remainingLife"]
    );
    let battle_id = buffs["battle"]["battleId"]
        .as_str()
        .or(buffs["battleId"].as_str())
        .unwrap_or_default();
    finish(ctx, mode, &result, battle_id, begin)
}

fn decode_replay(encoded: &str) -> Result<Value> {
    let bytes = STANDARD.decode(encoded).context("无法解码录像")?;
    let mut zip = ZipArchive::new(Cursor::new(bytes)).context("录像缺少压缩数据")?;
    let entry = zip
        .by_name("default_entry")
        .context("录像缺少 default_entry")?;
    ensure!(entry.size() <= 32 * 1024 * 1024, "录像超出大小限制");
    Ok(serde_json::from_reader(entry.take(32 * 1024 * 1024))?)
}

fn slots(journal: &Value) -> Result<Vec<Value>> {
    let squad = journal["squad"].as_array().context("录像里没有编队")?;
    ensure!(!squad.is_empty() && squad.len() <= 12, "录像编队人数无效");
    let mut slots = Vec::new();
    for c in squad {
        if c.is_null() {
            slots.push(Value::Null);
            continue;
        }
        let id = c["charInstId"]
            .as_i64()
            .filter(|n| *n > 0)
            .context("录像缺少干员实例")?;
        let equip = c["uniequipId"].as_str().filter(|s| !s.is_empty());
        let mut slot = json!({"charInstId":id,"skillIndex":c["skillIndex"],"currentEquip":equip});
        if let Some(tmpl) = c["tmplId"].as_str().filter(|s| !s.is_empty()) {
            slot["currentTmpl"] = json!(tmpl);
            slot["tmpl"] = json!({(tmpl):{"skillIndex":c["skillIndex"],"currentEquip":equip}});
        }
        slots.push(slot);
    }
    ensure!(slots.iter().any(|v| !v.is_null()), "录像编队为空");
    slots.resize(12, Value::Null);
    Ok(slots)
}

fn spawn_stats(journal: &Value) -> Value {
    let mut ops: BTreeMap<&str, BTreeSet<i64>> = BTreeMap::new();
    for op in journal["logs"].as_array().into_iter().flatten() {
        let sign = &op["signiture"];
        if let Some(id) = sign["charId"].as_str() {
            ops.entry(id)
                .or_default()
                .insert(sign["uniqueId"].as_i64().unwrap_or(-1));
        }
    }
    Value::Array(ops.into_iter().map(|(id,entries)|json!({"Key":{"charId":id,"counterType":"SPAWN"},"Value":entries.len()})).collect())
}

fn replay_result(ctx: &mut Context, stage: &str, mode: &str, log: &Value) -> Result<Value> {
    let journal = &log["journal"];
    let meta = &journal["metadata"];
    ensure!(meta["stageId"] == stage, "录像关卡与 {stage} 不一致");
    let configured = ctx.config["battleLog"][stage].clone();
    let derived = ctx.plan["deriveBattleData"] != false;
    let killed = meta["killedEnemiesCnt"]
        .as_u64()
        .context("录像缺少击杀数")?;
    let left = meta["remainingLifePoint"]
        .as_i64()
        .context("录像缺少剩余生命值")?;
    // 录像中的胜利标志为 1，结算的三星完成状态为 3。旧摘要缺省胜利标志时写入 3。
    ensure!(
        left > 0 && matches!(meta["gameResult"].as_i64(), Some(1 | 3)),
        "该关录像未通过或缺少战果"
    );
    let raw = meta["standardPlayTime"].as_f64().unwrap_or_default();
    let time = if raw > 3600.0 { raw / 1000.0 } else { raw };
    let time = if time > 0.0 {
        time
    } else {
        configured["completeTime"].as_f64().unwrap_or_default()
    };
    ensure!(time.round() > 0.0 && time <= 3600.0, "录像的战斗时长无效");
    let mut stats =
        json!({"charStats":spawn_stats(journal),"fixedPlayTime":(time*2000.0).round() as i64});
    let mut base = None;
    if derived {
        if let Some(fields) = native::replay(ctx, stage, log)? {
            merge(&mut stats, &fields);
            base = Some(0);
        } else if ctx.plan["simulateBattleData"] != false {
            let plan = copilot::apply(ctx, stage, log)?;
            let sim =
                simulation::solve(ctx, mode, stage, plan.as_ref().unwrap_or(log), &Value::Null);
            match sim {
                Ok(sim)
                    if sim["win"] == true
                        && sim["killedEnemies"] == killed
                        && sim["missedEnemies"].as_u64().unwrap_or(0)
                            == meta["missedEnemiesCnt"].as_u64().unwrap_or(0)
                        && sim["stats"].is_object() =>
                {
                    merge(&mut stats, &sim["stats"]);
                    base = sim["statsBeginTs"].as_i64();
                }
                Ok(_) => ctx.detail("模拟击杀或漏怪与录像不符，采用录像统计"),
                Err(e) => ctx.detail(format!("模拟不可用，采用录像统计（{e}）")),
            }
        }
    } else {
        ensure!(
            configured["stats"]
                .as_object()
                .is_some_and(|v| !v.is_empty()),
            "{stage} 没有已配置的战斗统计"
        );
    }
    if let Some(fields) = configured["stats"].as_object() {
        for (k, v) in fields {
            if k == "charList" {
                base = configured["stats"]["beginTs"].as_i64();
            }
            stats[k] = v.clone();
        }
    }
    stats["fixedPlayTime"] = json!((time * 2000.0).round() as i64);
    Ok(
        json!({"win":true,"killedEnemies":killed,"validKilledEnemiesCnt":meta["validKilledEnemiesCnt"],
        "remainingLife":left,"completeTime":time.round() as i64,"stats":stats,"statsBeginTs":base}),
    )
}

pub(super) fn preview(ctx: &mut Context, mode: &str, stage: &str) -> Result<()> {
    if !ctx.offline() || ctx.battle_replays[stage].is_null() {
        return Ok(());
    }
    let input = ctx.battle_replays[stage].take();
    let log = if let Some(encoded) = input.as_str().or(input["battleReplay"].as_str()) {
        decode_replay(encoded)?
    } else {
        input
    };
    slots(&log["journal"])?;
    let result = replay_result(ctx, stage, mode, &log)?;
    ctx.detail(format!(
        "{stage} 录像记录为通关，击杀 {}，剩余生命 {}，时长 {} 秒",
        result["killedEnemies"], result["remainingLife"], result["completeTime"]
    ));
    ctx.metrics["replays"][stage] = json!({
        "killedEnemies":result["killedEnemies"],"remainingLife":result["remainingLife"],
        "completeTime":result["completeTime"],"totalDamage":result["stats"]["totalDamage"],
        "totalHeal":result["stats"]["totalHeal"]
    });
    Ok(())
}

pub(super) fn replay(ctx: &mut Context, mode: &str, stage: &str, times: i64) -> Result<Value> {
    ensure!(!ctx.dry, "演练禁止启动战斗");
    login_time(ctx)?;
    let response = ctx.read("/quest/getBattleReplay", json!({"stageId":stage}))?;
    let log = decode_replay(
        response["battleReplay"]
            .as_str()
            .context("未找到可代理录像，请先手动三星通关")?,
    )?;
    let squad = slots(&log["journal"])?;
    let result = replay_result(ctx, stage, mode, &log)?;
    let begin = ctx.now();
    let mut body = json!({"usePracticeTicket":0,"stageId":stage,"squad":{"squadId":"0","name":"","slots":squad},
        "assistFriend":null,"isReplay":1,"startTs":begin});
    let prefix = if mode == "campaign" {
        "/campaignV2"
    } else {
        let multiple = if times > 1 {
            json!({"battleTimes":times})
        } else {
            Value::Null
        };
        merge(
            &mut body,
            &json!({"isRetro":0,"pry":0,"battleType":if times>1{2}else{0},"multiple":multiple}),
        );
        "/quest"
    };
    let started = std::time::Instant::now();
    let start = ctx.post(&format!("{prefix}/battleStart"), body)?;
    let id = start["battleId"]
        .as_str()
        .filter(|v| !v.is_empty())
        .context("开战响应缺少 battleId")?;
    let wait = result["completeTime"]
        .as_u64()
        .unwrap()
        .min(ctx.plan["maxWaitSeconds"].as_u64().unwrap_or(600).max(1));
    ctx.detail(format!("{stage} × {times}，代理作战等待 {wait} 秒"));
    ctx.wait(wait)?;
    let data = finish(ctx, mode, &result, id, begin)?;
    let response = ctx.post(&format!("{prefix}/battleFinish"), data)?;
    let elapsed = started.elapsed().as_secs();
    let n = ctx.metrics["waitSeconds"].as_u64().unwrap_or_default() + wait;
    let actual = ctx.metrics["elapsedSeconds"].as_u64().unwrap_or_default() + elapsed;
    ctx.metrics["waitSeconds"] = json!(n);
    ctx.metrics["elapsedSeconds"] = json!(actual);
    ctx.detail(format!("{stage} × {times} 结算完成，实际耗时 {elapsed} 秒"));
    Ok(response)
}
