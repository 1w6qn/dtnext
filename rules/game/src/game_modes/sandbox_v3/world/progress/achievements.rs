use std::collections::BTreeSet;

use anyhow::{Context as _, Result};
use dtnext_rules_core::prelude::*;

use super::{add_unique, list, number, quests::STORY_LINES, rows, string, Action, Context};
use crate::game_modes::sandbox_v3::recruit;

pub(in crate::game_modes::sandbox_v3) fn record_achievement(
    ctx: &mut Context<'_>,
    id: &str,
    progress: i64,
    target: i64,
) -> Result<()> {
    update_achievement(&mut ctx.save, ctx.data, id, progress, target)
}

pub(in crate::game_modes::sandbox_v3) fn record_zone_achievements(
    save: &mut Value,
    data: &Value,
) -> Result<()> {
    for index in 1..=4 {
        let opened = save["map"]["zone"][format!("z_2_{index}")].is_object();
        update_achievement(
            save,
            data,
            &format!("achieve_3_{index}"),
            i64::from(opened),
            1,
        )?;
    }
    Ok(())
}

fn update_achievement(
    save: &mut Value,
    data: &Value,
    id: &str,
    progress: i64,
    target: i64,
) -> Result<()> {
    if !data["achievementData"][id].is_object()
        || list(&save["collect"]["complete"]["achievement"]).contains(&json!(id))
    {
        return Ok(());
    }
    let pending = &mut save["collect"]["pending"]["achievement"];
    let progress = progress.max(number(&pending[id][0])).max(0);
    if progress >= target {
        pending
            .as_object_mut()
            .context("成就存档结构损坏")?
            .remove(id);
        add_unique(&mut save["collect"]["complete"]["achievement"], json!(id))?;
    } else {
        pending[id] = json!([progress, target]);
    }
    Ok(())
}

pub(super) fn accumulate(ctx: &mut Context<'_>, id: &str, delta: i64, target: i64) -> Result<()> {
    let current = number(&ctx.save["collect"]["pending"]["achievement"][id][0]);
    record_achievement(ctx, id, current.saturating_add(delta.max(0)), target)
}

fn count(value: &Value) -> i64 {
    list(value).len() as i64
}

pub(super) fn record_world(ctx: &mut Context<'_>) -> Result<()> {
    record_base(ctx)?;
    record_story(ctx)?;
    record_zone_achievements(&mut ctx.save, ctx.data)?;
    for (index, difficulty) in [0, 3, 5].into_iter().enumerate() {
        let pass =
            number(&ctx.save["dungeon"]["difficulty"][format!("difficulty_{difficulty}")]["state"])
                >= 2;
        record_achievement(ctx, &format!("achieve_3_{}", index + 5), i64::from(pass), 1)?;
    }
    Ok(())
}

fn record_base(ctx: &mut Context<'_>) -> Result<()> {
    let base = number(&ctx.save["base"]["level"]);
    let cookbook = count(&ctx.save["inventory"]["cookbook"]);
    let tech = count(&ctx.save["tech"]["unlock"]);
    let base_debris = count(&ctx.save["base"]["debris"]);
    let base_score = number(&ctx.save["base"]["score"]);
    let electric = number(&ctx.private["electricPower"]);
    let base_npc =
        count(&ctx.save["npc"]["base"]["trap"]) + count(&ctx.save["npc"]["base"]["enemy"]);
    let band_count = ctx.save["band"]
        .object_entries()
        .filter(|(_, band)| number(&band["level"]) > 0)
        .count() as i64;
    for (id, value, target) in [
        ("achieve_2_1", base, 8),
        ("achieve_2_2", base, 12),
        ("achieve_2_3", electric, 4000),
        ("achieve_2_4", base_score, 15000),
        ("achieve_2_6", base_debris, 20),
        ("achieve_2_7", base_npc, 5),
        ("achieve_2_12", cookbook, 15),
        (
            "achieve_2_13",
            cookbook,
            rows(&ctx.data["cookbookData"])?.len() as i64,
        ),
        (
            "achieve_2_14",
            tech,
            rows(&ctx.data["developmentData"])?.len() as i64,
        ),
        ("achieve_3_25", band_count, 6),
    ] {
        record_achievement(ctx, id, value, target)?;
    }
    Ok(())
}

