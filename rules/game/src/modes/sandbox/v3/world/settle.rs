use std::collections::BTreeMap;
use super::*;

pub(in super::super) fn apply(ctx: &mut Context<'_>) -> Result<Value> {
    if ctx.save["current"].is_null() {
        return ctx
            .private
            .get("lastSettlement")
            .cloned()
            .context("没有待结算建设行动");
    }
    ensure!(
        ctx.save["current"]["state"].as_i64() == Some(GAME_FINISH),
        "建设行动尚未结束"
    );
    let (_, stage) = super::super::stage(ctx)?;
    let stage_id = string(stage, "stageId")?;
    let current = &ctx.save["current"];
    let node = string(current, "nodeId")?.to_owned();
    let game = &current["game"];
    let goal = stage.config_count("targetPowerValue")?;
    let power = number(&game["power"]).max(0);
    let power_score = power.min(goal).saturating_mul(50);
    let difficulty = string(game, "difficultyId")?.to_owned();
    let explore = ctx.data["exploreStageData"][stage_id].is_object();
    let difficulty_level = if explore {
        ctx.data["exploreStageDifficultyData"][&difficulty].config_count("difficultyLevel")?
    } else {
        0
    };
    let factor = if explore {
        ctx.data["exploreStageDifficultyData"][&difficulty]["difficultyFactor"].as_f64()
    } else {
        ctx.save["game"]["modeId"]
            .as_str()
            .and_then(|id| ctx.data["modeDatas"][id]["difficultyFactor"].as_f64())
    }
    .context("缺少建设难度结算倍率")?;
    let (quest, enemy, fight_score) = fight_score(ctx.data, stage_id, &current["save"])?;
    let score = scale(power_score.saturating_add(fight_score), factor);
    let success = flag(&ctx.private["runSuccess"]);
    let first = success && number(&ctx.save["map"]["node"][&node]["state"]) < 2;
    let band = string(&current["band"], "id")?.to_owned();
    let all_substages = list(&current["map"]["subStage"])
        .iter()
        .enumerate()
        .all(|(index, id)| {
            id.as_str().is_none_or(str::is_empty)
                || list(&current["map"]["unlockIndex"]).contains(&json!(index))
        });
    let detail = json!({
        "nodeId": node, "bandId": band, "settleTs": ctx.now,
        "duration": ctx.now.saturating_sub(number(&game["openTs"])).max(0).min(i32::MAX.into()),
        "gameDay": game["day"], "weatherList": list(&ctx.private["weather"]),
        "allSubStage": all_substages, "slots": current["troop"]["slots"], "chars": current["troop"]["chars"],
        "power": power, "powerTarget": goal, "aesth": game["aesth"], "pros": game["pros"],
        "material": current["bag"]["material"], "relic": current["bag"]["relic"], "recipe": current["bag"]["recipe"],
    });
    let gold = current["bag"]["coin"][string(&ctx.data["gameConst"], "giveUpRewardItemId")?]
        .i64_or_zero();
    if gold >= 500 && ctx.save["band"]["band_merchant"].is_object() {
        ctx.save["band"]["band_merchant"]["level"] =
            json!(number(&ctx.save["band"]["band_merchant"]["level"]).max(1));
        effects::refresh_band_levels(ctx);
    }
    let band_rank = ctx.data["bandDataMap"][&band].config_count("sortId")?;
    let band_goal = ctx.data["gameConst"].config_count("bandAchievementScore")?;
    if (1..=6).contains(&band_rank) && band_goal > 0 {
        progress::record_achievement(
            ctx,
            &format!("achieve_3_{}", band_rank + 29),
            i64::from(score >= band_goal),
            1,
        )?;
        if score >= band_goal {
            ctx.save["band"][&band]["badge"] = json!(true);
        }
    }
    let drop = ctx.data["stageDropData"].get(stage_id)
        .filter(|row| row["stageId"] == stage_id)
        .context("缺少建设关卡掉落配置或索引不符")?;
    let mut first_rewards = Vec::new();
    let mut score_rewards = Vec::new();
    let mut extra_rewards = Vec::new();
    let mut shop_coin_max = false;
    if first {
        for (id, amount) in rows(&drop["rewardFirstItems"])? {
            let amount = amount.as_i64().context("首通奖励数量无效")?;
            grant(ctx, id, amount, &mut first_rewards, &mut shop_coin_max)?;
        }
    }
    let hard = difficulty_level >= ctx.data["gameConst"].config_count("hardDifficultyLevel")?;
    for (key, enabled, rewards) in [
        ("rewardNormalItems", true, &mut score_rewards),
        ("rewardHardItems", hard, &mut extra_rewards),
    ] {
        if !enabled {
            continue;
        }
        for (id, rate) in rows(&drop[key])? {
            let rate = rate.as_f64().context("建设评分奖励倍率无效")?;
            grant(ctx, id, scale(score, rate), rewards, &mut shop_coin_max)?;
        }
    }
    if explore {
        let decoration = format!("{}_building_base_decoration_5", ctx.topic);
        let box_cap = ctx.data["gameConst"].config_count("luckyRewardMax")?
            .saturating_mul(stage.config_count("maxDay")?);
        let lucky = number(&ctx.private["boxDrop"]).clamp(0, box_cap);
        grant(ctx, &decoration, lucky, &mut extra_rewards, &mut shop_coin_max)?;
    }
    let state = &mut ctx.save["map"]["node"][&node]["state"];
    *state = json!(number(state).max(if success { 2 } else { 1 }));
    if explore && success {
        ctx.save["dungeon"]["difficulty"][&difficulty]["state"] = json!(2);
        let clears = &mut ctx.private["dungeonClears"][difficulty_level.to_string()];
        *clears = json!(number(clears).saturating_add(1));
    }
    ctx.save["current"] = Value::Null;
    ctx.private["battle"] = Value::Null;
    let response = json!({
        "score": {"power": power, "powerScore": power_score, "quest": quest, "enemy": enemy,
            "difficultyId": difficulty, "scoreFactor": factor, "totalScore": score},
        "reward": {"first": first_rewards, "score": score_rewards, "extra": extra_rewards, "shopCoinMax": shop_coin_max},
        "detail": detail,
    });
    ctx.private["lastSettlement"] = response.clone();
    Ok(response)
}

