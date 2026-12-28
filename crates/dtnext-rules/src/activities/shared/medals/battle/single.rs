use dtnext_rules_core::stage::rank_passed;
use dtnext_rules_core::some_or;
use super::*;

pub(crate) enum SingleAward {
    Flag,
    Progress,
}

impl MedalEvent {
    pub(crate) fn single_award(
        &self,
        pkg: &Package,
        def: &MedalDef,
        stats: &BattleMedalStats<'_>,
    ) -> Option<SingleAward> {
        if def.id == "medal_activity_12side_105" && !stats.extra_info.is_object() {
            return None;
        }
        if matches!(
            def.template.as_str(),
            "ActivityPassStageWithSimpleTokenCountMore" | "ActVecBreakV2LevelSimpleEventAtLeast"
        ) && !activity_cumulative_gate(
            pkg,
            def.params.first().map(String::as_str).unwrap_or(""),
            stats,
            self.single_time,
        ) {
            return None;
        }
        if !battle_template_done(def, stats) {
            return None;
        }
        Some(if battle_template_writes_val(&def.template) || def.id == "medal_activity_19side_08" {
            SingleAward::Progress
        } else {
            SingleAward::Flag
        })
    }
}

pub(crate) const BATTLE_MEDAL_TEMPLATES: &[&str] = &[
    "PassStageKilled",
    "PassStageKilledLess",
    "PassStageWithSimpleCountMore",
    "PassStageWithSimpleCountLess",
    "PassStageWithSimpleTokenCountMore",
    "PassStageWithSimpleTokenCountLess",
    "PassStageWithSimpleTokenCountMax",
    "PassStageWithBossRush",
    "PassStageWithTrapSurvived",
    "PassStageWithTrapSurvivedLess",
    "PassStageWithCutTree",
    "PassStageWithActiveLess",
    "PassStageWithAtLeast",
    "PassStageWithTechTree",
    "PassStageWithTower",
    "PassStageWithDetailDiffCountMore",
    "PassStageWithLessDeploy",
    "PassStageWithEnemyActiveLess",
    "PassStageWithKillSurvive",
    "PassStageWithDeadInLess",
    "PassStageWithoutBossShield",
    "PassStageWithReedResidue",
    "SimpleTokenCountMoreInManyStages",
    "ActivityPassStageWithSimpleTokenCountMore",
    "ActVecBreakV2LevelSimpleEventAtLeast",
    "ActVecBreakV2PassStageWithEnemyKilled",
    "ActVecBreakV2PassStageWithSkillUsed",
];

// 官服的单场达成章同时存在空 val 和 [[1,1]]，仅对已确认使用后者的模板补写目标。
fn battle_template_writes_val(template: &str) -> bool {
    matches!(
        template,
        "PassStageWithBossRush"
            | "PassStageWithTrapSurvived"
            | "PassStageWithTrapSurvivedLess"
            | "PassStageWithCutTree"
            | "PassStageWithActiveLess"
            | "PassStageWithAtLeast"
            | "PassStageWithTechTree"
            | "PassStageWithTower"
            | "PassStageWithEnemyActiveLess"
            | "PassStageWithKillSurvive"
            | "ActivityPassStageWithSimpleTokenCountMore"
            | "ActVecBreakV2LevelSimpleEventAtLeast"
            | "ActVecBreakV2PassStageWithEnemyKilled"
            | "ActVecBreakV2PassStageWithSkillUsed"
    )
}

