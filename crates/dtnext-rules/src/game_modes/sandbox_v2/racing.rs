mod talent;

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};

use super::{Action, Context, economy, world};

const TRAINING: &str = "sandbox_1_95";

pub(super) fn apply(ctx: &mut Context<'_>, action: Action, args: &Value) -> Result<Value> {
    ensure!(
        ctx.save["racing"]["unlock"].as_bool() == Some(true),
        "源石虫庆典尚未解锁"
    );
    match action {
        Action::RacingRegister => register(ctx, string(args, "instId")?),
        Action::RacingRelease => release(ctx, args),
        Action::RacingLearnTalent => learn(ctx, string(args, "instId")?),
        Action::RacingSaveMark => mark(
            ctx,
            string(args, "instId")?,
            args["mark"].as_bool().context("缺少喜爱标记")?,
        ),
        Action::RacingBattleStart => start(ctx, string(args, "nodeId")?, string(args, "instId")?),
        Action::RacingBattleFinish => finish(ctx, args),
        _ => unreachable!("racing action"),
    }
}

pub(super) fn refresh_unlock(ctx: &mut Context<'_>) {
    if ctx.data["basicConst"]["isRacingOpen"].as_bool() != Some(true)
        || ctx.save["racing"]["unlock"].as_bool() == Some(true)
    {
        return;
    }
    let level = ctx.save["base"]["baseLv"].as_i64().unwrap_or(0);
    if level == 5 && v080_racing_zone_is_open(ctx) {
        // The Lv5 rearing box has 100 slots. For a new capture box, keep the
        // existing DTNext default; the native client reads its cap from the save.
        for bag in ["bag", "bagTmp"] {
            if ctx.save["racing"][bag]["cap"].as_i64().is_none_or(|cap| cap <= 0) {
                ctx.save["racing"][bag]["cap"] = json!(100);
            }
            if ctx.save["racing"][bag]["racer"].is_null() {
                ctx.save["racing"][bag]["racer"] = json!({});
            }
        }
        ctx.save["racing"]["unlock"] = json!(true);
        economy::record_achievement(ctx, "achieve_3_23", 1, 1);
        return;
    }
    let can_race = ctx.data["baseUpdate"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| {
            row["baseLevel"]
                .as_i64()
                .is_some_and(|required| level >= required)
        })
        .flat_map(|row| row["previewDatas"].as_array().into_iter().flatten())
        .any(|row| row["detailData"]["unlockType"].as_i64() == Some(8));
    if can_race {
        ctx.save["racing"]["unlock"] = json!(true);
        // CN save layout after unlocking the two racing boxes.
        ctx.save["racing"]["bag"]["cap"] = json!(150);
        ctx.save["racing"]["bagTmp"]["cap"] = json!(100);
        for bag in ["bag", "bagTmp"] {
            if !ctx.save["racing"][bag]["racer"].is_object() {
                ctx.save["racing"][bag]["racer"] = json!({});
            }
        }
        economy::record_achievement(ctx, "achieve_3_23", 1, 1);
    }
}

