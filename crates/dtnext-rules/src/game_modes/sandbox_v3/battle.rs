use anyhow::{ensure, Context as _, Result};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

use super::{
    bag, list, number, stage, string, BagSlot, Context, GAME_FINISH, GAP_REPORT, INIT_GAP,
    IN_BATTLE, NORM_GAP,
};

const CONSTRUCTION_BASE_DESTROYED: i64 = 2;
const QUIT: i64 = 4;

fn step<T>(result: Result<T>, name: &'static str) -> Result<T> {
    result.context(super::FinishStage(name))
}

pub(super) fn start(ctx: &mut Context<'_>) -> Result<Value> {
    let (node, config) = stage(ctx)?;
    let current = &ctx.save["current"];
    let day = int(&current["game"], "day")?;
    let state = int(current, "state")?;
    ensure!(
        matches!(state, INIT_GAP | NORM_GAP | IN_BATTLE),
        "当前阶段无法开始建设"
    );
    ensure!((1..=number(&config["maxDay"])).contains(&day), "建设日无效");
    if state == INIT_GAP {
        ensure!(
            list(&current["troop"]["slots"])
                .iter()
                .filter(|slot| !slot.is_null())
                .count() as i64
                >= number(&config["initialRecruitNum"]),
            "初始招募未完成"
        );
    }
    let pending = &ctx.private["battle"];
    if state == IN_BATTLE
        && pending["day"] == day
        && pending["nodeId"] == current["nodeId"]
        && pending["run"] == current["game"]["idx"]
        && pending["id"].is_string()
    {
        return Ok(start_response(pending));
    }

    let stage_id = string(node, "stageId")?;
    let shop_id = list(&ctx.data["stageShopListData"][stage_id])
        .iter()
        .filter(|shop| shop["shopType"] == "BATTLE" || shop["shopType"] == 2)
        .min_by_key(|shop| number(&shop["priority"]))
        .and_then(|shop| shop["shopId"].as_str())
        .unwrap_or_default();
    let sequence = number(&ctx.private["battleSeq"])
        .max(0)
        .checked_add(1)
        .context("重启锚点战斗序号已耗尽")?;
    let id = battle_id(ctx, sequence as u64, stage_id);
    let login_time = dtnext_rules_core::report::login_time_of(ctx.player);
    let pending = json!({
        "id": id,
        "loginTime": login_time,
        "day": day,
        "nodeId": current["nodeId"],
        "run": current["game"]["idx"],
        "shopId": shop_id,
    });
    let response = start_response(&pending);
    ctx.private["battleSeq"] = json!(sequence);
    ctx.private["battle"] = pending;
    ctx.save["current"]["troop"]["currentRecruit"] = json!([]);
    ctx.save["current"]["state"] = json!(IN_BATTLE);
    Ok(response)
}

fn battle_id(ctx: &Context<'_>, sequence: u64, stage_id: &str) -> String {
    let hi = crate::tower::tower_seed(ctx.uid, sequence, ctx.now, stage_id);
    let lo = crate::tower::tower_seed(ctx.uid, sequence, ctx.now, ctx.topic);
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        hi >> 32,
        (hi >> 16) & 0xffff,
        hi & 0xfff,
        ((lo >> 48) & 0x3fff) | 0x8000,
        lo & 0xffffffffffff,
    )
}

fn start_response(pending: &Value) -> Value {
    json!({"result": 0, "battleId": pending["id"], "battleShopId": pending["shopId"]})
}

fn finish_response() -> Value {
    json!({
        "result": 0, "apFailReturn": 0, "itemReturn": [], "rewards": [],
        "unusualRewards": [], "overrideRewards": [], "additionalRewards": [],
        "diamondMaterialRewards": [], "furnitureRewards": [],
    })
}

