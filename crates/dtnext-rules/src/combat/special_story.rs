use std::sync::Arc;
use dtnext_rules_core::activity::{stage_cleared, stage_state};
use dtnext_rules_core::battle_stats;
use dtnext_rules_core::character::base_char_id;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::stage::{self, STAGE_TABLE, STAGES_CONTAINER};
use crate::activities::shared::{battle::GrantedBattle, stages};
use crate::activity_checkin::year5;

struct Stories(Vec<(String, String)>);

fn stories(package: &Package) -> Arc<Stories> {
    package.cached_projection(|| {
        let mut list: Vec<_> = package.records(STAGE_TABLE, STAGES_CONTAINER).filter_map(|(id, row)| {
            if row.enum_name("StageType", dtnext_data::enums::STAGE_TYPE) != Some("SPECIAL_STORY") {
                return None;
            }
            Some((id.to_owned(), row.nonempty_str("ZoneId")?.to_owned()))
        }).collect();
        list.sort_unstable();
        Stories(list)
    })
}

fn discovered(state: &mut PlayerState, id: &str) -> bool {
    state.get_i64_or_zero(&["dungeon", "cowLevel", id, "fts"]) > 0
}

pub(crate) fn accessible(state: &mut PlayerState, package: &Package, id: &str, now: i64) -> bool {
    if !discovered(state, id) {
        return false;
    }
    let Some(info) = stages::stage_record_at(package, id, now)
        .and_then(|row| row.list("S_extraInfo"))
        .and_then(|rows| rows.table(0))
    else { return false };
    info.nonempty_str("KeyItemId").is_none_or(|item| state.inventory_count(item) > 0)
}

pub(crate) fn unlocked(state: &mut PlayerState, package: &Package, now: i64) -> Vec<String> {
    stories(package).0.iter()
        .filter(|(id, _)| discovered(state, id)
            && stages::resolve_player_stage_at(state, package, id, now).is_some())
        .map(|(id, _)| id.clone())
        .collect()
}