fn v080_racing_zone_is_open(ctx: &Context<'_>) -> bool {
    // This gate/neighbor mapping was verified for this exact V080 content
    // package. Other releases keep their current behavior until verified.
    const CONTENT: &str = "bd79885223b4f8a09e2e91c9cd8d022d45fbc7ebdfcfd392b350d36bd68835cf";
    const MAIN: &str = "sandbox_1_main_0";
    const GATE: &str = "n1060";
    const GATE_STAGE: &str = "sandbox_1_96";
    const ZONE: &str = "z_1_5";
    const CAPTURE: &str = "n9688";
    const CAPTURE_STAGE: &str = "sandbox_1_85";

    if ctx.package.content_hash != CONTENT
        || ctx.topic != "sandbox_1"
        || !ctx.ordinary_main(ctx.active_dungeon())
        || ctx.save["status"]["state"] != 1
        || ctx.save["main"]["game"]["mapId"] != MAIN
    {
        return false;
    }
    let layout = &ctx.data["mapData"][MAIN];
    let map = &ctx.save["main"]["map"];
    let gate = &map["node"][GATE];
    let stage = &ctx.save["main"]["stage"]["node"][GATE];
    let capture = &map["node"][CAPTURE];
    layout["nodes"][GATE].is_object()
        && layout["nodes"][CAPTURE].is_object()
        && layout["zones"][ZONE]["zoneId"] == ZONE
        && ctx.data["stageData"][GATE_STAGE]["stageId"] == GATE_STAGE
        && ctx.data["stageData"][CAPTURE_STAGE]["stageId"] == CAPTURE_STAGE
        && gate["stageId"] == GATE_STAGE
        && gate["state"] == 2
        && stage["id"] == GATE_STAGE
        && stage["state"] == 2
        && stage["gate"].as_array().is_some_and(|doors| {
            doors.iter().any(|door| {
                door["key"] == ctx.data["gameConst"]["doorTrapId"]
                    && super::flag(&door["isDead"])
                    && door["hpRatio"] == 0
            })
        })
        && map["zone"][ZONE]["state"] == 1
        && capture["zone"] == ZONE
        && capture["stageId"] == CAPTURE_STAGE
        && matches!(capture["state"].as_i64(), Some(1 | 2))
        && ["bag", "bagTmp"].iter().all(|bag| {
            let racers = &ctx.save["racing"][bag]["racer"];
            racers.is_null() || racers.is_object()
        })
}

pub(super) fn capture(ctx: &mut Context<'_>, id: &str) -> Result<Option<String>> {
    refresh_unlock(ctx);
    if ctx.save["racing"]["unlock"].as_bool() != Some(true) || !has_room(ctx, "bagTmp") {
        return Ok(None);
    }
    let data = &ctx.data["racingData"];
    let item_id = data["enemyItemMap"][id].as_str().unwrap_or(id);
    let (racer_id, config) = data["racerBasicInfo"]
        .as_object()
        .into_iter()
        .flatten()
        .find(|(_, config)| config["itemId"].as_str() == Some(item_id))
        .context("未知的源石虫品种")?;
    let sequence = ["bag", "bagTmp"]
        .into_iter()
        .flat_map(|bag| {
            ctx.save["racing"][bag]["racer"]
                .as_object()
                .into_iter()
                .flatten()
        })
        .filter_map(|(_, racer)| racer["inst"].as_i64())
        .chain(ctx.private["racing"]["sequence"].as_i64())
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .context("源石虫编号耗尽")?;
    let inst = sequence.to_string();
    ctx.private["racing"]["sequence"] = json!(sequence);
    let attrib: Vec<_> = config["attributeMaxValue"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(index, value)| {
            let maximum = value.as_i64().unwrap_or(1).max(1);
            if index == 4 {
                return maximum;
            }
            let floor = (maximum * 4 / 5).max(1);
            floor + (random(ctx, (&inst, index)) % (maximum - floor + 1) as u64) as i64
        })
        .collect();
    ctx.save["racing"]["bagTmp"]["racer"][&inst] = json!({
        "id":racer_id,"inst":sequence,"level":0,"attrib":attrib,
        "skill":{"born":born_talent(racer_id), "learned":""}
    });
    let caught = ctx.private["racingCatch"].as_i64().unwrap_or(0);
    ctx.private["racingCatch"] = json!(caught.saturating_add(1));
    economy::add_achievement(ctx, "achieve_3_25", 1, 50);
    economy::refresh_upgrade_progress(ctx)?;
    Ok(Some(inst))
}

fn register(ctx: &mut Context<'_>, inst: &str) -> Result<Value> {
    ensure!(has_room(ctx, "bag"), "饲养箱已满");
    let mut racer = ctx.save["racing"]["bagTmp"]["racer"][inst].clone();
    ensure!(racer.is_object(), "捕获箱没有该源石虫");
    let name = name(ctx, inst)?;
    racer["name"] = name.clone();
    racer["mark"] = json!(false);
    racer["medal"] = json!([]);
    ctx.save["racing"]["bag"]["racer"][inst] = racer;
    ctx.save["racing"]["bagTmp"]["racer"]
        .as_object_mut()
        .context("缺少捕获箱")?
        .remove(inst);
    Ok(json!({"name":name}))
}

