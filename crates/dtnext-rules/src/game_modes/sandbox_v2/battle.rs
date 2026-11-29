mod challenge;
mod raid;
mod rift;
mod settlement;

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context as _, Result, bail, ensure};
use serde_json::{Value, json};

use super::{Action, Context, economy, world};
use crate::grant::{self, RewardBundle};

pub(super) use rift::reserve_rift;

pub(super) fn apply(ctx: &mut Context<'_>, action: Action, req: &Value) -> Result<Value> {
    match action {
        Action::SetSquad => set_squad(ctx, req),
        Action::BattleStart => start(ctx, req, false),
        Action::MonthBattleStart => start(ctx, req, true),
        Action::BattleFinish => finish(ctx, req, false),
        Action::MonthBattleFinish => finish(ctx, req, true),
        Action::RiftCreate
        | Action::RiftClose
        | Action::RiftSetDifficulty
        | Action::RiftSetTeam
        | Action::RiftSettle => rift::apply(ctx, action, req),
        Action::EnterChallenge
        | Action::ExitChallenge
        | Action::SettleChallenge
        | Action::GetChallengeReward => challenge::apply(ctx, action, req),
        _ => bail!("无此沙洲遗闻战斗操作"),
    }
}

pub(super) fn advance_day(ctx: &mut Context<'_>, dungeon: &str) -> Result<()> {
    ctx.private["battle"] = Value::Null;
    raid::advance_day(ctx, dungeon)?;
    if dungeon == "rift" {
        rift::advance_day(ctx);
    } else {
        challenge::refresh(ctx);
    }
    Ok(())
}

pub(super) fn refresh_challenge(ctx: &mut Context<'_>) {
    challenge::refresh(ctx);
}

pub(super) fn trigger_raid(
    ctx: &mut Context<'_>,
    dungeon: &str,
    node: &str,
    choice: &str,
) -> Result<()> {
    raid::trigger(ctx, dungeon, node, choice)
}

pub(super) fn spawn_story_raid(
    ctx: &mut Context<'_>,
    group: &str,
    source: &str,
    start: &str,
    target: &str,
    days: i64,
) -> Result<()> {
    raid::spawn_story(ctx, group, source, start, target, days)
}

pub(super) fn refresh_raid_conditions(ctx: &mut Context<'_>) -> Result<()> {
    raid::refresh_conditions(ctx)
}

pub(super) fn ensure_can_advance(ctx: &Context<'_>, dungeon: &str) -> Result<()> {
    ensure!(
        raid::emergency(ctx, dungeon).is_none(),
        "敌袭已抵达驻地，请先迎敌"
    );
    Ok(())
}

fn num(value: &Value) -> i64 {
    value.as_i64().unwrap_or_default()
}

fn flag(value: &Value) -> bool {
    value.as_bool().unwrap_or_else(|| num(value) != 0)
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn strings(value: &Value) -> impl Iterator<Item = &str> {
    list(value).iter().filter_map(Value::as_str)
}

fn array_mut(value: &mut Value) -> &mut Vec<Value> {
    if !value.is_array() {
        *value = json!([]);
    }
    value.as_array_mut().expect("array was initialized")
}

fn object_mut(value: &mut Value) -> &mut serde_json::Map<String, Value> {
    if !value.is_object() {
        *value = json!({});
    }
    value.as_object_mut().expect("object was initialized")
}

fn append_once(array: &mut Value, value: Value) {
    let array = array_mut(array);
    if !array.contains(&value) {
        array.push(value);
    }
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .with_context(|| format!("缺少 {key}"))
}

fn dungeon_key(save: &Value) -> &'static str {
    if flag(&save["status"]["isRift"]) {
        "rift"
    } else {
        "main"
    }
}

fn set_squad(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    let index = req["index"].as_u64().context("缺少编队编号")? as usize;
    let config = &ctx.data["basicConst"];
    let max_squads = num(&config["totalSquadCnt"]).max(0) as usize;
    ensure!(index < max_squads, "编队编号超出范围");
    let slots = req["slots"].as_array().context("缺少编队干员")?;
    let tools = req["tools"].as_array().context("缺少编队工具")?;
    ensure!(
        slots.len() <= num(&config["squadCharCapacity"]) as usize,
        "编队干员过多"
    );
    ensure!(
        tools.len() <= num(&config["toolboxCapacity"]) as usize,
        "工具种类过多"
    );
    let mut seen = BTreeSet::new();
    for slot in slots.iter().filter(|slot| !slot.is_null()) {
        let id = slot["charInstId"].as_i64().context("缺少干员实例编号")?;
        ensure!(
            seen.insert(id) && operator(ctx, id).is_some(),
            "编队干员无效或重复"
        );
        ensure!((0..=2).contains(&num(&slot["skillIndex"])), "技能编号无效");
    }
    let mut seen = BTreeSet::new();
    for item in tools {
        let id = item.as_str().context("工具编号无效")?;
        ensure!(
            seen.insert(id) && ctx.data["itemTrapData"][id].is_object(),
            "编队工具无效或重复"
        );
    }
    let squads = array_mut(&mut ctx.save["troop"]["squad"]);
    if squads.len() <= index {
        squads.resize_with(index + 1, || json!({"slots": [], "tools": []}));
    }
    squads[index] = json!({"slots": slots, "tools": tools});
    Ok(json!({}))
}

