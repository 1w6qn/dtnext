use std::collections::BTreeMap;

use super::*;

mod effects;
mod progress;
mod settle;

pub(super) use progress::{record_battle_statistics, record_zone_achievements, refresh_progress};

pub(super) fn initial(data: &Value) -> Result<Value> {
    let mut save = json!({
        "current": null, "game": {"modeId": data["gameConst"]["defaultModeId"]},
        "map": {"zone": {}, "node": {}},
        "npc": {"normal": {}, "base": {"trap": [], "enemy": []}},
        "quest": {"pending": [], "complete": []},
        "base": {"level": 1, "cond": [], "wonder": [], "shop": {"good": {}},
            "building": {}, "animal": [], "debris": [], "score": 0,
            "production": {"unlock": false, "rate": {}, "refreshTs": 0, "harvestTs": 0}},
        "dungeon": {"difficulty": {}},
        "tech": {"token": 0, "unlock": []},
        "band": {}, "inventory": {"coin": {}, "trap": {}, "cookbook": []},
        "collect": {"pending": {"achievement": {}}, "complete": {"achievement": [], "quest": [], "music": []}},
    });
    for (id, node) in rows(&data["mainMapData"]["nodes"])? {
        if node["frontNodeId"].as_str().unwrap_or_default().is_empty() {
            unlock_node(&mut save, id, string(node, "zoneId")?);
        }
    }
    for (id, row) in rows(&data["exploreStageDifficultyData"])? {
        let default = json!(id) == data["gameConst"]["defaultDifficultyId"];
        let count = list(&row["unlockCondDescList"]).len();
        save["dungeon"]["difficulty"][id] =
            json!({"state": i32::from(default), "cond": vec![false; count]});
    }
    for (id, band) in rows(&data["bandDataMap"])? {
        let open = list(&band["levelList"])
            .first()
            .is_some_and(|row| row["unlockCondDesc"].is_null());
        let target = if matches!(id.as_str(), "band_nomadic" | "band_tailor") {
            100
        } else {
            1
        };
        save["band"][id] = json!({"level": i32::from(open), "cond": [0, target], "badge": false});
    }
    for id in rows(&data["cookbookData"])?.keys() {
        if !rows(&data["baseShopGoodData"])?
            .values()
            .any(|good| good["itemId"] == *id)
        {
            add_unique(&mut save["inventory"]["cookbook"], json!(id))?;
        }
    }
    progress::update_quests(&mut save, data, &Value::Null)?;
    Ok(save)
}

fn rows(value: &Value) -> Result<&Map<String, Value>> {
    value.as_object().context("缺少重启锚点内容字典")
}

fn unlock_node(save: &mut Value, node: &str, zone: &str) {
    if save["map"]["node"][node].is_null() {
        save["map"]["node"][node] = json!({"state": 0});
    }
    if save["map"]["zone"][zone].is_null() {
        save["map"]["zone"][zone] = json!({"defend": {"main": -1, "sub": []}});
    }
}

pub(super) fn apply(ctx: &mut Context<'_>, action: Action, request: &Value) -> Result<Value> {
    match action {
        Action::CreateGame => create(ctx, request)?,
        Action::GiveUpGame => give_up(ctx)?,
        Action::ChooseBand => choose_band(ctx, request)?,
        Action::SwitchMode => switch_mode(ctx, request)?,
        Action::UnlockTech => unlock_tech(ctx, request)?,
        Action::ChangeDefend => change_defend(ctx, request)?,
        Action::NextDay => next_day(ctx)?,
        Action::SettleGame => return settle::apply(ctx),
        Action::EventChoice => return event_choice(ctx, request),
        _ => unreachable!("非重启锚点世界命令"),
    }
    Ok(json!({}))
}

