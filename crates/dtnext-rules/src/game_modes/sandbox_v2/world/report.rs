use super::{flag, number, Context};
use anyhow::Result;
use serde_json::{json, Map, Value};

pub(super) fn add_score(ctx: &mut Context<'_>, key: &str, score: i64) {
    if score > 0
        && !flag(&ctx.save["status"]["isGuide"])
        && !flag(&ctx.save["status"]["isChallenge"])
    {
        let current = number(&ctx.private["world"]["score"][key]);
        ctx.private["world"]["score"][key] = json!(current.saturating_add(score));
    }
}

pub(super) fn tech_cost(row: &Value) -> i64 {
    number(&row["tokenCost"]).max(0)
}

pub(super) fn assess(ctx: &mut Context<'_>, day: i64) -> Result<()> {
    let week = std::mem::take(&mut ctx.private["world"]["score"]);
    let day_score = day_points(day);
    let ap = number(&week["apScore"]);
    let explore = number(&week["exploreScore"]);
    let rift = number(&week["riftScore"]);
    let tactical = number(&week["tactical"]);
    let food = number(&week["food"]);
    let building = building_points(ctx);
    let base = number(&ctx.save["base"]["baseLv"]);
    let score_factor = ctx.data["baseUpdate"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| number(&entry["baseLevel"]) == base)
        .map(|entry| &entry["scoreFactor"]);
    let ratio = score_factor.and_then(Value::as_str).unwrap_or("1");
    let factor = ratio.parse::<f64>().unwrap_or(1.0);
    let raids = week["enemyRush"].as_object().cloned().unwrap_or_default();
    let raid_points = raids
        .values()
        .filter_map(Value::as_array)
        .map(|row| row.get(1).map_or(0, number))
        .sum::<i64>();
    let score = (((day_score
        + ap
        + tactical
        + food
        + building.values().map(number).sum::<i64>()
        + raid_points) as f64
        * factor) as i64)
        .saturating_add(explore)
        .saturating_add(rift);
    let mut token = 0;
    let mut cent = number(&ctx.save["tech"]["cent"]);
    let mut coin = 0;
    if !flag(&ctx.save["status"]["isChallenge"]) && !flag(&ctx.save["status"]["isGuide"]) {
        let threshold = number(&ctx.data["gameConst"]["techProgressScore"]).max(1);
        let bank = number(&ctx.save["tech"]["token"]);
        let spent = ctx.save["tech"]["unlock"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|id| tech_cost(&ctx.data["developmentData"][id]))
            .sum::<i64>();
        let total_cost = ctx.data["developmentData"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, row)| tech_cost(row))
            .sum::<i64>();
        let room = total_cost.saturating_sub(bank).saturating_sub(spent).max(0);
        let credit = cent
            .saturating_add(score)
            .min(room.saturating_mul(threshold));
        token = credit / threshold;
        cent = credit % threshold;
        ctx.save["tech"]["token"] = json!(bank.saturating_add(token));
        ctx.save["tech"]["cent"] = json!(cent);
        coin = ctx.credit_prosperity(score)?;
    }
    ctx.save["main"]["report"]["settle"] = json!({
        "score":score,"scoreRatio":ratio,"techToken":token,"techCent":cent,"shopCoin":coin,"shopCoinMax":coin<score,
        "detail":{"dayScore":day_score,"apScore":ap,"exploreScore":explore,"hasRift":rift>0,"riftScore":rift,"enemyRush":raids,"home":building,"make":{"food":food,"tactical":tactical}}
    });
    Ok(())
}

fn day_points(day: i64) -> i64 {
    // 沙洲遗闻「繁荣馈赠」保留的完结版生息日计分档位。
    [
        (60, 100),
        (51, 90),
        (42, 80),
        (33, 70),
        (24, 60),
        (15, 50),
        (9, 40),
        (6, 30),
        (3, 10),
    ]
    .into_iter()
    .find(|(threshold, _)| day >= *threshold)
    .map_or(0, |(_, score)| score)
}

fn building_points(ctx: &Context<'_>) -> Map<String, Value> {
    ctx.data["buildingNodeScoreData"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, row)| {
            let buildings = ctx.save["main"]["stage"]["node"][id]["building"].as_array();
            let score = buildings
                .into_iter()
                .flatten()
                .filter_map(|building| building["key"].as_str())
                .map(|key| match number(&ctx.items[key]["itemRarity"]) {
                    2 => 1,
                    3 => 3,
                    4 => 5,
                    5 => 50,
                    _ => 0,
                })
                .sum::<i64>()
                .min(number(&row["limitScore"]));
            (id.clone(), json!(score))
        })
        .collect()
}