// 前两种模板首参数为活动 ID，另两种为关卡 ID。所属活动和窗口由 record_battle_stats 校验。
fn activity_flag_done(template: &str, param: &[String], stats: &BattleMedalStats<'_>) -> bool {
    match template {
        "ActivityPassStageWithSimpleTokenCountMore" | "ActVecBreakV2LevelSimpleEventAtLeast" => {
            let gate = param_num(param, 1, 3).max(2);
            if stats.complete_state < gate {
                return false;
            }
            if !stage_in_spec(
                param.get(2).map(String::as_str).unwrap_or(""),
                stats.stage_id,
            ) {
                return false;
            }
            let key = param.get(3).map(String::as_str).unwrap_or("");
            battle_stats::extra_total(stats.extra_info, key).is_some_and(|count| count >= param_num(param, 4, 1).max(1))
        }
        "ActVecBreakV2PassStageWithEnemyKilled" => {
            if !rank_passed(stats.complete_state) {
                return false;
            }
            if !stage_in_spec(
                param.first().map(String::as_str).unwrap_or(""),
                stats.stage_id,
            ) {
                return false;
            }
            let enemy = param.get(1).map(String::as_str).unwrap_or("");
            let counter = param.get(2).map(String::as_str).unwrap_or("");
            battle_stats::enemy_total(stats.enemy_stats, counter, |id| id == enemy) >= param_num(param, 3, 1).max(1)
        }
        "ActVecBreakV2PassStageWithSkillUsed" => {
            if !rank_passed(stats.complete_state) {
                return false;
            }
            if !stage_in_spec(
                param.first().map(String::as_str).unwrap_or(""),
                stats.stage_id,
            ) {
                return false;
            }
            let key = param.get(1).map(String::as_str).unwrap_or("");
            battle_stats::extra_total(stats.extra_info, key).is_some_and(|count| count >= param_num(param, 2, 1).max(1))
        }
        _ => false,
    }
}

