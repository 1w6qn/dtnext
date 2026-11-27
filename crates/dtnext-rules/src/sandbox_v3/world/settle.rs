use std::collections::BTreeMap;

use super::*;

#[derive(Default)]
struct Rewards {
    first: Vec<Value>,
    score: Vec<Value>,
    extra: Vec<Value>,
    shop_coin_max: bool,
}

pub(super) fn apply(ctx: &mut Context<'_>) -> Result<Value> {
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
    let goal = number(&stage["targetPowerValue"]);
    let power = number(&game["power"]).max(0);
    let power_score = power.min(goal).saturating_mul(50);
    let difficulty = game["difficultyId"].as_str().unwrap_or_default().to_owned();
    let explore = ctx.data["exploreStageData"][stage_id].is_object();
    let difficulty_level =
        number(&ctx.data["exploreStageDifficultyData"][&difficulty]["difficultyLevel"]);
    let factor = if explore {
        ctx.data["exploreStageDifficultyData"][&difficulty]["difficultyFactor"].as_f64()
    } else {
        ctx.save["game"]["modeId"]
            .as_str()
            .and_then(|id| ctx.data["modeDatas"][id]["difficultyFactor"].as_f64())
    }
    .unwrap_or(1.0);
    let (quest, enemy, fight_score) = fight_score(ctx.data, stage_id, &current["save"]);
    let score = scale(power_score.saturating_add(fight_score), factor);
    let success = flag(&ctx.private["runSuccess"]);
    let first = success && number(&ctx.save["map"]["node"][&node]["state"]) < 2;
    let band = current["band"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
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
        .as_i64()
        .unwrap_or(0);
    if gold >= 500 && ctx.save["band"]["band_merchant"].is_object() {
        ctx.save["band"]["band_merchant"]["level"] =
            json!(number(&ctx.save["band"]["band_merchant"]["level"]).max(1));
        effects::refresh_band_levels(ctx);
    }
    let band_rank = number(&ctx.data["bandDataMap"][&band]["sortId"]);
    let band_goal = number(&ctx.data["gameConst"]["bandAchievementScore"]);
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
    let drop = &ctx.data["stageDropData"][stage_id];
    let mut reward = Rewards::default();
    if first {
        for (id, amount) in drop["rewardFirstItems"].as_object().into_iter().flatten() {
            grant(
                ctx,
                id,
                fixed_amount(amount),
                &mut reward.first,
                &mut reward.shop_coin_max,
            )?;
        }
    }
    for (id, rate) in drop["rewardNormalItems"].as_object().into_iter().flatten() {
        grant(
            ctx,
            id,
            scaled(score, rate),
            &mut reward.score,
            &mut reward.shop_coin_max,
        )?;
    }
    if difficulty_level >= number(&ctx.data["gameConst"]["hardDifficultyLevel"]) {
        for (id, rate) in drop["rewardHardItems"].as_object().into_iter().flatten() {
            grant(
                ctx,
                id,
                scaled(score, rate),
                &mut reward.extra,
                &mut reward.shop_coin_max,
            )?;
        }
    }
    if explore {
        let decoration = format!("{}_building_base_decoration_5", ctx.topic);
        let box_cap = number(&ctx.data["gameConst"]["luckyRewardMax"])
            .max(0)
            .saturating_mul(number(&stage["maxDay"]).max(0));
        let lucky = number(&ctx.private["boxDrop"]).clamp(0, box_cap);
        grant(
            ctx,
            &decoration,
            lucky,
            &mut reward.extra,
            &mut reward.shop_coin_max,
        )?;
    }
    progress::unlock_map(ctx, &node, success)?;
    if explore && success {
        progress::pass_difficulty(ctx)?;
    }
    ctx.save["current"] = Value::Null;
    ctx.private["battle"] = Value::Null;
    let response = json!({
        "score": {"power": power, "powerScore": power_score, "quest": quest, "enemy": enemy,
            "difficultyId": difficulty, "scoreFactor": factor, "totalScore": score},
        "reward": {"first": reward.first, "score": reward.score, "extra": reward.extra, "shopCoinMax": reward.shop_coin_max},
        "detail": detail,
    });
    ctx.private["lastSettlement"] = response.clone();
    Ok(response)
}

fn fight_score(data: &Value, stage_id: &str, save: &Value) -> (Value, Value, i64) {
    let mut total = 0i64;
    let mut categories = BTreeMap::<i64, i64>::new();
    for task in list(&save["taskSave"]["finished"]) {
        let difficulty = task
            .as_str()
            .map(|id| number(&data["taskData"][id]["difficulty"]))
            .unwrap_or(0);
        if (1..=3).contains(&difficulty) {
            *categories.entry(difficulty).or_default() += 1;
        }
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
    (Value::Object(quest), Value::Object(enemy), total)
}

fn fixed_amount(value: &Value) -> i64 {
    value.as_i64().unwrap_or(0).max(0)
}

fn scaled(score: i64, value: &Value) -> i64 {
    scale(score, value.as_f64().unwrap_or(0.0))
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
            let delta = ctx
                .template_shop
                .and_then(|tables| tables.sandbox_points_room(ctx.player, shop, ctx.now))
                .map_or(amount, |room| room.min(amount));
            *shop_coin_max |= delta < amount;
            if delta > 0 {
                let path = ["tshop", shop, "coin"];
                let balance = ctx.player.get_i64(&path).unwrap_or(0).max(0);
                ctx.player.set_i64(&path, balance.saturating_add(delta))?;
            }
            delta
        }
        "TECHPOINT" => {
            let balance = number(&ctx.save["tech"]["token"]);
            let spent: i64 = list(&ctx.save["tech"]["unlock"])
                .iter()
                .filter_map(Value::as_str)
                .map(|id| number(&ctx.data["developmentData"][id]["tokenCost"]))
                .sum();
            let cap =
                number(&ctx.data["gameConst"]["developmentPointsTotal"]).saturating_sub(spent);
            let granted = amount.min(cap.saturating_sub(balance).max(0));
            ctx.save["tech"]["token"] = json!(balance + granted);
            granted
        }
        "BASECOIN" => {
            let max = number(&ctx.data["gameConst"]["baseCoinMax"]);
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
