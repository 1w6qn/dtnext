mod achievements;
mod battle;
mod quests;

use anyhow::{Context as _, Result};
use dtnext_rules_core::prelude::*;

use super::super::{add_unique, economy, stage, string, Action};
use super::{rows, unlock_node};
use crate::game_modes::sandbox::{list, number, ConfigValue, Context};

pub(in crate::game_modes::sandbox_v3) use achievements::{
    record_achievement, record_zone_achievements,
};
pub(in crate::game_modes::sandbox_v3) use battle::record_battle_statistics;
pub(super) use quests::update_quests;

pub(in crate::game_modes::sandbox_v3) fn refresh_progress(
    ctx: &mut Context<'_>,
    action: Action,
    before: &Value,
    before_private: &Value,
) -> Result<Vec<String>> {
    refresh_music(ctx, action)?;
    let mut completed_quests = Vec::new();
    if action == Action::HomeSave {
        quests::record_home_dialogs(ctx);
    }
    if matches!(
        action,
        Action::HomeEnter | Action::HomeSave | Action::HomeUpgrade | Action::SettleGame
    ) {
        // 第一轮完成章节后，第二轮开放后续节点并挂上新任务。
        for _ in 0..2 {
            open_map(&mut ctx.save, ctx.data)?;
            completed_quests.extend(update_quests(&mut ctx.save, ctx.data, &ctx.private)?);
        }
        unlock_difficulty(ctx)?;
        economy::sync_base(ctx)?;
    }

    achievements::record_world(ctx)?;
    achievements::record_action(ctx, action, before)?;
    if action == Action::BattleFinish {
        battle::record_finish(ctx, before, before_private)?;
    }
    achievements::record_totals(ctx)?;
    if ctx.save["collect"]["complete"]["achievement"]
        != before["collect"]["complete"]["achievement"]
    {
        economy::refresh_shop_goods(ctx);
    }
    Ok(completed_quests)
}

fn open_map(save: &mut Value, data: &Value) -> Result<()> {
    for (id, node) in rows(&data["mainMapData"]["nodes"])? {
        let before = node["frontNodeId"].str_or_empty();
        let zone = string(node, "zoneId")?;
        let chapter = match id.rsplit('_').next() {
            Some("06") => Some("mainline1"),
            Some("11") => Some("mainline2"),
            Some("16") => Some("mainline3"),
            _ => None,
        };
        let chapter_open =
            chapter.is_none_or(|key| list(&save["quest"]["complete"]).contains(&json!(key)));
        if chapter_open && (before.is_empty() || number(&save["map"]["node"][before]["state"]) >= 2)
        {
            unlock_node(save, id, zone);
        }
    }
    Ok(())
}

fn unlock_difficulty(ctx: &mut Context<'_>) -> Result<()> {
    let difficulties = rows(&ctx.data["exploreStageDifficultyData"])?;
    for (id, row) in difficulties {
        let level = row.config_count("difficultyLevel")?;
        if level == 0 {
            continue;
        }
        let prev = difficulties
            .iter()
            .find(|(_, row)| row["difficultyLevel"].as_i64() == Some(level - 1))
            .map(|(id, _)| id.as_str())
            .context("缺少前置建设难度配置")?;
        let passed = number(&ctx.save["dungeon"]["difficulty"][prev]["state"]) >= 2;
        let zone_rank = match level {
            1 | 2 => 3,
            3 | 4 => 4,
            _ => 5,
        };
        let mut region = false;
        for (id, data) in rows(&ctx.data["mainMapData"]["zones"])? {
            if data.config_count("sortId")? == zone_rank && ctx.save["map"]["zone"][id].is_object()
            {
                region = true;
                break;
            }
        }
        let unlock = passed && region;
        let record = &mut ctx.save["dungeon"]["difficulty"][id];
        if number(&record["state"]) == 0 && unlock {
            record["state"] = json!(1);
        }
        if !list(&row["unlockCondDescList"]).is_empty() {
            record["cond"] = json!([passed, region]);
        }
    }
    Ok(())
}

fn refresh_music(ctx: &mut Context<'_>, action: Action) -> Result<()> {
    let track = match action {
        Action::ChooseBand => "music_sandbox_v3_3",
        Action::HomeEnter
            if number(&ctx.save["base"]["level"])
                >= ctx.data["gameConst"].config_count("basementMapUnlockLevel")? =>
        {
            "music_sandbox_v3_4"
        }
        Action::BattleStart => {
            let (_, stage) = stage(ctx)?;
            match stage["levelBgm"].as_str() {
                Some("sandbox_2_greenvalley") => "music_sandbox_v3_6",
                Some("sandbox_2_vibrantswamp") => "music_sandbox_v3_7",
                Some("sandbox_2_unexploitedmine") => "music_sandbox_v3_8",
                Some("sandbox_2_abandonedplate") => "music_sandbox_v3_9",
                _ => return Ok(()),
            }
        }
        _ => return Ok(()),
    };
    unlock_music(ctx, track)
}

fn unlock_music(ctx: &mut Context<'_>, id: &str) -> Result<()> {
    if ctx.data["archiveMusicUnlockData"][id].is_object() {
        archive_track(&mut ctx.save, id)?;
    }
    Ok(())
}

fn archive_track(save: &mut Value, id: &str) -> Result<()> {
    add_unique(&mut save["collect"]["complete"]["music"], json!(id))?;
    Ok(())
}

fn unlock_default_music(save: &mut Value, data: &Value) -> Result<()> {
    for (id, track) in rows(&data["archiveMusicUnlockData"])? {
        if track["unlockCondDesc"].is_null() {
            archive_track(save, id)?;
        }
    }
    Ok(())
}
