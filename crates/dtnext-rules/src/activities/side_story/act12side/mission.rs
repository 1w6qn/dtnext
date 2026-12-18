use std::collections::HashSet;

use dtnext_data::Package;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_rules_core::mission::{activity_missions, MissionDef};
use dtnext_state::PlayerState;
use serde_json::Value;

use super::content;
use crate::RuleError;
use dtnext_rules_core::mission::{advance_auto_activity_mission, complete_rewardless_activity_group};

const ORIGINAL_POINTS: &str = "act12side_point_cmemomedal";
const RERUN_POINTS: &str = "act12side_point_cmemomedal_rep_1";

pub(crate) struct Battle<'a> {
    pub activity_id: &'a str,
    pub stage_id: &'a str,
    pub complete_state: i64,
    pub kills: i64,
    pub charms: &'a [String],
    pub stats: Option<&'a Value>,
}

impl Battle<'_> {
    fn matches_stage(&self, stages: &str) -> bool {
        stages.split('^').any(|stage| stage == self.stage_id)
    }

    fn completed(&self, stages: &str, grade: &str) -> Option<bool> {
        Some(self.matches_stage(stages) && self.complete_state >= grade.parse::<i64>().ok()?)
    }

    fn enemy_kills(&self, enemy_id: &str) -> i64 {
        self.stats
            .and_then(|stats| stats.get("enemyStats"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|row| {
                let key = &row["Key"];
                key["enemyId"].as_str() == Some(enemy_id)
                    && key["counterType"].as_str() == Some("HP_ZERO")
            })
            .filter_map(|row| stat_count(&row["Value"]))
            .fold(0, i64::saturating_add)
    }

    fn extra_count(&self, parts: &[&str]) -> Option<i64> {
        self.stats?
            .get("extraBattleInfo")?
            .as_object()?
            .iter()
            .filter(|(key, _)| parts.iter().all(|part| key.contains(part)))
            .try_fold(0i64, |total, (_, value)| {
                Some(total.saturating_add(stat_count(value)?))
            })
    }

    fn matching_charms(&self, package: &Package, allowed: &str) -> usize {
        let mut seen = HashSet::new();
        self.charms
            .iter()
            .filter(|id| seen.insert(id.as_str()))
            .filter_map(|id| content::charm(package, id)?.i64("Rarity"))
            .filter(|rarity| {
                allowed
                    .split('^')
                    .any(|value| value.parse::<i64>().ok() == Some(*rarity))
            })
            .count()
    }
}

fn stat_count(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse::<i64>().ok())
        .filter(|count| *count >= 0)
}

fn battle_progress(
    meta: &MissionDef,
    package: &Package,
    battle: &Battle<'_>,
) -> Option<(i64, i64)> {
    match (meta.template.as_str(), meta.param.as_slice()) {
        ("CompleteAnyStage", [branch, stage, grade]) if branch == "0" => {
            Some((1, i64::from(battle.completed(stage, grade)?)))
        }
        ("CompleteStageAct", [branch, stages, target, grade]) if branch == "1" => Some((
            target.parse().ok()?,
            i64::from(battle.completed(stages, grade)?),
        )),
        ("CompleteStageCondition", [branch, grade, stage, id, key, threshold])
            if branch == "8" || branch == "9" =>
        {
            let threshold = threshold.parse::<i64>().ok()?;
            let reached = battle.completed(stage, grade)?
                && battle.extra_count(&[id, key]).is_some_and(|count| {
                    if branch == "8" {
                        count >= threshold
                    } else {
                        count <= threshold
                    }
                });
            Some((1, i64::from(reached)))
        }
        ("CompleteStageCondition", [branch, grade, stage, key, threshold]) if branch == "11" => {
            let threshold = threshold.parse::<i64>().ok()?;
            let reached = battle.completed(stage, grade)?
                && battle
                    .extra_count(&[key])
                    .is_some_and(|count| count <= threshold);
            Some((1, i64::from(reached)))
        }
        ("StageWithCondition", [branch, stages, enemy, target]) if branch == "0" => {
            let killed = if battle.complete_state >= 2 && battle.matches_stage(stages) {
                battle.enemy_kills(enemy)
            } else {
                0
            };
            Some((target.parse().ok()?, killed))
        }
        ("CompleteStageWithCharm", [branch, grade, stage, allowed, minimum]) if branch == "0" => {
            let reached = battle.completed(stage, grade)?
                && battle.matching_charms(package, allowed) >= minimum.parse::<usize>().ok()?;
            Some((1, i64::from(reached)))
        }
        ("StageWithEnemyKill", [branch, stages, minimum, grade]) if branch == "6" => {
            let reached =
                battle.completed(stages, grade)? && battle.kills >= minimum.parse::<i64>().ok()?;
            Some((1, i64::from(reached)))
        }
        _ => None,
    }
}

fn add_points(state: &mut PlayerState, activity_id: &str, count: i64) -> Result<(), RuleError> {
    let path = ["activity", content::TYPE, activity_id, "milestone", "point"];
    let current = state.get_i64(&path).unwrap_or(0).max(0);
    state.set_i64(&path, current.saturating_add(count))?;
    Ok(())
}

pub(crate) fn grant_activity_item(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let activity_id = match reward.id.as_str() {
        ORIGINAL_POINTS => content::ORIGINAL,
        RERUN_POINTS => content::RERUN,
        _ => return Ok(false),
    };
    add_points(state, activity_id, reward.count)?;
    Ok(true)
}

/// 调查手册达标即自动领取。纪念奖牌是荣誉陈列区点数，不能按背包物品发放。
pub(crate) fn record_battle(
    state: &mut PlayerState,
    package: &Package,
    battle: &Battle<'_>,
) -> Result<(), RuleError> {
    let point_id = match battle.activity_id {
        content::ORIGINAL => ORIGINAL_POINTS,
        content::RERUN => RERUN_POINTS,
        _ => return Ok(()),
    };
    let Some((group, missions)) = activity_missions(package, battle.activity_id) else {
        return Ok(());
    };
    let mut gained = 0i64;
    for meta in &missions {
        let Some((target, delta)) =
            battle_progress(meta, package, battle).filter(|(target, _)| *target > 0)
        else {
            continue;
        };
        let points = meta
            .rewards
            .iter()
            .filter(|reward| reward.id == point_id && reward.item_type == "ACTIVITY_ITEM")
            .map(|reward| reward.count)
            .fold(0, i64::saturating_add);
        if points > 0 && advance_auto_activity_mission(state, package, &group, meta, target, delta)?
        {
            gained = gained.saturating_add(points);
        }
    }
    if gained > 0 {
        add_points(state, battle.activity_id, gained)?;
    }
    complete_rewardless_activity_group(state, battle.activity_id, &group)
}