fn operator(ctx: &mut Context<'_>, id: i64) -> Option<String> {
    ctx.player
        .get_str(&["troop", "chars", &id.to_string(), "charId"])
}

fn unavailable(save: &Value, id: i64) -> bool {
    list(&save["troop"]["usedChar"]).contains(&json!(id))
        || list(&save["mission"]["squad"]).iter().any(|squad| {
            list(&squad["charInstList"]).contains(&json!(id))
                || list(&squad["chars"]).contains(&json!(id))
                || list(&squad["char"]).contains(&json!(id))
        })
        || list(&save["expedition"]["squad"])
            .iter()
            .any(|squad| list(&squad["charInstList"]).contains(&json!(id)))
        || !flag(&save["status"]["isRift"]) && list(&save["supply"]["char"]).contains(&json!(id))
        || list(&save["supply"]["slots"]).contains(&json!(id))
        || list(&save["supply"]["slot"]).contains(&json!(id))
}

fn month_data<'a>(data: &'a Value, id: &str) -> Option<&'a Value> {
    list(&data["monthRushData"])
        .iter()
        .find(|row| row["monthlyRushId"] == id)
}

fn battle_uuid(ctx: &mut Context<'_>, node: &str) -> String {
    let seq = num(&ctx.private["battleSeq"]).max(0).saturating_add(1);
    ctx.private["battleSeq"] = json!(seq);
    let hi = crate::tower::tower_seed(ctx.uid, seq as u64, ctx.now, node);
    let lo = crate::tower::tower_seed(ctx.uid, seq as u64, ctx.now, ctx.topic);
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        hi >> 32,
        (hi >> 16) & 0xffff,
        hi & 0xfff,
        ((lo >> 48) & 0x3fff) | 0x8000,
        lo & 0xffffffffffff
    )
}