fn create(ctx: &mut Context<'_>, req: &Value) -> Result<()> {
    ensure!(ctx.save["current"].is_null(), "已有建设行动进行中");
    let node_id = string(req, "nodeId")?;
    let node = &ctx.data["mainMapData"]["nodes"][node_id];
    ensure!(
        ctx.save["map"]["node"][node_id].is_object(),
        "建设节点尚未解锁"
    );
    let stage_id = string(node, "stageId")?;
    let stage = ctx.data["stageData"]
        .get(stage_id)
        .context("此节点不可出击")?;
    let explore = &ctx.data["exploreStageData"][stage_id];
    let difficulty = if explore.is_object() {
        let id = req["difficultyId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(string(&ctx.data["gameConst"], "defaultDifficultyId")?);
        ensure!(
            number(&ctx.save["dungeon"]["difficulty"][id]["state"]) >= 1,
            "建设难度尚未解锁"
        );
        ensure!(
            number(&ctx.data["exploreStageDifficultyData"][id]["difficultyLevel"])
                <= number(&explore["stageDifficultyMax"]),
            "难度超过此建设节点的上限"
        );
        id
    } else {
        ""
    };
    let run = number(&ctx.private["run"])
        .checked_add(1)
        .context("建设行动序号溢出")?;
    ctx.private["run"] = json!(run);
    for key in [
        "battle",
        "lastSettlement",
        "runSuccess",
        "boxDrop",
        "dailyRecruit",
        "eventQueue",
        "runStats",
        "taskCount",
        "bossCount",
    ] {
        ctx.private
            .as_object_mut()
            .context("重启锚点私有状态损坏")?
            .remove(key);
    }
    let map = build_map(ctx, stage_id, run)?;
    let node_npc = list(&ctx.save["npc"]["normal"][node_id])
        .iter()
        .find(|npc| flag(&npc["enable"]));
    let runes = if difficulty.is_empty() {
        &ctx.data["modeDatas"][ctx.save["game"]["modeId"].as_str().unwrap_or_default()]
            ["runeIdList"]
    } else {
        &ctx.data["exploreStageDifficultyData"][difficulty]["runeIdList"]
    };
    let weather = if explore.is_object() {
        weather(ctx, run, 1)?
    } else {
        json!("weather_normal")
    };
    ctx.save["current"] = json!({
        "nodeId": node_id, "state": BAND_SELECT,
        "game": {"idx": run, "openTs": ctx.now, "difficultyId": difficulty,
            "npcInstId": node_npc.and_then(|npc| npc["instId"].as_i64()).unwrap_or(-1),
            "day": 1, "weather": weather, "windDir": wind(ctx, run, 1), "power": 0, "pros": 0, "aesth": 0},
        "map": map,
        "band": {"id": "", "level": 0},
        "troop": {"slots": [], "chars": {}, "food": {}, "maxRecruit": stage["squadMax"],
            "canRecruit": stage["initialRecruitNum"], "currentRecruit": [], "removeChar": [],
            "defend": {"mainIds": [], "otherIds": []}, "refreshPrice": 0},
        "shop": {"shopId": "", "slots": [], "recruit": {"show": false, "price": 0},
            "refreshPrice": 0, "sellPrice": {}, "showBattleShop": false},
        "dailyReport": null, "event": null, "save": null,
        "bag": super::bag::empty(),
        "effect": {"rune": list(runes), "shopRefreshDiscount": 0, "shopRefreshFree": 0,
            "shopSlotAdd": 0, "shopStockAdd": {}, "shopDiscountRate": 0, "gapGainItem": {},
            "recipeRefreshDiscount": 0, "productAdd": {}, "trapDrop": {}, "buildReturn": {},
            "taskRefreshAdd": 0, "initGainItem": {}, "rookieCharIds": [], "sellPrice": {}},
    });
    ctx.private["weather"] = json!([weather]);
    for item in list(&stage["initialItemData"]) {
        run_item(ctx, string(item, "itemId")?, number(&item["count"]))?;
    }
    effects::apply_tech(ctx)?;
    effects::apply_base(ctx)?;
    recruit::apply_defend(ctx, node, explore.is_object())?;
    economy::init_shop(ctx)?;
    Ok(())
}

fn build_map(ctx: &Context<'_>, stage: &str, run: i64) -> Result<Value> {
    if let Some(story) = ctx.data["storyStageData"].get(stage) {
        return Ok(json!({
            "subStage": story["subStageIdList"], "initIndex": story["initialSubStageIndexList"],
            "unlockIndex": story["initialSubStageIndexList"],
        }));
    }
    let pool_id = string(&ctx.data["exploreStageData"][stage], "subStagePoolId")?;
    let pools = rows(&ctx.data["randomMapPool"])?;
    let mut edges = BTreeMap::<&str, Vec<&Value>>::new();
    for (id, pool) in pools {
        if id == pool_id || (pool_id.ends_with("_all") && !pools.contains_key(pool_id)) {
            for (substage, directions) in rows(&pool["elements"])? {
                edges.entry(substage).or_default().push(directions);
            }
        }
    }
    ensure!(!edges.is_empty(), "建设区块池为空");
    let mut random = seed(ctx.uid, ctx.topic, run, stage);
    let mut map = [""; 9];
    let order = [4, 1, 3, 5, 7, 0, 2, 6, 8];
    for index in order {
        let mut choices = Vec::new();
        let neighbors = [
            ((index >= 3).then(|| index - 3), "bottom"),
            ((index < 6).then(|| index + 3), "top"),
            ((index % 3 > 0).then(|| index - 1), "right"),
            ((index % 3 < 2).then(|| index + 1), "left"),
        ];
        let start_configured = index == 4
            && edges
                .keys()
                .any(|id| number(&ctx.data["subStageData"][*id]["typeMask"]) & 1 != 0);
        for candidate in edges.keys().filter(|id| !map.contains(id)) {
            if start_configured
                && number(&ctx.data["subStageData"][*candidate]["typeMask"]) & 1 == 0
            {
                continue;
            }
            let weight = neighbors
                .iter()
                .filter_map(|(neighbor, direction)| {
                    let neighbor = map[(*neighbor)?];
                    edges.get(neighbor).map(|entry| {
                        entry
                            .iter()
                            .map(|row| number(&row[*direction][*candidate]).max(0))
                            .max()
                            .unwrap_or(0)
                    })
                })
                .min()
                .unwrap_or(1);
            if weight > 0 {
                choices.push((*candidate, weight as u64));
            }
        }
        if choices.is_empty() {
            choices.extend(
                edges
                    .keys()
                    .filter(|id| !map.contains(id))
                    .map(|id| (*id, 1)),
            );
        }
        map[index] = weighted(&choices, &mut random).context("建设区块池不足")?;
    }
    Ok(json!({"subStage": map, "initIndex": [4], "unlockIndex": [4]}))
}

fn weighted<'a>(values: &[(&'a str, u64)], random: &mut u64) -> Option<&'a str> {
    let mut pick = roll(random, values.iter().map(|(_, weight)| weight).sum());
    for &(value, weight) in values {
        if pick < weight {
            return Some(value);
        }
        pick -= weight;
    }
    None
}