fn record_story(ctx: &mut Context<'_>) -> Result<()> {
    for (index, line) in STORY_LINES.into_iter().enumerate() {
        let complete = list(&ctx.save["quest"]["complete"]).contains(&json!(line));
        let wonder = index >= 4
            || list(&ctx.save["base"]["wonder"]).contains(&json!(format!("wonder_{}", index + 1)));
        record_achievement(
            ctx,
            &format!("achieve_1_{}", index + 1),
            i64::from(complete && wonder),
            1,
        )?;
    }
    Ok(())
}

pub(super) fn record_action(ctx: &mut Context<'_>, action: Action, before: &Value) -> Result<()> {
    if matches!(action, Action::InitRecruit | Action::DailyRecruit) {
        let before = count(&before["current"]["troop"]["slots"]);
        let after = count(&ctx.save["current"]["troop"]["slots"]);
        accumulate(ctx, "achieve_3_10", after - before, 30)?;
    }
    if action == Action::HomeSave {
        let placed = buildings(&ctx.save).difference(&buildings(before)).count() as i64;
        accumulate(ctx, "achieve_2_5", placed, 30)?;
    }
    record_base_action(ctx, action, before)?;
    if matches!(
        action,
        Action::ChooseBand | Action::BattleFinish | Action::ShopBuy
    ) {
        record_bag_gains(ctx, before)?;
    }
    match action {
        Action::ShopBuy | Action::ShopRefresh | Action::ShopBuyRecruit => {
            let gold = string(&ctx.data["gameConst"], "giveUpRewardItemId")?;
            let spent = number(&before["current"]["bag"]["coin"][gold])
                - number(&ctx.save["current"]["bag"]["coin"][gold]);
            accumulate(ctx, "achieve_3_27", spent, 1000)
        }
        Action::EatFood
            if ctx.save["current"]["troop"]["food"] != before["current"]["troop"]["food"] =>
        {
            accumulate(ctx, "achieve_3_28", 1, 20)
        }
        Action::EventChoice => {
            let sent = count(&ctx.save["current"]["troop"]["removeChar"])
                > count(&before["current"]["troop"]["removeChar"]);
            accumulate(ctx, "achieve_3_29", i64::from(sent), 10)
        }
        _ => Ok(()),
    }
}

fn buildings(save: &Value) -> BTreeSet<(String, String)> {
    save["base"]["building"]
        .object_entries()
        .flat_map(|(id, entries)| {
            list(entries)
                .iter()
                .map(move |entry| (id.clone(), entry["pos"].to_string()))
        })
        .collect()
}

fn record_base_action(ctx: &mut Context<'_>, action: Action, before: &Value) -> Result<()> {
    let components = string(&ctx.data["gameConst"], "basementGoldItemId")?;
    let before_components = number(&before["inventory"]["coin"][components]);
    let after_components = number(&ctx.save["inventory"]["coin"][components]);
    match action {
        Action::ProductionHarvest => {
            let produced = after_components - before_components;
            record_achievement(ctx, "achieve_2_8", i64::from(produced > 0), 1)?;
            accumulate(ctx, "achieve_2_9", produced, 10000)
        }
        Action::ChangeDefend => {
            let grade = recruit::total_defend_grade(ctx)?;
            record_achievement(ctx, "achieve_2_11", grade, 120)
        }
        Action::HomeSave | Action::HomeUpgrade | Action::HomeShopBuy => accumulate(
            ctx,
            "achieve_2_10",
            before_components - after_components,
            10000,
        ),
        _ => Ok(()),
    }
}

fn record_bag_gains(ctx: &mut Context<'_>, before: &Value) -> Result<()> {
    let before_bag = &before["current"]["bag"];
    let after_bag = &ctx.save["current"]["bag"];
    let gained = |key: &str| {
        list(&after_bag[key])
            .iter()
            .filter(|id| !list(&before_bag[key]).contains(id))
            .count() as i64
    };
    let relics = gained("relic");
    let recipes = gained("recipe");
    accumulate(ctx, "achieve_3_11", relics, 20)?;
    accumulate(ctx, "achieve_3_12", recipes, 20)
}

pub(super) fn record_totals(ctx: &mut Context<'_>) -> Result<()> {
    let total = rows(&ctx.data["achievementData"])?.len() as i64;
    for (id, target) in [
        ("achieve_2_15", 10),
        ("achieve_2_16", (total + 1) / 2),
        ("achieve_2_17", total - 1),
    ] {
        let completed = count(&ctx.save["collect"]["complete"]["achievement"]);
        record_achievement(ctx, id, completed, target)?;
    }
    Ok(())
}
