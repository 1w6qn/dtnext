use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::RuleError;
use crate::battle::{default_stage_state, resolve_stage_at, stage_conditions_satisfied};

use super::content::{self, TaskKind};
use super::{
    DOING, DONE, ENTRY_STAGE, ORIGINAL, RERUN, RETRO, context, edition_at, retro_available,
    retro_unlocked, stage_belongs, stage_clear, sync_map, task_path,
};

pub(crate) fn retro_stage(package: &Package, id: &str, now: i64) -> bool {
    stage_belongs(id) && edition_at(package, now, false).is_none() && retro_available(package, now)
}

pub(crate) fn stage_open(package: &Package, id: &str, now: i64) -> Option<bool> {
    if !stage_belongs(id) {
        return None;
    }
    let Some(edition) = edition_at(package, now, false) else {
        return Some(retro_stage(package, id, now));
    };
    let open = package
        .record("stage_table", "Stages", id)
        .and_then(|row| row.str("ZoneId"))
        .and_then(|zone| {
            zone.strip_prefix(RERUN)
                .or_else(|| zone.strip_prefix(ORIGINAL))
        })
        .and_then(|zone| package.record("zone_table", "ZoneValidInfo", &format!("{edition}{zone}")))
        .is_some_and(|row| {
            matches!((row.i64("StartTs"), row.i64("EndTs")),
            (Some(start), Some(end)) if (start..=end).contains(&now))
        });
    Some(open)
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    now: i64,
) -> bool {
    !stage_belongs(id)
        || (stage_clear(state, ENTRY_STAGE)
            && (!retro_stage(package, id, now) || retro_unlocked(state)))
}