pub(crate) fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    zone: Option<&str>,
    battle: Option<&GrantedBattle<'_>>,
) -> RuleResult {
    for (id, owner) in &stories(package).0 {
        if zone.is_some_and(|zone| zone != owner.as_str())
            || (owner == year5::ZONE_ID && !year5::chapter_ready(state, package, now))
            || stages::stage_not_open_yet(package, id, now)
            || !crate::mainss::player_stage_open(state, package, id, now)
        {
            continue;
        }
        let row = stages::stage_record_at(package, id, now).or_internal("隐藏剧情关卡缺失")?;
        let path = ["dungeon", "cowLevel", id.as_str()];
        let mut progress = match state.get(&path) {
            Some(Value::Object(progress)) => progress,
            _ => Map::new(),
        };
        let stored = progress.field_array("val");
        let conditions = row.list("S_extraCondition").filter(|list| !list.is_empty())
            .or_internal("隐藏剧情解锁条件缺失")?;
        let mut values = vec![Value::Null; conditions.len()];
        let mut ready = true;
        for condition in conditions.records() {
            let index = condition.require_i64("Index")? as usize;
            let slot = values.get_mut(index).filter(|v| v.is_null()).or_internal("隐藏剧情条件编号无效")?;
            let prev = stored.and_then(|values| values.get(index));
            let args = condition.list("UnlockParam").or_internal("隐藏剧情缺少解锁参数")?;
            let first = args.str(0).or_internal("隐藏剧情缺少解锁目标")?;
            let second = args.str(1).or_internal("隐藏剧情缺少解锁条件")?;
            let template = condition.require_str("Template")?;
            if template == "ReadStorySome" {
                let target = second.parse::<i64>().ok().filter(|n| *n > 0).or_internal("隐藏剧情阅读数量无效")?;
                let read = first.split(';').filter(|stage| stage_cleared(state, stage)).count() as i64;
                let read = read.max(prev.and_then(|v| v[0].as_i64()).unwrap_or_default());
                *slot = json!([read, target]);
                ready &= read >= target;
            } else {
                let rank = first.parse::<i64>().ok().or_internal("隐藏剧情通关星级无效")?;
                let required = args.str(2).or_internal("隐藏剧情缺少作战目标")?;
                let matched = prev.and_then(Value::as_bool) == Some(true)
                    || battle.is_some_and(|battle| {
                        battle.rank >= rank && second.split(',').any(|stage| stage == battle.stage)
                            && battle_matches(state, battle, template, required, args.str(3))
                    });
                *slot = json!(matched);
                ready &= matched;
            }
        }
        if values.iter().any(Value::is_null) {
            return Err(RuleError::internal("隐藏剧情解锁条件无效"));
        }
        let passed = stage::prerequisites(package, &row).or_internal("隐藏剧情前置关卡无效")?
            .all(|(stage, rank)| stage_state(state, stage) >= rank);
        let unlocked = progress.field_i64("fts").filter(|ts| *ts > 0)
            .or_else(|| ((passed && ready) || stage_cleared(state, id)).then_some(now));
        // 第八章未触发的单条件记录在存档中为 []，多条件关则逐项保存。
        if unlocked.is_none() && owner == "main_8" {
            values.clear();
        }
        progress.insert("id".into(), json!(id));
        progress.insert("type".into(), json!("STAGE"));
        progress.insert("val".into(), Value::Array(values));
        progress.insert("fts".into(), json!(unlocked.unwrap_or(-1)));
        progress.entry("rts").or_insert(json!(-1));
        state.set_value(&path, Value::Object(progress))?;
        // fts 和关卡条目同时出现。纪念物另行决定能否阅读和领奖。
        if unlocked.is_some() && !state.contains(&["dungeon", "stages", id]) {
            state.seed_dungeon_stage(id)?;
        }
    }
    Ok(())
}

fn battle_matches(
    state: &mut PlayerState,
    battle: &GrantedBattle<'_>,
    template: &str,
    unit: &str,
    extra: Option<&str>,
) -> bool {
    let stats = battle.stats;
    match template {
        "PassStageWithChar" => crate::battle::squad_char_stats(state, battle.squad)
            .iter().any(|(id, _, _)| base_char_id(id) == unit),
        "PassStageWithTemplate" => battle.squad["slots"].array_items()
            .any(|slot| slot.field_str("currentTmpl") == Some(unit)),
        "PassStageWithEnemyAlive" | "PassStageWithEnemyHp" => {
            if battle_stats::enemy_total(&stats["enemyStats"], "REACH_EXIT", |enemy| enemy == unit) == 0 {
                return false;
            }
            if template == "PassStageWithEnemyAlive" {
                return true;
            }
            let Some(min) = extra.and_then(|v| v.parse::<f64>().ok()) else { return false };
            stats["extraBattleInfo"].object_entries().any(|(key, count)| {
                matches!(battle_stats::hp_ratio(key), Some((id, Some(hp))) if id == unit && hp >= min)
                    && battle_stats::nonnegative_stat(count).is_some_and(|count| count > 0)
            })
        }
        "PassStageWithCharAlive" => {
            let Some(ally) = extra else { return false };
            let chars = &stats["charStats"];
            [unit, ally].into_iter().all(|id| {
                (stats["charList"].get(id).is_some()
                    || battle_stats::char_total(chars, "SPAWN", |key| key == id) > 0
                    || battle_stats::nonnegative_stat(&stats["extraBattleInfo"][format!("SPAWN,{id}")])
                        .is_some_and(|count| count > 0))
                    && battle_stats::required_total(chars, |key| {
                        key["charId"] == id && matches!(battle_stats::char_counter(key), Some("DEAD" | "WITHDRAW"))
                    }) == Some(0)
            })
        }
        _ => false,
    }
}