pub(super) fn finish(ctx: &mut Context<'_>, request: &Value) -> Result<Value> {
    let encoded = string(request, "data")?;
    let login_time = dtnext_rules_core::report::login_time_of(ctx.player);
    let previous = &ctx.private["lastBattle"];
    let pending = &ctx.private["battle"];
    let battle_id = step(report_id(encoded, pending, previous, login_time), "report_id")?;
    if previous["id"] == battle_id {
        return Ok(finish_response());
    }
    let current = &ctx.save["current"];
    ensure!(
        current["state"] == IN_BATTLE
            && current["game"]["day"] == pending["day"]
            && current["nodeId"] == pending["nodeId"]
            && current["game"]["idx"] == pending["run"]
            && pending["id"] == battle_id,
        super::FinishStage("pending_identity")
    );
    ensure!(
        matches!(&request["battleData"]["isCheat"], Value::Null)
            || matches!(request["battleData"]["isCheat"].as_str(), Some("" | "0")),
        super::FinishStage("anti_cheat")
    );

    let (_, config) = step(stage(ctx), "stage")?;
    let output = &request["sandboxV3Data"];
    let snapshot = &output["saveData"];
    let mut save = step(project_save(snapshot), "save_data")?;
    let day = int(&save, "day")?;
    ensure!(current["game"]["day"] == day && day > 0, super::FinishStage("save_day"));
    let power = int(&save, "powerValue")?;
    let pros = int(&save, "prosperity")?;
    let aesthetics = int(&save, "aesthetics")?;
    let give_up = step(int(output, "giveUp"), "give_up_field")?;
    ensure!(give_up <= 1, super::FinishStage("give_up_range"));
    let finish_type = step(optional_int(&output["statis"], "finishType"), "finish_type_field")?;
    ensure!((0..=QUIT).contains(&finish_type), super::FinishStage("finish_type_range"));
    let defeated = give_up != 0 || matches!(finish_type, CONSTRUCTION_BASE_DESTROYED | QUIT);
    let success = !defeated && power >= int(config, "targetPowerValue")?;
    let day_target = list(&config["dayTargetValues"])
        .get((day - 1) as usize)
        .and_then(Value::as_i64)
        .context("缺少每日建设指标")?;
    let advances = !defeated && !success && day < int(config, "maxDay")? && power >= day_target;

    let mut bag = step(battle_bag(ctx, snapshot), "battle_bag")?;
    let unlocks = step(unlock_indices(current, snapshot), "unlock_indices")?;
    let tasks_completed = step(completed_tasks(ctx.data, &current["save"], &mut save), "completed_tasks")?;
    let npc = step(npc_dialogues(ctx, &output["npcOutput"]), "npc_dialogues")?;
    let box_count = optional_int(output, "boxDrop")?;
    let box_max = number(&ctx.data["gameConst"]["luckyRewardMax"]).max(0);
    ensure!(box_count <= box_max, "幸运掉落数量无效");
    let box_total = number(&ctx.private["boxDrop"])
        .saturating_add(box_count)
        .min(box_max.saturating_mul(day));
    let new_bosses = number(&save["enemyDeathCountByLevel"]["2"])
        .saturating_sub(number(&current["save"]["enemyDeathCountByLevel"]["2"]))
        .max(0);
    for key in ["enemyDeathCountByLevel", "enemyDeathCountByTag"] {
        if let Some(old) = current["save"][key].as_object() {
            for (kind, count) in old {
                if number(count) > number(&save[key][kind]) {
                    save[key][kind] = count.clone();
                }
            }
        }
    }

    let daily_report = if advances {
        let stat_params = string(config, "statParams")?;
        let ratio = ctx.data["paramData"][stat_params]["aesthParams"][day.to_string()]
            .as_f64()
            .context("缺少每日美观度换算系数")?;
        let coin = string(&ctx.data["gameConst"], "aestheticsRewardItem")?;
        let coin_count = ((aesthetics as f64 * ratio).floor() as i64).clamp(0, i32::MAX.into());
        super::add_count(&mut bag["coin"], coin, coin_count, i32::MAX.into())?;
        json!({
            "gainPower": power.saturating_sub(number(&current["game"]["power"])).max(0),
            "pros": pros, "aesth": aesthetics, "aesthCoin": coin_count,
            "weather": super::world::weather(ctx, number(&ctx.private["run"]), day + 1)?,
        })
    } else {
        Value::Null
    };

    ctx.private["lastBattle"] = ctx.private["battle"].take();
    ctx.private["boxDrop"] = json!(box_total);
    ctx.private["runSuccess"] = json!(success);
    ctx.private["taskCount"] =
        json!(number(&ctx.private["taskCount"]).saturating_add(tasks_completed));
    ctx.private["bossCount"] = json!(number(&ctx.private["bossCount"]).saturating_add(new_bosses));
    ctx.private["battleNpc"] = npc;
    let current = &mut ctx.save["current"];
    current["state"] = json!(if advances { GAP_REPORT } else { GAME_FINISH });
    current["game"]["power"] = json!(power);
    current["game"]["pros"] = json!(pros);
    current["game"]["aesth"] = json!(aesthetics);
    current["save"] = save;
    current["map"]["unlockIndex"] = json!(unlocks);
    current["bag"] = bag;
    current["dailyReport"] = daily_report;
    step(super::world::record_battle_statistics(ctx, &output["statis"]), "statistics")?;
    Ok(finish_response())
}