pub(super) fn weather(ctx: &Context<'_>, run: i64, day: i64) -> Result<Value> {
    let mut random = seed(ctx.uid, ctx.topic, run, &format!("weather:{day}"));
    let weights: Vec<_> = rows(&ctx.data["basementWeatherWeights"])?
        .iter()
        .map(|(id, value)| (id.as_str(), number(value).max(0) as u64))
        .collect();
    Ok(json!(
        weighted(&weights, &mut random).unwrap_or("weather_normal")
    ))
}

fn wind(ctx: &Context<'_>, run: i64, day: i64) -> u64 {
    roll(
        &mut seed(ctx.uid, ctx.topic, run, &format!("wind:{day}")),
        4,
    )
}

fn choose_band(ctx: &mut Context<'_>, req: &Value) -> Result<()> {
    ensure!(
        ctx.save["current"]["state"].as_i64() == Some(BAND_SELECT),
        "当前不能选择战术倾向"
    );
    let id = string(req, "bandId")?;
    let level = number(&ctx.save["band"][id]["level"]);
    ensure!(
        level > 0 && ctx.data["bandDataMap"].get(id).is_some(),
        "战术倾向尚未解锁"
    );
    ctx.save["current"]["band"] = json!({"id": id, "level": level});
    ctx.save["current"]["state"] = json!(INIT_GAP);
    effects::apply_band(ctx, id, level)?;
    economy::init_shop(ctx)?;
    Ok(())
}

fn switch_mode(ctx: &mut Context<'_>, req: &Value) -> Result<()> {
    ensure!(
        ctx.save["current"].is_null(),
        "建设期间不能切换普通关卡模式"
    );
    let mode = string(req, "modeId")?;
    ensure!(ctx.data["modeDatas"].get(mode).is_some(), "未知的建设模式");
    ctx.save["game"]["modeId"] = json!(mode);
    Ok(())
}

fn give_up(ctx: &mut Context<'_>) -> Result<()> {
    // 中断的建设（包括退出后仍是 IN_BATTLE）可以放弃；已出战报的结算只能由结算入口消费。
    ensure!(
        ctx.save["current"]["state"].as_i64() != Some(GAME_FINISH),
        "建设成果正在等待结算，请先领取报酬"
    );
    if !ctx.save["current"].is_null() {
        ctx.save["current"] = Value::Null;
        ctx.private["battle"] = Value::Null;
    }
    Ok(())
}