fn start(ctx: &mut Context<'_>, req: &Value, monthly: bool) -> Result<Value> {
    let index = req["squadIdx"].as_i64().context("缺少出战编队")?;
    let dungeon = dungeon_key(&ctx.save);
    let day = num(&ctx.save[dungeon]["game"]["day"]);
    ensure!(day > 0, "演算尚未开始");
    ensure!(
        !monthly || dungeon == "main" && !flag(&ctx.save["status"]["isChallenge"]),
        "当前不能进行战争浪潮"
    );
    ensure!(
        monthly || num(&ctx.save["status"]["state"]) == 1,
        "当前不能出击"
    );
    ensure!(
        num(&ctx.save["challenge"]["status"]) != 2,
        "险途演算已待结算"
    );
    ensure!(
        dungeon != "rift" || num(&ctx.save["riftInfo"]["gameInfo"]["status"]) == 0,
        "陌域已待结算"
    );
    let month = if monthly {
        field(req, "monthRushId")?
    } else {
        ""
    };
    let month_entry = if monthly {
        let entry = month_data(ctx.data, month).context("战争浪潮编号无效")?;
        let full_stored = num(&ctx.basic["fullStoredTime"]);
        let in_period = (num(&entry["startTime"])..=num(&entry["endTime"])).contains(&ctx.now);
        ensure!(
            in_period || full_stored > 0 && ctx.now >= full_stored,
            "该战争浪潮尚未开放"
        );
        Some(entry)
    } else {
        None
    };
    let node = match month_entry {
        Some(entry) => field(entry, "nodeId")?,
        None => field(req, "nodeId")?,
    };
    if !monthly {
        ensure!(
            !world::story_blocks_battle(ctx, dungeon, node),
            "需先处理此处的剧情事件"
        );
        ensure!(
            raid::emergency(ctx, dungeon).is_none_or(|home| home == node),
            "敌袭已抵达驻地，请先迎敌"
        );
    }
    let previous = &ctx.private["battle"];
    if previous["dungeon"] == dungeon
        && previous["node"] == node
        && previous["month"] == month
        && num(&previous["day"]) == day
        && previous["squadIdx"] == index
    {
        return Ok(previous["response"].clone());
    }
    let map_node = &ctx.save[dungeon]["map"]["node"][node];
    ensure!(map_node.is_object(), "演算区块不存在");
    let rush = raid::at_node(&ctx.save[dungeon], node);
    ensure!(
        monthly || num(&map_node["state"]) >= 1 || !rush.is_empty(),
        "演算区块尚未开放"
    );
    let stage_id = field(map_node, "stageId")?.to_string();
    let stage = &ctx.data["stageData"][&stage_id];
    ensure!(stage.is_object(), "区块作战内容缺失");
    let cost = num(&stage[if rush.is_empty() {
        "actionCost"
    } else {
        "actionCostEnemyRush"
    }]);
    let squad = if let Ok(index) = usize::try_from(index) {
        ctx.save["troop"]["squad"]
            .get(index)
            .filter(|squad| squad.is_object())
            .cloned()
            .context("编队不存在")?
    } else {
        ensure!(!monthly && index == -1 && cost == 0, "该区块需要出战编队");
        json!({"slots": [], "tools": []})
    };
    let inst: Vec<i64> = list(&squad["slots"])
        .iter()
        .filter_map(|slot| slot["charInstId"].as_i64())
        .collect();
    let mut operators = Vec::with_capacity(inst.len());
    for &id in &inst {
        ensure!(
            monthly || !unavailable(&ctx.save, id),
            "干员无法在当前生息日出击"
        );
        operators.push(operator(ctx, id).context("出战干员不存在")?);
    }
    let mut runes: Vec<Value> = strings(&squad["tools"])
        .filter_map(|id| {
            ctx.data["itemTrapData"][id]["buffId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| json!(s))
        })
        .collect();
    let max_tool_count = num(&ctx.data["basicConst"]["toolCntLimitInSquad"]).max(0);
    let mut tool_stock = BTreeMap::new();
    for id in strings(&squad["tools"]) {
        if matches!(
            ctx.items[id]["itemType"].as_str(),
            Some("BUILDING" | "TACTICAL")
        ) {
            tool_stock.insert(id, economy::item_count(ctx, id)?.clamp(0, max_tool_count));
        }
    }
    challenge::extra_runes(ctx, &mut runes);
    if dungeon == "rift" {
        rift::extra_runes(ctx, node, &mut runes);
    }
    if let Some(entry) = month_entry {
        if let Some(group) = entry["conditionGroup"].as_str() {
            if ctx.data["runeDatas"][group].is_object() {
                runes.push(json!(group));
            }
        }
    }
    if !monthly {
        let ap = num(&ctx.save[dungeon]["game"]["ap"]);
        ensure!(ap >= cost, "决断点不足");
        if index >= 0 {
            let config = &ctx.data["basicConst"];
            let size_key = if inst.is_empty() {
                "emptySquadDrinkCost"
            } else if inst.len() <= num(&config["miniSquadCharCapacity"]) as usize {
                "miniSquadDrinkCost"
            } else {
                "normalSquadDrinkCost"
            };
            let drink = field(config, "staminaItemId")?.to_string();
            let drink_cost = num(&config[size_key]).saturating_mul(num(&config["drinkCostOnce"]));
            economy::change_item(ctx, &drink, -drink_cost)?;
        }
        ctx.save[dungeon]["game"]["ap"] = json!(ap - cost);
        world::record_ap(ctx, dungeon, cost);
        for id in inst {
            append_once(&mut ctx.save["troop"]["usedChar"], json!(id));
        }
        let node_stage = &mut ctx.save[dungeon]["stage"]["node"][node];
        if node_stage.is_null() {
            *node_stage = json!({"id": stage_id, "state": 0, "view": "", "action": []});
        }
        if rush.is_empty() {
            node_stage["state"] = json!(num(&node_stage["state"]).max(1));
        }
    }
    let id = battle_uuid(ctx, node);
    let login_time = crate::tower::login_time_of(ctx.player);
    let response = if monthly {
        json!({"battleId": id, "extraRunes": runes})
    } else {
        json!({"battleId": id, "isEnemyRush": !rush.is_empty(), "shinyAnimals": {},
            "shinyUniEnemy": [], "lureInsect": [], "extraRunes": runes})
    };
    ctx.private["battle"] = json!({"id": id, "loginTime": login_time, "day": day, "dungeon": dungeon,
        "node": node, "stageId": stage_id, "month": month, "squadIdx": index, "toolStock": tool_stock,
        "operators": operators, "rush": rush, "response": response});
    Ok(response)
}

fn finish(ctx: &mut Context<'_>, req: &Value, monthly: bool) -> Result<Value> {
    let encoded = field(req, "data")?;
    let pending = ctx.private["battle"].clone();
    let login_time = pending["loginTime"]
        .as_i64()
        .or_else(|| ctx.private["lastBattle"]["loginTime"].as_i64())
        .unwrap_or_else(|| crate::tower::login_time_of(ctx.player));
    let report = crate::tower::decrypt_battle_data(encoded, login_time)
        .map_err(|_| anyhow::anyhow!("沙洲遗闻战报解密失败"))?;
    let (id, complete, kills) = crate::battle::report_fields(&report);
    ensure!(!id.is_empty(), "沙洲遗闻战报缺少战斗编号");
    if ctx.private["lastBattle"]["id"] == id
        && flag(&ctx.private["lastBattle"]["monthly"]) == monthly
    {
        let mut response = ctx.private["lastBattle"]["response"].clone();
        if let Some(body) = response.as_object_mut() {
            body.remove("pushMessage");
        }
        return Ok(response);
    }
    ensure!(pending["id"] == id, "沙洲遗闻战报不属于当前战斗");
    let month = pending["month"].as_str().unwrap_or_default();
    ensure!(monthly == !month.is_empty(), "沙洲遗闻战斗结算入口不匹配");
    let dungeon = field(&pending, "dungeon")?;
    ensure!(
        dungeon == dungeon_key(&ctx.save) && pending["day"] == ctx.save[dungeon]["game"]["day"],
        "沙洲遗闻战斗已跨日"
    );
    let output = &req["sandboxV2Data"];
    ensure!(output.is_object(), "缺少沙洲遗闻战斗数据");
    let won = complete >= 2;
    let response = if monthly {
        finish_month(ctx, month, output, won, kills)?
    } else {
        settlement::finish_world(ctx, &pending, output, won, kills)?
    };
    ctx.private["battle"] = Value::Null;
    let mut retry = response.clone();
    if let Some(body) = retry.as_object_mut() {
        body.remove("pushMessage");
    }
    ctx.private["lastBattle"] =
        json!({"id": id, "loginTime": login_time, "monthly": monthly, "response": retry});
    Ok(response)
}

fn finish_month(
    ctx: &mut Context<'_>,
    month: &str,
    output: &Value,
    won: bool,
    kills: i64,
) -> Result<Value> {
    let entry = month_data(ctx.data, month).context("战争浪潮内容缺失")?;
    let group = field(entry, "rushGroupKey")?;
    let total = raid::group(ctx.data, group).map_or(kills, raid::group_count);
    let killed = output["rushEnemies"]
        .as_object()
        .map(|counts| {
            counts
                .values()
                .flat_map(|count| list(count))
                .map(num)
                .sum::<i64>()
        })
        .unwrap_or(kills);
    let first = won && !strings(&ctx.save["month"]["rushPass"]).any(|id| id == month);
    let mut rewards = Vec::new();
    if first {
        let mut rows = list(&entry["rewardItemList"]).to_vec();
        if (num(&entry["startTime"])..=num(&entry["endTime"])).contains(&ctx.now) {
            rows.push(ctx.data["basicConst"]["monthlyCoin"].clone());
        }
        rewards = grant_global(ctx, &rows)?;
        append_once(&mut ctx.save["month"]["rushPass"], json!(month));
    }
    let mut body =
        json!({"success": won, "firstPass": first, "enemyRushCount": [if won { total } else { killed.clamp(0, total) }, total]});
    if !rewards.is_empty() {
        body["pushMessage"] = json!([{
            "path":"sandboxV2MonthReward","payload":{"topicId":ctx.topic,"rewards":rewards},
        }]);
    }
    Ok(body)
}

fn grant_global(ctx: &mut Context<'_>, rows: &[Value]) -> Result<Vec<Value>> {
    let mut bundles = Vec::new();
    let mut result = Vec::new();
    for item in rows.iter().filter(|row| row.is_object()) {
        let id = field(item, "id")?;
        let count = item["count"]
            .as_i64()
            .filter(|&count| count > 0)
            .context("奖励数量无效")?;
        let item_type = item["type"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| grant::item_type_name(ctx.package, num(&item["type"])));
        if ctx.basic["priceItemId"] == id {
            let credited = ctx.credit_prosperity(count)?;
            if credited > 0 {
                result.push(json!({"id": id, "type": item_type, "count": credited}));
            }
        } else {
            bundles.push(RewardBundle::new(id, count, item_type));
        }
    }
    let granted = grant::grant_rewards_with_chars(ctx.player, ctx.package, ctx.now, &bundles)?;
    result.extend(granted.reward_items);
    Ok(result)
}
