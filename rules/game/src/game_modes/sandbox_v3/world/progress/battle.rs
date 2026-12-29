use anyhow::Result;
use dtnext_rules_core::prelude::*;

use super::super::effects;
use super::achievements::{accumulate, record_achievement};
use super::{list, number, unlock_music, ConfigValue, Context};

pub(in crate::game_modes::sandbox_v3) fn record_battle_statistics(
    ctx: &mut Context<'_>,
    stats: &Value,
) -> Result<()> {
    if let Some(kills) = stats["bossKill"].as_object() {
        let played = list(&ctx.data["gameConst"]["neutralBossEnemyId"])
            .iter()
            .filter_map(Value::as_str)
            .any(|id| kills.get(id).is_some_and(|count| number(count) > 0));
        if played {
            unlock_music(ctx, "music_sandbox_v3_5")?;
        }
    }
    let animals = number(&stats["musbeastKill"]).clamp(0, i32::MAX.into());
    let gained = &stats["gainItem"];
    advance_bands(ctx, animals, gained);
    if ctx.save["current"]["game"]["difficultyId"]
        .as_str()
        .is_none_or(str::is_empty)
    {
        return Ok(());
    }
    record_run_items(ctx, animals, gained)
}

fn advance_bands(ctx: &mut Context<'_>, animals: i64, gained: &Value) {
    let flax = format!("{}_flax", ctx.topic);
    for (id, delta) in [
        ("band_nomadic", animals),
        (
            "band_tailor",
            number(&gained[&flax]).clamp(0, i32::MAX.into()),
        ),
    ] {
        let band = &mut ctx.save["band"][id];
        if !band.is_object() || number(&band["level"]) > 0 {
            continue;
        }
        let value = number(&band["cond"][0]).saturating_add(delta).min(100);
        band["cond"] = json!([value, 100]);
        if value == 100 {
            band["level"] = json!(1);
        }
    }
    effects::refresh_band_levels(ctx);
}

fn record_run_items(ctx: &mut Context<'_>, animals: i64, gained: &Value) -> Result<()> {
    for (index, (item, target)) in [
        ("fiber", 10),
        ("leather", 10),
        ("binder", 10),
        ("protein", 10),
        ("rice", 30),
        ("fabric", 30),
        ("animalKills", 20),
    ]
    .into_iter()
    .enumerate()
    {
        let amount = if item == "animalKills" {
            animals
        } else {
            number(&gained[format!("{}_{item}", ctx.topic)]).clamp(0, i32::MAX.into())
        };
        let count = number(&ctx.private["runStats"][item]).saturating_add(amount);
        ctx.private["runStats"][item] = json!(count);
        record_achievement(
            ctx,
            &format!("achieve_3_{}", index + 16),
            i64::from(count >= target),
            1,
        )?;
    }
    Ok(())
}

pub(super) fn record_finish(
    ctx: &mut Context<'_>,
    before: &Value,
    before_private: &Value,
) -> Result<()> {
    let current = &ctx.save["current"];
    let saved = &current["save"];
    let previous_save = &before["current"]["save"];
    let tasks = number(&ctx.private["taskCount"]) - number(&before_private["taskCount"]);
    let bosses = number(&ctx.private["bossCount"]) - number(&before_private["bossCount"]);
    let elite = number(&saved["enemyDeathCountByLevel"]["1"])
        - number(&previous_save["enemyDeathCountByLevel"]["1"]);
    let power = number(&current["game"]["power"]) - number(&before["current"]["game"]["power"]);
    let aesth = number(&current["game"]["aesth"]) - number(&before["current"]["game"]["aesth"]);
    let pros = number(&current["game"]["pros"]) - number(&before["current"]["game"]["pros"]);

    record_dungeon(ctx, bosses)?;
    for (id, delta, target) in [
        ("achieve_3_8", elite, 3),
        ("achieve_3_9", bosses, 1),
        ("achieve_3_13", power, 1000),
        ("achieve_3_14", aesth, 1000),
        ("achieve_3_15", pros, 1000),
        ("achieve_3_26", tasks, 50),
    ] {
        accumulate(ctx, id, delta, target)?;
    }
    Ok(())
}

fn record_dungeon(ctx: &mut Context<'_>, bosses: i64) -> Result<()> {
    let current = &ctx.save["current"];
    let Some(id) = current["game"]["difficultyId"]
        .as_str()
        .filter(|id| !id.is_empty())
    else {
        return Ok(());
    };
    let level = ctx.data["exploreStageDifficultyData"][id].config_count("difficultyLevel")?;
    if bosses > 0 {
        let key = level.to_string();
        let count = number(&ctx.private["dungeonBossKills"][&key]);
        ctx.private["dungeonBossKills"][&key] = json!(count.saturating_add(bosses));
    }
    let pros = number(&current["game"]["pros"]);
    let aesth = number(&current["game"]["aesth"]);
    record_achievement(ctx, "achieve_3_23", i64::from(pros >= 300), 1)?;
    record_achievement(ctx, "achieve_3_24", i64::from(aesth >= 200), 1)
}
