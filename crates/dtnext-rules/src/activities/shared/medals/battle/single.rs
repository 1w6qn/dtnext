use super::*;
use crate::activities::missions::activity_battle_event_count;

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
        let done = if def.id.starts_with("medal_activity_19side_") {
            act19side_battle_medal_done(def, stats)
        } else {
            battle_template_done(def, stats)
        };
        if !done {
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
            battle_info_stat(stats.extra_info, key) >= param_num(param, 4, 1).max(1)
        }
        "ActVecBreakV2PassStageWithEnemyKilled" => {
            if stats.complete_state < 2 {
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
            enemy_stat_row(stats.enemy_stats, enemy, counter) >= param_num(param, 3, 1).max(1)
        }
        "ActVecBreakV2PassStageWithSkillUsed" => {
            if stats.complete_state < 2 {
                return false;
            }
            if !stage_in_spec(
                param.first().map(String::as_str).unwrap_or(""),
                stats.stage_id,
            ) {
                return false;
            }
            let key = param.get(1).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 2, 1).max(1)
        }
        _ => false,
    }
}

fn battle_template_done(def: &MedalDef, stats: &BattleMedalStats<'_>) -> bool {
    let template = def.template.as_str();
    let param = &def.params;
    // 缺少统计不能证明零次，否则不完整战报也会触发零部署条件和镀层。显式空集合才表示已上报且无事件。
    let volcano_bottle = stats.stage_id == "act27side_mo01"
        && template == "PassStageWithSimpleCountMore"
        && param.get(2).is_some_and(|enemy| enemy == "trap_123_stmbot")
        && param.get(3).is_some_and(|counter| counter == "be_killed");
    let firework_show = def.id == act38side::FIREWORK_SHOW;
    let needs_enemy_stats = !volcano_bottle && !firework_show && matches!(
        template,
        "PassStageKilled"
            | "PassStageKilledLess"
            | "PassStageWithSimpleCountMore"
            | "PassStageWithSimpleCountLess"
            | "PassStageWithEnemyActiveLess"
            | "PassStageWithKillSurvive"
            | "ActVecBreakV2PassStageWithEnemyKilled"
    );
    if needs_enemy_stats {
        if !stats.enemy_stats.is_array() {
            return false;
        }
    } else if template != "PassStageWithBossRush" && !stats.extra_info.is_object() {
        return false;
    }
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
                && exact_battle_stat(stats.extra_info, "empgrd_instant_kill") <= param_num(param, 2, -1)
        }
        "PassStageWithoutBossShield" => {
            stats.enemy_stats.as_array().is_some_and(|rows| !rows.is_empty())
                && exact_battle_stat(stats.extra_info, "shield_broken") == 0
        }
        "PassStageKilled" | "PassStageKilledLess" => {
            let enemies = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            // ENCOUNTER 是出场、不是击败；同一敌人有多种统计行，混加会误授章。
            let value = enemy_stat_value(stats.enemy_stats, &enemies, "HP_ZERO");
            if template.ends_with("Less") {
                value <= param_num(param, 3, 0).max(0)
            } else {
                value >= param_num(param, 3, 1).max(1)
            }
        }
        "PassStageWithSimpleCountMore" | "PassStageWithSimpleCountLess" => {
            let enemies = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            let counter = param.get(3).map(|text| text.trim()).unwrap_or("");
            let value = if firework_show {
                let animal = param.get(2).map(String::as_str).unwrap_or("");
                // Act38SideBattleManager.LOG_CARNIVAL 上报 SIMPLE,<装药 id>,carnival。
                activity_battle_event_count(
                    stats.extra_info, stats.enemy_stats, animal, counter,
                )
            } else if volcano_bottle {
                activity_battle_event_count(
                    stats.extra_info, stats.enemy_stats, "trap_123_stmbot", "be_killed",
                )
            } else if counter == "fall_down" {
                fall_down_count(stats.enemy_stats, &enemies)
            } else {
                enemy_stat_value(stats.enemy_stats, &enemies, counter)
            };
            if template.ends_with("Less") {
                value <= param_num(param, 4, 0).max(0)
            } else {
                value >= param_num(param, 4, 1).max(1)
            }
        }
        "PassStageWithSimpleTokenCountMore" | "PassStageWithSimpleTokenCountLess" => {
            let names = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            let value = token_stat_value(stats.extra_info, &names);
            if template.ends_with("Less") {
                value <= param_num(param, 3, 0).max(0)
            } else {
                value >= param_num(param, 3, 1).max(1)
            }
        }
        "PassStageWithSimpleTokenCountMax" => {
            let names = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            token_stat_value(stats.extra_info, &names) >= param_num(param, 3, 1).max(1)
        }
        "PassStageWithBossRush" => {
            true
        }
        "PassStageWithTrapSurvived" => {
            let key = param.get(2).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 3, 1).max(1)
        }
        "PassStageWithTrapSurvivedLess" => {
            let key = param.get(2).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) <= param_num(param, 3, 0).max(0)
        }
        "PassStageWithCutTree" => {
            // param = [门槛, 关卡, 装置键, 方向(1=至少/0=至多), 阈值]。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            let value = battle_info_stat(stats.extra_info, key);
            let limit = param_num(param, 4, 0);
            if param.get(3).map(|text| text.trim()).unwrap_or("1") == "1" {
                value >= limit
            } else {
                value <= limit
            }
        }
        "PassStageWithActiveLess" => {
            let key = param.get(2).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) <= param_num(param, 3, 0).max(0)
        }
        "PassStageWithAtLeast" => {
            // 注意参数位与同族相反：param = [门槛, 关卡, 至少数, 装置/统计键]。
            let key = param.get(3).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 2, 1).max(1)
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
                battle_info_stat(stats.extra_info, key) >= need
            }
        }
        "PassStageWithDetailDiffCountMore" => {
            let key = param.get(3).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 4, 1).max(1)
        }
        "PassStageWithLessDeploy" => {
            // 部署上限按严格小于判定。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) < param_num(param, 3, 0)
        }
        "PassStageWithEnemyActiveLess" => {
            let enemy = param.get(2).map(String::as_str).unwrap_or("");
            let counter = param.get(3).map(String::as_str).unwrap_or("");
            enemy_stat_row(stats.enemy_stats, enemy, counter) <= param_num(param, 4, 0).max(0)
        }
        "PassStageWithKillSurvive" => {
            // KillSurvive 只要求该敌人出现，忽略计数类型。
            enemy_stat_hit(
                stats.enemy_stats,
                param.get(2).map(String::as_str).unwrap_or(""),
            )
        }
        "SimpleTokenCountMoreInManyStages" => {
            // 统计名可能只是复合键的一部分，例如 audio_type_changed。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 3, 1).max(1)
        }
        _ => false,
    }
}