fn release(ctx: &mut Context<'_>, args: &Value) -> Result<Value> {
    let bag = if args["tmp"].as_bool() == Some(true) {
        "bagTmp"
    } else {
        "bag"
    };
    let ids = args["instIds"].as_array().context("缺少源石虫编号")?;
    let racers = ctx.save["racing"][bag]["racer"]
        .as_object_mut()
        .context("缺少源石虫箱")?;
    for inst in ids {
        let inst = inst.as_str().context("无效源石虫编号")?;
        ensure!(racers.contains_key(inst), "源石虫不存在");
        ensure!(
            ctx.private["racing"]["battle"]["racer"].as_str() != Some(inst),
            "源石虫正在参赛"
        );
        ensure!(
            bag == "bagTmp" || racers[inst]["mark"].as_bool() != Some(true),
            "请先取消喜爱标记"
        );
    }
    for inst in ids.iter().filter_map(Value::as_str) {
        racers.remove(inst);
    }
    Ok(json!({}))
}

fn learn(ctx: &mut Context<'_>, inst: &str) -> Result<Value> {
    let racer = &ctx.save["racing"]["bag"]["racer"][inst];
    ensure!(racer.is_object(), "饲养箱没有该源石虫");
    ensure!(
        ctx.private["racing"]["battle"]["racer"].as_str() != Some(inst),
        "源石虫正在参赛"
    );
    let previous = racer["skill"]["learned"].as_str().unwrap_or("");
    let talents: Vec<_> = ctx.data["racingData"]["racerTalentInfo"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, row)| id.as_str() != previous && row["talentType"].as_i64() == Some(1))
        .map(|(id, _)| id.as_str())
        .collect();
    let token = ctx.save["racing"]["token"].as_i64().unwrap_or(0);
    ensure!(
        token > 0 && !talents.is_empty(),
        "学习诱导器不足或没有可学特性"
    );
    let attempts = ctx.private["racing"]["training"]
        .as_i64()
        .unwrap_or(0)
        .saturating_add(1);
    let talent = talents[(random(ctx, (inst, attempts)) % talents.len() as u64) as usize];
    ctx.private["racing"]["training"] = json!(attempts);
    ctx.save["racing"]["token"] = json!(token - 1);
    ctx.save["racing"]["bag"]["racer"][inst]["skill"]["learned"] = json!(talent);
    Ok(json!({"instId":inst,"talent":talent}))
}

fn mark(ctx: &mut Context<'_>, inst: &str, mark: bool) -> Result<Value> {
    ensure!(
        ctx.save["racing"]["bag"]["racer"][inst].is_object(),
        "饲养箱没有该源石虫"
    );
    ctx.save["racing"]["bag"]["racer"][inst]["mark"] = json!(mark);
    Ok(json!({"instId":inst,"mark":mark}))
}

