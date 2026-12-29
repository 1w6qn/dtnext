use std::collections::BTreeSet;

use anyhow::{Context as _, Result, bail, ensure};
use serde_json::{Value, json};

use super::{Action, Context, array_mut, economy, flag, grant_global, list, num, object_mut, strings, world};

pub(in super::super) fn apply(ctx: &mut Context<'_>, action: Action, req: &Value) -> Result<Value> {
    match action {
        Action::EnterChallenge => enter(ctx)?,
        Action::ExitChallenge => {
            ensure!(flag(&ctx.save["status"]["isChallenge"]), "当前不在险途演算");
            mark_settlement(ctx);
        }
        Action::SettleChallenge => settle(ctx)?,
        Action::GetChallengeReward => return get_reward(ctx, req),
        _ => bail!("无此险途演算操作"),
    }
    Ok(json!({}))
}

pub(in super::super) fn refresh(ctx: &mut Context<'_>) {
    if flag(&ctx.save["status"]["isChallenge"]) {
        let day = num(&ctx.save["main"]["game"]["day"]);
        ctx.save["challenge"]["cur"]["hardRatio"] = json!(110 + day + 10 * (day / 9));
        return;
    }
    let complete = &ctx.save["quest"]["complete"];
    let chapters = ["mainline1b", "mainline2b", "mainline3c"];
    let progress = chapters
        .iter()
        .filter(|&&id| strings(complete).any(|done| done == id))
        .count();
    let unlock = object_mut(&mut ctx.save["challenge"]["unlock"]);
    let existing = num(&unlock.get("challenge_unlock_1").unwrap_or(&Value::Null)[0]);
    unlock.insert(
        "challenge_unlock_1".to_string(),
        json!([existing.max(progress as i64), 3]),
    );
    let level = num(&ctx.save["base"]["baseLv"]).clamp(0, 6);
    ctx.save["challenge"]["unlock"]["challenge_unlock_2"] = json!([level, 6]);
}

fn enter(ctx: &mut Context<'_>) -> Result<()> {
    ensure!(
        flag(&ctx.data["basicConst"]["isChallengeOpen"]),
        "险途演算尚未开放"
    );
    ensure!(
        num(&ctx.save["status"]["state"]) == 1
            && !flag(&ctx.save["status"]["isRift"])
            && !flag(&ctx.save["status"]["isChallenge"])
            && !flag(&ctx.save["status"]["isGuide"])
            && ctx.private["battle"].is_null()
            && ctx.save["riftInfo"]["reservation"].is_null(),
        "当前不能开始险途演算"
    );
    refresh(ctx);
    let challenge = &ctx.save["challenge"];
    ensure!(
        flag(&challenge["hasSettleDayDoc"])
            && num(&challenge["unlock"]["challenge_unlock_1"][0]) >= 3
            && num(&challenge["unlock"]["challenge_unlock_2"][0]) >= 6,
        "尚未达成险途演算开启条件"
    );
    let snapshot = json!({"save":ctx.save,"private":ctx.private});
    ctx.private["challengeSnapshot"] = snapshot;
    let day = num(&ctx.save["main"]["game"]["day"]);
    let loads = num(&ctx.save["archive"]["loadTimes"]);
    ctx.save["status"]["isChallenge"] = json!(true);
    ctx.save["challenge"]["status"] = json!(1);
    ctx.save["challenge"]["hasEnteredOnce"] = json!(true);
    ctx.save["challenge"]["cur"] = json!({"startDay":day,"startLoadTimes":loads,"enemyKill":0});
    ctx.save["main"]["game"]["day"] = json!(1);
    ctx.save["main"]["game"]["ap"] = ctx.save["main"]["game"]["maxAp"].clone();
    ctx.save["main"]["map"]["season"] = json!({"type":3,"remain":0,"total":0});
    ctx.save["main"]["event"] = json!({"node":{},"effect":[]});
    ctx.save["main"]["npc"]["node"] = json!({});
    ctx.save["main"]["enemy"]["enemyRush"] = json!({});
    ctx.save["troop"]["usedChar"] = json!([]);
    let mission = world::settle_expeditions(ctx, true)?;
    ctx.save["main"]["report"] = json!({
        "daily":{"isLoad":false,"fromDay":day,"seasonChange":true,"mission":mission,"baseProduct":[]},
        "settle":null
    });
    world::set_mode_runes(ctx);
    worsen_weather(ctx)?;
    super::advance_day(ctx, "main")
}