fn act19side_battle_medal_done(def: &MedalDef, stats: &BattleMedalStats<'_>) -> bool {
    let param = &def.params;
    if stats.complete_state < param_num(param, 0, 3)
        || !param.get(1).is_some_and(|stage| stage == stats.stage_id)
    {
        return false;
    }
    let event_count = |unit: &str, event: &str| {
        activity_battle_event_count(stats.extra_info, stats.enemy_stats, unit, event)
    };
    match def.template.as_str() {
        "PassStageKilled" => {
            let Some(ids) = param.get(2).and_then(|units| units.split_once(';')) else {
                return false;
            };
            let count = crate::act19side::hidden::armor_defeated(
                stats.enemy_stats,
                stats.extra_info,
                stats.char_stats,
                ids,
            );
            count >= param_num(param, 3, 1).max(1)
        }
        "PassStageKilledLess" => {
            param.get(2).is_some_and(|unit| {
                crate::act19side::hidden::enemy_encountered(stats.enemy_stats, unit)
                    && event_count(unit, "killed") <= param_num(param, 3, 0).max(0)
            })
        }
        "PassStageWithSimpleCountMore" => {
            let Some((unit, event)) = param.get(2).zip(param.get(3)) else {
                return false;
            };
            event_count(unit, event) >= param_num(param, 4, 1).max(1)
        }
        "PassStageWithSimpleTokenCountLess" => {
            let Some((events, token)) = stats.extra_info.as_object().zip(param.get(2)) else {
                return false;
            };
            let count = events
                .iter()
                .filter(|(key, _)| key.rsplit(',').next() == Some(token.as_str()))
                .map(|(_, value)| stat_number(Some(value)).max(0))
                .fold(0, i64::saturating_add);
            count <= param_num(param, 3, 0).max(0)
        }
        _ => false,
    }
}