fn start(ctx: &mut Context<'_>, node: &str, inst: &str) -> Result<Value> {
    ensure!(
        ctx.save["status"]["state"].as_i64() == Some(1)
            && ctx.save["status"]["isRift"].as_bool() != Some(true)
            && ctx.save["status"]["isChallenge"].as_bool() != Some(true),
        "当前无法参加源石虫拉力赛"
    );
    ensure!(ctx.private["battle"].is_null(), "已有待结算战斗");
    let pending = &ctx.private["racing"]["battle"];
    let day = ctx.save["main"]["game"]["day"].as_i64().unwrap_or(0);
    if pending["racer"] == inst && pending["node"] == node && pending["day"] == day {
        return Ok(pending["response"].clone());
    }
    ensure!(pending.is_null(), "已有待结算比赛");
    let row = &ctx.save["main"]["map"]["node"][node];
    ensure!(
        row["type"].as_i64() == Some(17) && row["state"].as_i64().is_some_and(|state| state > 0),
        "竞赛区尚未揭示"
    );
    let stage = string(row, "stageId")?.to_owned();
    let opponents = match stage.as_str() {
        "sandbox_1_88" | "sandbox_1_89" | TRAINING => 4,
        "sandbox_1_90" => 5,
        "sandbox_1_91" | "sandbox_1_92" | "sandbox_1_93" | "sandbox_1_94" => 9,
        _ => anyhow::bail!("竞赛区缺少赛道配置"),
    };
    let racer = &ctx.save["racing"]["bag"]["racer"][inst];
    ensure!(racer.is_object(), "饲养箱没有该源石虫");
    let ap = ctx.save["main"]["game"]["ap"].as_i64().unwrap_or(0);
    let cost = ctx.data["stageData"][&stage]["actionCost"]
        .as_i64()
        .context("赛道缺少决断消耗")?;
    ensure!(cost >= 0 && ap >= cost, "决断点不足");

    let sequence = ctx.private["racing"]["raceSequence"]
        .as_i64()
        .unwrap_or(0)
        .saturating_add(1);
    let random_id = random(ctx, (node, sequence));
    let battle_id = format!(
        "{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
        random_id >> 32,
        (random_id >> 16) & 0xffff,
        random_id & 0xfff,
        sequence & 0xfff,
        (random_id ^ sequence as u64) & 0xffffffffffff
    );
    let mut roster = vec![start_row(ctx, inst, racer)];
    let mut standings = vec![finish_row(inst, racer)];
    let choices: Vec<_> = ctx.data["racingData"]["racerBasicInfo"]
        .as_object()
        .into_iter()
        .flatten()
        .collect();
    ensure!(!choices.is_empty(), "缺少源石虫品种配置");
    for index in 0..opponents {
        let inst = format!("rr_{index}");
        let (id, conf) =
            choices[(random(ctx, (&battle_id, index)) % choices.len() as u64) as usize];
        let racer = json!({"id":id,"attrib":conf["attributeMaxValue"],"name":name(ctx, &format!("{battle_id}/{inst}"))?,
            "skill":{"born":born_talent(id),"learned":""}});
        roster.push(start_row(ctx, &inst, &racer));
        standings.push(finish_row(&inst, &racer));
    }
    roster.sort_by_key(|row| random(ctx, (&battle_id, row["inst"].as_str().unwrap_or(""))));
    let login_time = crate::battle::report::login_time_of(ctx.player);
    let response =
        json!({"result":0,"battleId":battle_id,"myRacer":inst,"racers":roster,"extraRunes":[]});
    ctx.private["racing"]["raceSequence"] = json!(sequence);
    ctx.private["racing"]["battle"] = json!({
        "id":battle_id,"stage":stage,"node":node,"racer":inst,"loginTime":login_time,
        "standings":standings,"day":day,"response":response
    });
    ctx.save["main"]["game"]["ap"] = json!(ap - cost);
    world::record_ap(ctx, "main", cost);
    Ok(response)
}