fn fight_score(data: &Value, stage_id: &str, save: &Value) -> Result<(Value, Value, i64)> {
    let mut total = 0i64;
    let mut categories = BTreeMap::<i64, i64>::new();
    for task in list(&save["taskSave"]["finished"]) {
        let id = task.as_str().context("建设任务编号无效")?;
        let difficulty = data["taskData"][id].config_i64("difficulty")?;
        ensure!((1..=3).contains(&difficulty), "建设任务难度无效");
        *categories.entry(difficulty).or_default() += 1;
    }
    let mut quest = Map::new();
    for (difficulty, count) in categories {
        let score = count.saturating_mul(difficulty * 100);
        total = total.saturating_add(score);
        quest.insert(
            difficulty.to_string(),
            json!({"count": count, "score": score}),
        );
    }
    let mut enemy = Map::new();
    for (level, rate, cap) in [(0, 20, 1200), (1, 50, 2800), (2, 100, 3000)] {
        let key = level.to_string();
        let count = number(&save["enemyDeathCountByLevel"][&key]).max(0);
        if count > 0 {
            let mut score = count.saturating_mul(rate);
            if stage_id.ends_with("_23") {
                score = score.min(cap);
            }
            total = total.saturating_add(score);
            enemy.insert(key, json!({"count": count, "score": score}));
        }
    }
    Ok((Value::Object(quest), Value::Object(enemy), total))
}

fn scale(score: i64, rate: f64) -> i64 {
    score.saturating_mul((rate * 1000.0).round() as i64) / 1000
}

fn grant(
    ctx: &mut Context<'_>,
    id: &str,
    amount: i64,
    rewards: &mut Vec<Value>,
    shop_coin_max: &mut bool,
) -> Result<()> {
    if amount <= 0 {
        return Ok(());
    }
    let kind = string(&ctx.items[id], "itemType")?;
    let count = match kind {
        "CURRENCY" => {
            let shop = string(ctx.basic, "templateShopId")?;
            let delta = ctx.credit_shop(shop, amount)?;
            *shop_coin_max |= delta < amount;
            delta
        }
        "TECHPOINT" => {
            let balance = number(&ctx.save["tech"]["token"]);
            let spent = ctx.technology_cost(
                list(&ctx.save["tech"]["unlock"]).iter().filter_map(Value::as_str),
            )?;
            let cap =
                ctx.data["gameConst"].config_count("developmentPointsTotal")?.saturating_sub(spent);
            let granted = amount.min(cap.saturating_sub(balance).max(0));
            ctx.save["tech"]["token"] = json!(balance + granted);
            granted
        }
        "BASECOIN" => {
            let max = ctx.data["gameConst"].config_count("baseCoinMax")?;
            add_count(&mut ctx.save["inventory"]["coin"], id, amount, max)?
        }
        "BASEBUILDING" => add_count(
            &mut ctx.save["inventory"]["trap"],
            id,
            amount,
            i32::MAX.into(),
        )?,
        _ => 0,
    };
    if count > 0 {
        rewards.push(json!({"id": id, "count": count, "type": "SANDBOX_PERM"}));
    }
    Ok(())
}