fn unlock_tech(ctx: &mut Context<'_>, req: &Value) -> Result<()> {
    let id = string(req, "techId")?;
    let row = ctx.data["developmentData"]
        .get(id)
        .context("未知统筹节点")?;
    let unlock = &ctx.save["tech"]["unlock"];
    if list(unlock).contains(&json!(id)) {
        return Ok(());
    }
    if let Some(before) = row["frontNodeId"].as_str().filter(|s| !s.is_empty()) {
        ensure!(
            list(unlock).contains(&json!(before)),
            "前置统筹节点尚未解锁"
        );
    }
    ensure!(
        number(&ctx.save["base"]["level"]) >= number(&row["limitBaseLevel"]),
        "基地等级不足"
    );
    let cost = number(&row["tokenCost"]);
    let balance = number(&ctx.save["tech"]["token"]);
    ensure!(cost >= 0 && balance >= cost, "统筹点数不足");
    add_unique(&mut ctx.save["tech"]["unlock"], json!(id))?;
    ctx.save["tech"]["token"] = json!(balance - cost);
    effects::refresh_band_levels(ctx);
    Ok(())
}

fn change_defend(ctx: &mut Context<'_>, req: &Value) -> Result<()> {
    ensure!(ctx.save["current"].is_null(), "建设期间不能更换驻扎干员");
    ensure!(
        number(&ctx.save["base"]["level"]) >= number(&ctx.data["gameConst"]["defendUnlockLevel"]),
        "驻扎系统尚未解锁"
    );
    let zone = string(req, "zoneId")?;
    ensure!(
        ctx.data["zoneDefendDatas"].get(zone).is_some()
            && ctx.save["map"]["zone"][zone].is_object(),
        "区域不支持驻扎"
    );
    let entries = list(&req["chars"]);
    let operate = req["operate"].as_i64().context("缺少驻扎操作")?;
    ensure!((0..=1).contains(&operate), "未知驻扎操作");
    let max = number(&ctx.data["gameConst"]["maxDefendCount"]).max(0) as usize;
    ensure!(
        entries.len() <= if operate == 0 { 1 } else { max },
        "驻扎编队人数超限"
    );
    let mut ids = Vec::new();
    for (index, id) in entries.iter().enumerate() {
        let id = id.as_i64().context("无效驻扎干员编号")?;
        if id == -1 && index == 0 && operate == 0 {
            ids.push(id);
            continue;
        }
        ensure!(id > 0 && !ids.contains(&id), "重复或无效的驻扎干员");
        let char = ctx.player.get(&["troop", "chars", &id.to_string()]);
        ensure!(
            char.is_some_and(|value| value.is_object()),
            "驻扎干员尚未持有"
        );
        ids.push(id);
    }
    if let Some(zones) = ctx.save["map"]["zone"].as_object_mut() {
        for (other, record) in zones {
            if other != zone
                && ids
                    .iter()
                    .any(|id| *id > 0 && number(&record["defend"]["main"]) == *id)
            {
                record["defend"]["main"] = json!(-1);
            }
            if let Some(subs) = record["defend"]["sub"]
                .as_array_mut()
                .filter(|_| other != zone || operate == 0)
            {
                subs.retain(|value| !value.as_i64().is_some_and(|id| ids.contains(&id)));
            }
        }
    }
    let defend = &mut ctx.save["map"]["zone"][zone]["defend"];
    if operate == 0 {
        defend["main"] = json!(ids.first().copied().unwrap_or(-1));
    } else {
        if ids.contains(&number(&defend["main"])) {
            defend["main"] = json!(-1);
        }
        defend["sub"] = json!(ids);
    }
    Ok(())
}