fn report_id(encoded: &str, pending: &Value, previous: &Value, login_time: i64) -> Result<String> {
    let keys = [
        pending["loginTime"].as_i64(),
        previous["loginTime"].as_i64(),
        Some(login_time),
    ];
    let mut tried = BTreeSet::new();
    keys.into_iter()
        .flatten()
        .filter(|key| tried.insert(*key))
        .find_map(|key| {
            let report = dtnext_rules_core::report::decrypt_battle_data(encoded, key).ok()?;
            report["battleId"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        })
        .context("重启锚点战报解密失败或缺少战斗编号")
}

fn int(value: &Value, key: &str) -> Result<i64> {
    value[key]
        .as_i64()
        .filter(|&n| (0..=i32::MAX.into()).contains(&n))
        .with_context(|| format!("建设战报 {key} 无效"))
}

fn optional_int(value: &Value, key: &str) -> Result<i64> {
    if value[key].is_null() {
        Ok(0)
    } else {
        int(value, key)
    }
}

fn project_save(snapshot: &Value) -> Result<Value> {
    const ROWS: &[&str] = &[
        "charSaves",
        "resSaves",
        "predefineLikeSave",
        "roomSave",
        "enemyDeathSave",
        "importantEnemySave",
        "processorSaves",
        "levelRandomSaves",
        "animalSaves",
        "summonEnemiesSaves",
        "serviceSaves",
    ];
    const OBJECTS: &[&str] = &["milestoneSave", "taskSave", "relicSaves", "shopEntryPos"];
    let mut save = Map::new();
    for &key in ROWS {
        let value = &snapshot[key];
        if !value.is_null() {
            ensure!(
                value
                    .as_array()
                    .is_some_and(|rows| rows.iter().all(Value::is_object)),
                "建设战报 {key} 无效"
            );
            save.insert(key.to_owned(), value.clone());
        }
    }
    for &key in OBJECTS {
        let value = &snapshot[key];
        if !value.is_null() {
            ensure!(value.is_object(), "建设战报 {key} 无效");
            save.insert(key.to_owned(), value.clone());
        }
    }
    for key in ["day", "powerValue", "prosperity", "aesthetics"] {
        save.insert(key.to_owned(), json!(int(snapshot, key)?));
    }
    save.insert(
        "decimalPowerValue".to_owned(),
        json!(optional_int(snapshot, "decimalPowerValue")?),
    );
    for key in ["enemyDeathCountByLevel", "enemyDeathCountByTag"] {
        if let Some(value) = snapshot.get(key).filter(|value| !value.is_null()) {
            let counts = value
                .as_object()
                .with_context(|| format!("建设战报 {key} 无效"))?;
            for name in counts.keys() {
                ensure!(
                    key != "enemyDeathCountByLevel" || matches!(name.as_str(), "0" | "1" | "2"),
                    "击杀等级无效"
                );
                int(value, name)?;
            }
            save.insert(key.to_owned(), value.clone());
        }
    }
    if !snapshot["showedPredefinedAlias"].is_null() {
        let aliases = snapshot["showedPredefinedAlias"]
            .as_array()
            .context("预定义标记清单无效")?;
        ensure!(aliases.iter().all(Value::is_string), "预定义标记无效");
        save.insert("showedPredefinedAlias".to_owned(), json!(aliases));
    }
    Ok(Value::Object(save))
}

fn battle_bag(ctx: &Context<'_>, snapshot: &Value) -> Result<Value> {
    let items = snapshot["itemSave"]
        .as_array()
        .context("缺少建设物资快照")?;
    let mut bag = bag::empty();
    let mut seen = BTreeSet::new();
    for item in items {
        let id = string(item, "itemId")?;
        let count = int(item, "cnt")?;
        ensure!(seen.insert(id), "建设物资快照存在重复道具 {id}");
        let kind = string(&ctx.items[id], "itemType")?;
        if count == 0 {
            continue;
        }
        let slot = BagSlot::for_label(kind).with_context(|| format!("建设物资类型无效 {kind}"))?;
        if slot.is_collection() {
            super::add_unique(&mut bag[slot.key()], json!(id))?;
        } else {
            bag[slot.key()][id] = json!(count);
        }
    }
    let order = &snapshot["relicItemOrder"];
    if !order.is_null() {
        let order = order.as_array().context("收藏品获取顺序无效")?;
        ensure!(order.iter().all(Value::is_string), "收藏品编号无效");
        let relics = bag["relic"].as_array_mut().context("缺少收藏品存档")?;
        let priority = |relic: &Value| {
            order
                .iter()
                .position(|entry| entry == relic)
                .unwrap_or(usize::MAX)
        };
        relics.sort_by_key(priority);
    }
    Ok(bag)
}

fn npc_dialogues(ctx: &Context<'_>, outputs: &Value) -> Result<Value> {
    let mut progress = ctx.private["battleNpc"].clone();
    if outputs.is_null() {
        return Ok(progress);
    }
    for output in outputs.as_array().context("建设对话结果无效")? {
        let id = string(output, "npcId")?;
        let dialogue = int(output, "dialogue")?;
        let npc = &ctx.data["npcData"][id];
        ensure!(
            npc["npcType"] == 0 && npc["dialogIds"][dialogue.to_string()].is_string(),
            "建设对话不属于已配置的外勤访客"
        );
        let finished = match &output["isFinished"] {
            Value::Null => false,
            value => value.as_bool().context("建设对话完成标记无效")?,
        };
        let choices = &output["choice"];
        ensure!(
            choices.is_null()
                || choices
                    .as_array()
                    .is_some_and(|rows| rows.iter().all(Value::is_string)),
            "建设对话选择无效"
        );
        let previous = &progress[id];
        let previous_finished = previous["isFinished"].as_bool().unwrap_or(false);
        if (finished, dialogue) >= (previous_finished, number(&previous["dialogue"])) {
            progress[id] = json!({
                "npcId": id, "dialogue": dialogue,
                "choice": list(choices), "isFinished": finished,
            });
        }
    }
    Ok(progress)
}

fn unlock_indices(current: &Value, snapshot: &Value) -> Result<BTreeSet<i64>> {
    let map = &current["map"];
    let substage = map["subStage"].as_array().context("建设区块未初始化")?;
    let mut indices = BTreeSet::new();
    let existing = list(&map["unlockIndex"])
        .iter()
        .chain(list(&map["initIndex"]));
    let unlocked = snapshot.get("unlockIndex").filter(|value| !value.is_null());
    ensure!(unlocked.is_none_or(Value::is_array), "建设区块索引无效");
    let unlocked = unlocked.map_or(&[][..], list);
    let rooms = list(&snapshot["roomSave"])
        .iter()
        .map(|room| &room["index"]);
    for raw in existing.chain(unlocked).chain(rooms) {
        let index = raw
            .as_i64()
            .filter(|&index| {
                usize::try_from(index)
                    .ok()
                    .and_then(|i| substage.get(i))
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty())
            })
            .context("建设区块索引超出本局地图")?;
        indices.insert(index);
    }
    Ok(indices)
}

fn completed_tasks(data: &Value, old_save: &Value, save: &mut Value) -> Result<i64> {
    let old = list(&old_save["taskSave"]["finished"]);
    let new = &save["taskSave"]["finished"];
    if new.is_null() && old.is_empty() {
        return Ok(0);
    }
    ensure!(new.is_null() || new.is_array(), "建设任务进度无效");
    let mut seen = old
        .iter()
        .filter_map(Value::as_str)
        .collect::<BTreeSet<_>>();
    let mut merged = old.to_vec();
    for item in list(new) {
        let id = item.as_str().context("建设任务编号无效")?;
        ensure!(data["taskData"].get(id).is_some(), "未知的建设任务 {id}");
        if seen.insert(id) {
            merged.push(item.clone());
        }
    }
    let completed = merged.len().saturating_sub(old.len()) as i64;
    save["taskSave"]["finished"] = json!(merged);
    Ok(completed)
}