fn finish(ctx: &mut Context<'_>, args: &Value) -> Result<Value> {
    let race = ctx.private["racing"]["battle"].clone();
    let last = &ctx.private["racing"]["last"];
    let login_time = race["loginTime"]
        .as_i64()
        .or_else(|| last["loginTime"].as_i64())
        .context("没有待结算比赛")?;
    let report = crate::battle::report::decrypt_battle_data(string(args, "data")?, login_time)
        .map_err(|_| anyhow::anyhow!("无效比赛战报"))?;
    let report_id = string(&report, "battleId")?;
    if last["id"] == report_id {
        return Ok(last["response"].clone());
    }
    let receipt = string(&race, "id").context("没有待结算比赛")?;
    let stage = string(&race, "stage")?;
    let node = string(&race, "node")?;
    let inst = string(&race, "racer")?;
    ensure!(
        report_id == receipt
            && race["day"] == ctx.save["main"]["game"]["day"]
            && report["stageId"].as_str().is_none_or(|id| id == stage),
        "比赛战报与开赛凭证不符"
    );
    let times = args["racingData"]["record"]
        .as_object()
        .context("缺少比赛成绩")?;
    let mut standings = race["standings"]
        .as_array()
        .context("缺少参赛名单")?
        .clone();
    for row in &mut standings {
        let id = string(row, "inst")?;
        let record = &times.get(id).unwrap_or(&Value::Null);
        let time = record["time"].as_i64().unwrap_or(-1);
        ensure!(
            time == -1 || (1..=i64::from(i32::MAX)).contains(&time),
            "无效赛道用时"
        );
        row["time"] = json!(time);
        row["dist"] = json!(record["dist"].as_i64().unwrap_or(0).max(0));
    }
    standings.sort_by_key(|row| {
        let time = row["time"].as_i64().unwrap_or(-1);
        (
            time < 0,
            time.max(0),
            std::cmp::Reverse(row["dist"].as_i64().unwrap_or(0)),
        )
    });
    for row in &mut standings {
        row.as_object_mut().context("无效参赛记录")?.remove("dist");
    }
    let position = standings
        .iter()
        .position(|row| row["inst"].as_str() == Some(inst))
        .context("参赛源石虫缺失")?;
    let time = standings[position]["time"].as_i64().unwrap_or(-1);
    let give_up = times
        .values()
        .all(|row| row["time"].as_i64().unwrap_or(-1) < 0);
    let progress = &ctx.private["racing"]["tracks"][stage];
    let best = progress["bestTime"]
        .as_i64()
        .filter(|best| *best > 0)
        .unwrap_or(-1);
    let is_new_best = time > 0 && (best < 0 || time < best);
    let mut rewards = Vec::new();
    let mut medal = None;
    if time > 0 && position < 5 {
        world::complete_node(ctx, "main", node, true)?;
        rewards = settle_rewards(ctx, stage, position)?;
        if position == 0 && stage != TRAINING {
            economy::add_achievement(ctx, "achieve_3_27", 1, 7);
            let suffix = stage
                .rsplit('_')
                .next()
                .and_then(|index| index.parse::<u32>().ok())
                .unwrap_or(87)
                - 87;
            let id = format!("{}_racing_medal_{suffix}", ctx.topic);
            if ctx.data["racingData"]["racerMedalInfo"][&id].is_object() {
                let medals = ctx.save["racing"]["bag"]["racer"][inst]["medal"]
                    .as_array_mut()
                    .context("缺少冠军奖章列表")?;
                if !medals.iter().any(|value| value.as_str() == Some(&id)) {
                    medals.push(json!(id));
                }
                medal = Some(id);
                unlock_champion_recipe(ctx);
            }
        }
    }
    if is_new_best {
        ctx.private["racing"]["tracks"][stage]["bestTime"] = json!(time);
    }
    if !give_up && stage != TRAINING {
        economy::add_achievement(ctx, "achieve_3_26", 1, 7);
        ctx.mission("SandboxFinishRacing", 1, None)?;
    }
    ctx.private["racing"]
        .as_object_mut()
        .context("缺少庆典状态")?
        .remove("battle");
    let response = json!({
        "result":0,"giveUp":give_up,"myRacer":inst,"myMedalId":medal,"rankList":standings,
        "isNewBest":is_new_best,"bestTime":if is_new_best {time} else {best},"rewards":rewards
    });
    ctx.private["racing"]["last"] =
        json!({"id":receipt,"loginTime":login_time,"response":response});
    Ok(response)
}