fn next_day(ctx: &mut Context<'_>) -> Result<()> {
    ensure!(
        ctx.save["current"]["state"].as_i64() == Some(GAP_REPORT),
        "目前无需跨天结算"
    );
    let (_, stage) = super::stage(ctx)?;
    let day = number(&ctx.save["current"]["game"]["day"]) + 1;
    ensure!(day <= number(&stage["maxDay"]), "已经到达最终建设日");
    let run = number(&ctx.private["run"]);
    let weather = weather(ctx, run, day)?;
    let wind = wind(ctx, run, day);
    let event = generate_event(ctx, run, day)?;
    let current = &mut ctx.save["current"];
    current["game"]["day"] = json!(day);
    current["game"]["weather"] = weather.clone();
    current["game"]["windDir"] = json!(wind);
    current["state"] = json!(if event.is_object() {
        EXPEDITION
    } else {
        NORM_GAP
    });
    current["event"] = event;
    current["troop"]["currentRecruit"] = json!([]);
    current["troop"]["canRecruit"] = stage["dayPassRecruitNum"].clone();
    current["troop"]["refreshPrice"] = json!(0);
    ctx.private["dailyRecruit"] = Value::Null;
    if ctx.private["weather"].is_null() {
        ctx.private["weather"] = json!([]);
    }
    ctx.private["weather"]
        .as_array_mut()
        .context("天气记录损坏")?
        .push(weather);
    let gap_items = ctx.save["current"]["effect"]["gapGainItem"].clone();
    for (id, amount) in gap_items.as_object().into_iter().flatten() {
        run_item(ctx, id, number(amount))?;
    }
    economy::init_shop(ctx)?;
    dtnext_rules_core::mission::collection::advance(
        ctx.player,
        ctx.package,
        ctx.now,
        "SandboxCrossDay",
        1,
        |params| params.get(1).is_some_and(|topic| topic == ctx.topic),
    )?;
    Ok(())
}

fn generate_event(ctx: &Context<'_>, run: i64, day: i64) -> Result<Value> {
    let scenes = rows(&ctx.data["eventSceneData"])?;
    let suffix = if day == 2 { "_1_enter" } else { "_2_enter" };
    let scenes: Vec<_> = scenes
        .iter()
        .filter(|(id, _)| id.ends_with(suffix))
        .collect();
    if scenes.is_empty() {
        return Ok(Value::Null);
    }
    let mut random = seed(ctx.uid, ctx.topic, run, &format!("expedition:{day}"));
    let (scene_id, scene) = scenes[roll(&mut random, scenes.len() as u64) as usize];
    let pools: Vec<_> = rows(&ctx.data["itemRandomPoolData"])?
        .iter()
        .filter(|(id, _)| id.starts_with("expedition_"))
        .map(|(_, pool)| pool)
        .collect();
    if pools.is_empty() {
        return Ok(Value::Null);
    }
    let mut choices = Map::new();
    for id in list(&scene["choiceIdList"])
        .iter()
        .filter_map(Value::as_str)
    {
        let choice = &ctx.data["eventChoiceData"][id];
        let mut reward = Vec::new();
        if choice["expeditionId"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
        {
            let pool = pools[roll(&mut random, pools.len() as u64) as usize];
            let rows = list(&pool["normalItemList"]);
            let weights: Vec<_> = rows
                .iter()
                .filter_map(|item| {
                    item["itemId"]
                        .as_str()
                        .map(|id| (id, number(&item["weight"]).max(0) as u64))
                })
                .collect();
            if let Some(item) = weighted(&weights, &mut random)
                .and_then(|id| rows.iter().find(|item| item["itemId"] == id))
            {
                reward.push(json!({"id": item["itemId"], "count": item["count"]}));
            }
        }
        choices.insert(id.to_owned(), json!(reward));
    }
    Ok(json!({"id": scene_id, "scene": scene_id, "choiceReward": choices}))
}

fn event_choice(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    ensure!(
        matches!(
            ctx.save["current"]["state"].as_i64(),
            Some(EXPEDITION | NORM_GAP)
        ),
        "当前无法进行外勤派遣"
    );
    let event = &ctx.save["current"]["event"];
    let id = string(req, "choiceId")?;
    let scene = string(event, "scene")?;
    ensure!(
        list(&ctx.data["eventSceneData"][scene]["choiceIdList"]).contains(&json!(id)),
        "未知外勤选项"
    );
    let rule = &ctx.data["eventChoiceData"][id];
    let chars = list(&req["charList"]);
    let items = list(&event["choiceReward"][id]).to_vec();
    recruit::validate_expedition(ctx, rule, chars)?;
    for item in &items {
        run_item(ctx, string(item, "id")?, number(&item["count"]))?;
    }
    ctx.save["current"]["event"] = Value::Null;
    ctx.save["current"]["state"] = json!(NORM_GAP);
    Ok(json!({"items": items, "finish": true}))
}