pub(super) fn seed_stage_entries(
    state: &mut PlayerState,
    package: &Package,
    mode: &str,
    now: i64,
) -> Result<(), RuleError> {
    if mode != RETRO && edition_at(package, now, false).is_none() {
        return Ok(());
    }
    for id in ["act21side_st01", "act21side_ex01", "act21side_s01"] {
        let path = ["dungeon", "stages", id];
        if !state.contains(&path) && stage_open(package, id, now) == Some(true) {
            if let Some(stage) = resolve_stage_at(package, id, now) {
                if stage_conditions_satisfied(state, &stage.unlock_conditions) {
                    state.set_value(&path, default_stage_state(id))?;
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn escort_stage(package: &Package, id: &str) -> bool {
    stage_belongs(id)
        && package
            .record("stage_table", "Stages", id)
            .is_some_and(|row| row.str("Code") == Some("IS-QT"))
}

pub(crate) fn escort_task(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    now: i64,
) -> Result<Option<String>, RuleError> {
    let mode = if retro_stage(package, id, now) {
        Some(RETRO)
    } else {
        edition_at(package, now, false)
    };
    let Some(mode) = mode else {
        return Ok(None);
    };
    let data = content::load(package)?;
    sync_map(state, package, &data, mode, now)?;
    for (&task_id, task) in &data.tasks {
        if matches!(task.kind, TaskKind::Battle { stage, .. } if id == stage) {
            let Ok((_, _, DOING)) = super::actionable_task(state, &data, task_id) else {
                return Ok(None);
            };
            return Ok(Some(task_id.to_owned()));
        }
    }
    Ok(None)
}

pub(crate) fn on_public_stage_clear(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> Result<(), RuleError> {
    if stage_belongs(stage) || stage == ENTRY_STAGE {
        if let Some(mode) = context(state, package, now) {
            super::economy::sync_activity(state, package, now)?;
            seed_stage_entries(state, package, mode, now)?;
            let data = content::load(package)?;
            sync_map(state, package, &data, mode, now)?;
            crate::medal_progress::settle_siracusano_medals(state, package, now)?;
        }
    }
    Ok(())
}

pub(crate) fn complete_escort(
    state: &mut PlayerState,
    package: &Package,
    started_at: i64,
    id: &str,
    task_id: &str,
    rank: i64,
    stats: &Value,
) -> Result<(), RuleError> {
    if !meets_objective(id, rank, stats) {
        return Ok(());
    }
    let mode = if retro_stage(package, id, started_at) {
        RETRO
    } else {
        edition_at(package, started_at, false)
            .ok_or_else(|| RuleError::internal("护卫战斗缺少开战期次"))?
    };
    let data = content::load(package)?;
    let task = data
        .tasks
        .get(task_id)
        .filter(|task| matches!(task.kind, TaskKind::Battle { stage, .. } if stage == id))
        .ok_or_else(|| RuleError::internal("护卫战斗与个人事项不匹配"))?;
    let card = data.rings[task.ring].card;
    if super::task_status(state, card, task.ring, task_id) == DOING
        && super::ring_status(state, card, task.ring) == DOING
    {
        state.set_i64(&task_path(card, task.ring, task_id, "state"), DONE)?;
        crate::system_push::enqueue(state, "siracusaMapBattleTask", json!({"taskId":task_id}))?;
        state.set_value(
            &task_path(card, task.ring, task_id, "progress"),
            json!({"value": 1, "target": 1}),
        )?;
        sync_map(state, package, &data, mode, started_at)?;
        crate::medal_progress::settle_siracusano_medals(state, package, started_at)?;
    }
    Ok(())
}

enum Objective {
    Defeat(&'static str, i64),
    SaveCivilians(i64),
    VendettaAtMost(i64),
}

fn enemy_count(rows: &[Value], id: &str, name: &str, discriminant: i64) -> i64 {
    rows.iter()
        .filter(|row| {
            let key = &row["Key"];
            key["enemyId"] == id
                && (key["counterType"] == name || key["counterType"] == discriminant)
                && key["isInvalidKilled"] != true
        })
        .map(|row| crate::medal_progress::stat_number(row.get("Value")).max(0))
        .fold(0, i64::saturating_add)
}

fn meets_objective(stage: &str, rank: i64, stats: &Value) -> bool {
    use Objective::*;
    // 现行内容包保留了护卫任务说明，结构化条件字段为空。
    let (minimum, objective) = match stage {
        "act21side_01_t" => (3, SaveCivilians(1)),
        "act21side_04_m2" => (3, SaveCivilians(3)),
        "act21side_09_t" => (2, SaveCivilians(5)),
        "act21side_01_m" => (2, Defeat("enemy_1055_ganman", 5)),
        "act21side_06_m" => (2, Defeat("enemy_1281_sgcar", 2)),
        "act21side_03_m1" => (2, Defeat("enemy_1278_sgbow", 5)),
        "act21side_03_m2" => (3, Defeat("enemy_1283_sgkill", 1)),
        "act21side_05_m2" => (3, Defeat("enemy_1280_sgmag", 2)),
        "act21side_02_t" | "act21side_05_t" => (3, Defeat("enemy_1285_sgwlf", 1)),
        "act21side_06_t" => (2, Defeat("enemy_1285_sgwlf", 1)),
        "act21side_02_m" | "act21side_04_m1" | "act21side_05_m1" => (2, VendettaAtMost(1)),
        _ => return false,
    };
    if rank < minimum {
        return false;
    }
    let Some(rows) = stats
        .get("enemyStats")
        .and_then(Value::as_array)
        .filter(|rows| !rows.is_empty())
    else {
        return false;
    };
    match objective {
        Defeat(id, target) => enemy_count(rows, id, "HP_ZERO", 0) >= target,
        SaveCivilians(target) => {
            const CIVILIAN: &str = "enemy_3004_speople";
            let encountered = enemy_count(rows, CIVILIAN, "ENCOUNTER", 3);
            let lost = enemy_count(rows, CIVILIAN, "HP_ZERO", 0)
                .saturating_add(enemy_count(rows, CIVILIAN, "FALLDOWN", 1));
            encountered.saturating_sub(lost) >= target
        }
        VendettaAtMost(target) => {
            let triggers = stats["skillTrigStats"].as_array().and_then(|skills| {
                skills
                    .iter()
                    .filter(|row| row["Key"]["skillId"] == "sktok_vgctrl")
                    .map(|row| crate::medal_progress::stat_number(row.get("Value")).max(0))
                    .reduce(i64::saturating_add)
            });
            // 这三个关卡没有固定灭迹人。清算每触发一次就会召唤一名。
            triggers.unwrap_or_else(|| enemy_count(rows, "enemy_1283_sgkill", "ENCOUNTER", 3))
                <= target
        }
    }
}