fn unlock_champion_recipe(ctx: &mut Context<'_>) {
    let recipe = format!("{}_building_37", ctx.topic);
    if !ctx.data["craftItemData"][&recipe].is_object()
        || !ctx.save["build"]["book"][&recipe].is_null()
    {
        return;
    }
    let catalog = ctx.data["racingData"]["racerMedalInfo"].as_object();
    if catalog.is_none_or(|rows| rows.is_empty()) {
        return;
    }
    let won: std::collections::BTreeSet<_> = ctx.save["racing"]["bag"]["racer"]
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(_, racer)| racer["medal"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .collect();
    if catalog.is_some_and(|rows| rows.keys().all(|id| won.contains(id.as_str()))) {
        ctx.save["build"]["book"][&recipe] = json!(0);
    }
}

fn settle_rewards(ctx: &mut Context<'_>, stage: &str, position: usize) -> Result<Vec<Value>> {
    let progress = &mut ctx.private["racing"]["tracks"][stage];
    let seen = progress["ranks"].as_i64().unwrap_or(0);
    let first = seen & (1 << position) == 0;
    if stage == TRAINING && seen != 0 {
        return Ok(Vec::new());
    }
    progress["ranks"] = json!(seen | (1 << position));

    // The pack exposes item categories, without server-side payout counts.
    let preview =
        &ctx.data["rewardConfigData"]["stageDetailPreviewRewardDict"][stage]["rewardList"];
    let token_id = ctx.data["racingData"]["constData"]["slugItemId"]
        .as_str()
        .unwrap_or("");
    let mut rewards = Vec::new();
    for row in preview.as_array().into_iter().flatten() {
        let item = string(row, "rewardItem")?;
        let category = ctx.items[item]["itemType"].as_str().unwrap_or("");
        let count = if category == "COIN" {
            let count = if first && position < 3 {
                5 - position as i64
            } else {
                1
            };
            economy::change_item(ctx, item, count)?;
            count
        } else if item == token_id && (first && position < 3 || stage == TRAINING) {
            let balance = ctx.save["racing"]["token"].as_i64().unwrap_or(0);
            ctx.save["racing"]["token"] = json!(balance.saturating_add(1));
            1
        } else if category == "BUILDINGMAT" || category == "FOODMAT" {
            economy::change_item(ctx, item, 1)?;
            1
        } else {
            continue;
        };
        rewards.push(json!({"id":item,"count":count}));
    }
    Ok(rewards)
}

fn has_room(ctx: &Context<'_>, bag: &str) -> bool {
    let box_ = &ctx.save["racing"][bag];
    box_["cap"].as_i64().is_some_and(|cap| {
        box_["racer"]
            .as_object()
            .is_some_and(|racers| (racers.len() as i64) < cap)
    })
}

fn name(ctx: &Context<'_>, seed: &str) -> Result<Value> {
    let rows = ctx.data["racingData"]["racerNameInfo"]
        .as_object()
        .context("缺少源石虫命名表")?;
    let pick = |name_type| -> Result<&str> {
        let names: Vec<_> = rows
            .values()
            .filter(|row| row["nameType"].as_i64() == Some(name_type))
            .filter_map(|row| row["nameId"].as_str())
            .collect();
        ensure!(!names.is_empty(), "缺少源石虫名称");
        Ok(names[(random(ctx, (seed, name_type)) % names.len() as u64) as usize])
    };
    Ok(json!({"prefix":pick(0)?,"suffix":pick(1)?}))
}

fn start_row(ctx: &Context<'_>, inst: &str, racer: &Value) -> Value {
    let learned = talent::learned(ctx, racer["skill"]["learned"].as_str().unwrap_or(""));
    json!({"inst":inst,"id":racer["id"],"attrib":racer["attrib"],
        "skill":{"born":null,"learned":learned}})
}

fn finish_row(inst: &str, racer: &Value) -> Value {
    json!({"inst":inst,"id":racer["id"],"name":racer["name"]})
}

fn born_talent(id: &str) -> &str {
    match id {
        "enemy_7506_rscrab" => "talent_racing_24",
        "enemy_7509_rtrslm" => "talent_racing_25",
        "enemy_7510_rlslm" => "talent_racing_26",
        "enemy_7511_rxbl" => "talent_racing_29",
        "enemy_7512_rxbtd" => "talent_racing_27",
        "enemy_7513_rxbslg" => "talent_racing_28",
        _ => "",
    }
}

fn random(ctx: &Context<'_>, input: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    (ctx.uid, ctx.topic, ctx.now, input).hash(&mut hash);
    hash.finish()
}

fn string<'a>(object: &'a Value, key: &str) -> Result<&'a str> {
    object[key]
        .as_str()
        .filter(|text| !text.is_empty())
        .with_context(|| format!("缺少 {key}"))
}
