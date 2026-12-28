use dtnext_rules_core::stage::rank_passed;
use super::*;

pub(crate) struct CounterRule {
    pub target: i64,
    pub correct_target: bool,
    pub partial: bool,
}

impl MedalEvent {
    pub(crate) fn counter_rule(&self, def: &MedalDef, saved_target: Option<i64>) -> Option<CounterRule> {
        let defined_target = def.counter.as_ref()?.target;
        let balloons = def.id == act38side::BALLOONS;
        let ruin = act44side::is_medal(&def.id);
        let snow = act46side::is_medal(&def.id);
        let taichi = def.template == "ActivityHoldTaichi";
        let use_defined_target = def.id == "medal_activity_13d5_02" || balloons || ruin || taichi;
        let target = if use_defined_target {
            defined_target
        } else {
            saved_target.or(defined_target)
        };
        let target = target?;
        Some(CounterRule {
            target,
            correct_target: use_defined_target && saved_target != Some(target),
            partial: self.partial_counters || balloons || ruin || snow || taichi,
        })
    }
}

pub(crate) const CUMULATIVE_BATTLE_TEMPLATES: &[&str] = &[
    "TotalSimpleTokenCount",
    "PassStageKilledTotal",
    "PassStageWithActiveTotal",
    "ActivityKilledTotal",
    "ActivityBattleHeal",
    "ActivityHoldTaichi",
    "ActivityCutTree",
    "ActivityConfinementTotal",
    "Act25SideSimpleEventAtLeast",
    "ActVecBreakV2SimpleEventAtLeast",
];

// 按 MedalPerData.GetMethod，TotalSimpleTokenCount 的关卡列表用于排除，PassStageKilledTotal 的列表用于纳入。
pub(crate) fn cumulative_battle_delta(
    pkg: &Package,
    def: &MedalDef,
    stats: &BattleMedalStats<'_>,
    now: i64,
) -> Option<(String, i64)> {
    let template = def.template.as_str();
    if !CUMULATIVE_BATTLE_TEMPLATES.contains(&template)
        || (!rank_passed(stats.complete_state) && template != "TotalSimpleTokenCount")
    {
        return None;
    }
    let param = &def.params;
    let key = def.counter.as_ref()?.key.clone();
    match template {
        "TotalSimpleTokenCount" => {
            let activity = param.first().map(String::as_str).unwrap_or("");
            if !activity_cumulative_gate(pkg, activity, stats, now) {
                return None;
            }
            if param.get(3).is_some_and(|spec| stat_ids(spec).any(|id| id == stats.stage_id)) {
                return None;
            }
            let stat = param.get(1).map(String::as_str).unwrap_or("");
            if stat.is_empty() {
                return None;
            }
            let delta = battle_stats::extra_total(stats.extra_info, stat)?;
            (delta > 0).then_some((key, delta))
        }
        "PassStageKilledTotal" => {
            if stats.complete_state < param_num(param, 0, 2).max(2) {
                return None;
            }
            if !stage_in_spec(
                param.get(1).map(String::as_str).unwrap_or(""),
                stats.stage_id,
            ) {
                return None;
            }
            let delta = enemy_defeats(stats.enemy_stats, param.get(2)?)?;
            (delta > 0).then_some((key, delta))
        }
        "PassStageWithActiveTotal" => {
            if stats.complete_state < param_num(param, 0, 2) {
                return None;
            }
            if !stat_ids(param.get(1)?).any(|id| id == stats.stage_id) {
                return None;
            }
            let stat = param.get(2).map(String::as_str).unwrap_or("");
            let delta = battle_stats::extra_total(stats.extra_info, stat)?;
            (delta > 0).then_some((key, delta))
        }
        "ActivityKilledTotal" => {
            let activity = param.first().map(String::as_str).unwrap_or("");
            if !activity_cumulative_gate(pkg, activity, stats, now) {
                return None;
            }
            let delta = enemy_defeats(stats.enemy_stats, param.get(1)?)?;
            (delta > 0).then_some((key, delta))
        }
        "ActivityBattleHeal" => {
            let activity = param.first().map(String::as_str).unwrap_or("");
            if !activity_cumulative_gate(pkg, activity, stats, now) {
                return None;
            }
            (stats.total_heal > 0).then_some((key, stats.total_heal))
        }
        "ActivityHoldTaichi" => {
            if !activity_cumulative_gate(pkg, param.first()?, stats, now) {
                return None;
            }
            let delta = battle_stats::extra_total(stats.extra_info, "locate_on_tile_yinyang")?;
            (delta > 0).then_some((key, delta))
        }
        "Act25SideSimpleEventAtLeast" => {
            let activity = param.first().map(String::as_str)?;
            if !crate::act25side::content::stage_belongs(stats.stage_id)
                || activity::act25side::edition_at(pkg, now, false) != Some(activity)
            {
                return None;
            }
            let delta = battle_stats::extra_total(stats.extra_info, param.get(1)?)?;
            (delta > 0).then_some((key, delta))
        }
        "ActivityCutTree" | "ActivityConfinementTotal" => {
            let activity = param.first().map(String::as_str).unwrap_or("");
            if !activity_cumulative_gate(pkg, activity, stats, now) {
                return None;
            }
            let stat = param.get(1).map(String::as_str).unwrap_or("");
            let delta = battle_stats::extra_total(stats.extra_info, stat)?;
            (delta > 0).then_some((key, delta))
        }
        "ActVecBreakV2SimpleEventAtLeast" => {
            // param[1] 为 1 或 3，含义未确认，暂只核对活动和统计键。
            let activity = param.first().map(String::as_str).unwrap_or("");
            if !activity_cumulative_gate(pkg, activity, stats, now) {
                return None;
            }
            let stat = param.get(2).map(String::as_str).unwrap_or("");
            let delta = battle_stats::extra_total(stats.extra_info, stat)?;
            (delta > 0).then_some((key, delta))
        }
        _ => None,
    }
}