fn battle_template_done(def: &MedalDef, stats: &BattleMedalStats<'_>) -> bool {
    let template = def.template.as_str();
    let param = &def.params;
    // 活动模板的首参数可能是活动或关卡 ID，需要单独解析。
    if matches!(
        template,
        "ActivityPassStageWithSimpleTokenCountMore"
            | "ActVecBreakV2LevelSimpleEventAtLeast"
            | "ActVecBreakV2PassStageWithEnemyKilled"
            | "ActVecBreakV2PassStageWithSkillUsed"
    ) {
        return activity_flag_done(template, param, stats);
    }
    let gate = param_num(param, 0, 2);
    if stats.complete_state < gate.max(2) {
        return false;
    }
    let stage = param.get(1).map(String::as_str).unwrap_or("");
    if !stage_in_spec(stage, stats.stage_id) {
        return false;
    }
    let subject = || param.get(2).map(String::as_str).filter(|s| !s.is_empty());
    let event = || param.get(3).map(String::as_str).filter(|s| !s.is_empty());
    let extra = || battle_stats::extra_total(stats.extra_info, subject()?);
    // 缺项不能证明零次。只有相应的战报集合已上报时才能核对上限。
    let meets = |count: Option<i64>, index| {
        count.is_some_and(|count| {
            if template.ends_with("Less") {
                count <= param_num(param, index, 0).max(0)
            } else {
                count >= param_num(param, index, 1).max(1)
            }
        })
    };
    match template {
        "PassStageWithReedResidue" => {
            let expected = match stats.stage_id {
                "act22side_06" => 29i64,
                "act22side_ex08" => 33,
                _ => return false,
            };
            // LogExtraBattleInfoForTile 按终场模式计数。ReedTile 的燃烧模式为 1。
            let extinguished = stat_number(stats.extra_info.get("SIMPLE,tile_reed_mode,0"));
            let burning = stat_number(stats.extra_info.get("SIMPLE,tile_reed_mode,1"));
            let cooldown = stat_number(stats.extra_info.get("SIMPLE,tile_reed_mode,2"));
            let safe = extinguished.saturating_add(cooldown);
            [extinguished, burning, cooldown].iter().all(|n| (0..=expected).contains(n))
                && safe.saturating_add(burning) == expected
                && safe >= param_num(param, 2, expected)
        }
        "PassStageWithDeadInLess" => {
            stats.enemy_stats.as_array().is_some_and(|rows| !rows.is_empty())
                && battle_stats::extra_total(stats.extra_info, "empgrd_instant_kill")
                    .is_some_and(|count| count <= param_num(param, 2, -1))
        }
        "PassStageWithoutBossShield" => {
            stats.enemy_stats.as_array().is_some_and(|rows| !rows.is_empty())
                && battle_stats::extra_total(stats.extra_info, "shield_broken") == Some(0)
        }
        "PassStageKilled" if def.id == "medal_activity_19side_02" => {
            let ids = some_or!(subject().and_then(|s| s.split_once(';')), return false);
            let count = crate::act19side::hidden::armor_defeated(
                stats.enemy_stats, stats.extra_info, stats.char_stats, ids,
            );
            meets(Some(count), 3)
        }
        "PassStageKilledLess" if def.id == "medal_activity_19side_08" => {
            let id = some_or!(subject(), return false);
            crate::act19side::hidden::enemy_encountered(stats.enemy_stats, id)
                && meets(battle_stats::event_count(stats.extra_info, stats.enemy_stats, id, "killed"), 3)
        }
        "PassStageKilled" | "PassStageKilledLess" => {
            meets(subject().and_then(|ids| enemy_defeats(stats.enemy_stats, ids)), 3)
        }
        "PassStageWithSimpleCountMore" | "PassStageWithSimpleCountLess" => {
            let (ids, name) = some_or!(subject().zip(event()), return false);
            let count = stat_ids(ids).try_fold(0i64, |sum, unit| {
                let n = battle_stats::event_count(stats.extra_info, stats.enemy_stats, unit, name)?;
                Some(sum.saturating_add(n))
            });
            meets(count, 4)
        }
        "PassStageWithSimpleTokenCountMore" | "PassStageWithSimpleTokenCountLess"
        | "PassStageWithTrapSurvived" | "PassStageWithTrapSurvivedLess"
        | "PassStageWithActiveLess" | "SimpleTokenCountMoreInManyStages" => meets(extra(), 3),
        "PassStageWithSimpleTokenCountMax" => {
            let token = some_or!(subject(), return false);
            let peak = stats.extra_info.object_entries()
                .filter(|(key, _)| key.rsplit(',').next() == Some(token))
                .filter_map(|(_, value)| battle_stats::nonnegative_stat(value))
                .max();
            meets(peak, 3)
        }
        "PassStageWithBossRush" => true,
        "PassStageWithCutTree" => {
            // param = [门槛, 关卡, 装置键, 方向(1=至少/0=至多), 阈值]。
            let value = some_or!(extra(), return false);
            let limit = param_num(param, 4, 0);
            if param.get(3).map(|text| text.trim()).unwrap_or("1") == "1" {
                value >= limit
            } else {
                value <= limit
            }
        }
        "PassStageWithAtLeast" => {
            meets(event().and_then(|key| battle_stats::extra_total(stats.extra_info, key)), 2)
        }
        "PassStageWithTechTree" => {
            let keys = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            stats.deepsea_tech.is_some_and(|tech| {
                let equipped = keys.iter().filter(|key| tech.contains(key)).count() as i64;
                equipped <= param_num(param, 3, -1)
            })
        }
        "PassStageWithTower" => {
            let key = param.get(2).map(String::as_str).unwrap_or("");
            let need = param_num(param, 3, 1).max(1);
            if crate::act11d0::stage_belongs(stats.stage_id) {
                crate::act11d0::tower_captures(stats.extra_info, key).is_some_and(|towers| {
                    towers.values().filter(|capture| capture.held_by_ally()).count() as i64 >= need
                })
            } else {
                extra().is_some_and(|count| count >= need)
            }
        }
        "PassStageWithDetailDiffCountMore" => {
            let (unit, action) = some_or!(subject().zip(event()), return false);
            let count = battle_stats::distinct_count(
                stats.extra_info, action, battle_stats::Distinct::Instance(unit),
            );
            meets(count, 4)
        }
        "PassStageWithLessDeploy" => extra().is_some_and(|count| count < param_num(param, 3, 0)),
        "PassStageWithEnemyActiveLess" => {
            let (enemy, device) = some_or!(subject().zip(event()), return false);
            let map = some_or!(stats.extra_info.as_object(), return false);
            let count = map.iter()
                .filter(|(key, _)| key.split(',').any(|s| s == enemy) && key.split(',').any(|s| s == device))
                .try_fold(0i64, |sum, (_, value)| Some(sum.saturating_add(battle_stats::nonnegative_stat(value)?)));
            meets(count, 4)
        }
        "PassStageWithKillSurvive" => {
            let (survivor, target) = some_or!(subject().zip(event()), return false);
            let rows = stats.enemy_stats;
            // 汇总战报没有先后顺序。只认目标被击败且妄境已出场、没有有效击败或离场记录。
            enemy_defeats(rows, target).is_some_and(|n| n > 0)
                && battle_stats::enemy_total(rows, "ENCOUNTER", |id| id == survivor) > 0
                && battle_stats::required_total(rows, |key| {
                    key["enemyId"] == survivor && (battle_stats::enemy_killed(key)
                        || matches!(battle_stats::enemy_counter(key), Some("REACH_EXIT" | "DEADLIKE_REACH_EXIT")))
                }) == Some(0)
        }
        _ => false,
    }
}