fn worsen_weather(ctx: &mut Context<'_>) -> Result<()> {
    let weather = ctx.data["weatherData"].as_object().context("缺少沙洲天气配置")?;
    let tiers: Vec<_> = weather.values().filter_map(|row| {
        Some((num(&row["weatherType"]), num(&row["weatherLevel"]), row["buffId"].as_str()?))
    }).collect();
    let map = &ctx.save["main"]["map"];
    let mut changes = Vec::new();
    for (id, node) in map["node"].as_object().context("缺少沙洲地图节点")? {
        let zone = node["zone"].as_str().context("缺少沙洲节点区域")?;
        let kind = num(&map["zone"][zone]["weather"]);
        if kind == 0 {
            continue;
        }
        let Some(&(_, level, buff)) = tiers.iter()
            .filter(|(ty, ..)| *ty == kind)
            .max_by_key(|(_, level, _)| *level)
        else { bail!("缺少沙洲区域 {zone} 的天气效果") };
        changes.push((id.clone(), level, buff));
    }
    for (id, level, buff) in changes {
        ctx.save["main"]["map"]["node"][&id]["weatherLv"] = json!(level);
        let runes = array_mut(&mut ctx.save["buff"]["rune"]["node"][&id]);
        runes.retain(|rune| !tiers.iter().any(|(_, _, name)| rune == *name));
        runes.push(json!(buff));
    }
    Ok(())
}

pub(super) fn mark_settlement(ctx: &mut Context<'_>) {
    if num(&ctx.save["challenge"]["status"]) != 1 {
        return;
    }
    let cur = &ctx.save["challenge"]["cur"];
    let day = num(&ctx.save["main"]["game"]["day"]);
    let history = json!({"startDay": cur["startDay"], "startLoadTimes": cur["startLoadTimes"],
        "day": day, "ts": ctx.now, "enemyKill": cur["enemyKill"]});
    ctx.save["challenge"]["last"] = history.clone();
    let best = &ctx.save["challenge"]["best"];
    if (day, num(&history["enemyKill"])) > (num(&best["day"]), num(&best["enemyKill"])) {
        ctx.save["challenge"]["best"] = history;
    }
    ctx.save["challenge"]["status"] = json!(2);
}

fn settle(ctx: &mut Context<'_>) -> Result<()> {
    if !flag(&ctx.save["status"]["isChallenge"]) {
        return Ok(());
    }
    mark_settlement(ctx);
    let snapshot = &ctx.private["challengeSnapshot"];
    ensure!(
        snapshot["save"].is_object() && snapshot["private"].is_object(),
        "缺少险途演算的主世界存档"
    );
    let challenge = ctx.save["challenge"].clone();
    let battle_seq = ctx.private["battleSeq"].clone();
    let last_battle = ctx.private["lastBattle"].clone();
    ctx.save = snapshot["save"].clone();
    ctx.private = snapshot["private"].clone();
    ctx.private["battleSeq"] = battle_seq;
    ctx.private["lastBattle"] = last_battle;
    ctx.save["challenge"] = challenge;
    ctx.save["challenge"]["status"] = json!(0);
    ctx.save["challenge"]["cur"] = Value::Null;
    let best = num(&ctx.save["challenge"]["best"]["day"]);
    economy::record_achievement(ctx, "achieve_3_24", best, 18);
    Ok(())
}

pub(super) fn extra_runes(ctx: &Context<'_>, runes: &mut Vec<Value>) {
    if !flag(&ctx.save["status"]["isChallenge"]) {
        return;
    }
    runes.push(json!("challenge_daily"));
    let day = num(&ctx.save["main"]["game"]["day"]);
    let difficulty = &ctx.data["challengeModeData"]["challengeModeDifficultyData"];
    runes.extend(list(difficulty).iter().filter_map(|entry| {
        let from = num(&entry["challengeDay"]);
        let id = format!("challenge_day_{from}");
        (day >= from && ctx.data["runeDatas"][&id].is_object()).then(|| json!(id))
    }));
}

fn get_reward(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    ensure!(
        !flag(&ctx.save["status"]["isChallenge"]),
        "请先结束当前险途演算"
    );
    let best = num(&ctx.save["challenge"]["best"]["day"]);
    let rewards = &ctx.data["challengeModeData"]["challengeModeRewardData"];
    let mut seen = BTreeSet::new();
    let mut newly_claimed = Vec::new();
    let mut items = Vec::new();
    let Some(ids) = req["rewardIds"].as_array() else {
        bail!("缺少险途奖励编号");
    };
    for id in ids {
        let Some(id) = id.as_str() else {
            bail!("险途奖励编号无效")
        };
        if !seen.insert(id) || flag(&ctx.save["challenge"]["reward"][id]) {
            continue;
        }
        let reward = &rewards[id];
        ensure!(
            reward.is_object() && best >= num(&reward["rewardDay"]),
            "险途奖励尚不可领取"
        );
        items.extend(list(&reward["rewardItemList"]).iter().cloned());
        newly_claimed.push(id);
    }
    let items = grant_global(ctx, &items)?;
    for id in newly_claimed {
        ctx.save["challenge"]["reward"][id] = json!(1);
    }
    Ok(json!({"items": items}))
}
