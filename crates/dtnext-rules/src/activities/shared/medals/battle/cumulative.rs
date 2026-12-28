use dtnext_rules_core::stage::{FAIL_STATE, PASS_STATE};
use super::*;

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
    if !CUMULATIVE_BATTLE_TEMPLATES.contains(&template) {
        return None;
    }
    let param = &def.params;
    // “祭司学徒的感谢”包括演习和败局。矢量突破按各期模板指定的战果门槛累计。
    let minimum = match template {
        "ActivityBattleHeal" => FAIL_STATE,
        _ if stats.is_practice => return None,
        "TotalSimpleTokenCount" if crate::act_dp::is_activity(pkg, param.first()?) => FAIL_STATE,
        "ActVecBreakV2SimpleEventAtLeast" => param.get(1)?.parse().ok()?,
        "PassStageKilledTotal" | "PassStageWithActiveTotal" => param_num(param, 0, PASS_STATE).max(PASS_STATE),
        _ => PASS_STATE,
    };
    if stats.complete_state < minimum {
        return None;
    }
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
            if !stage_in_spec(
                param.get(1).map(String::as_str).unwrap_or(""),
                stats.stage_id,
            ) {
                return None;
            }
            let delta = unit_defeats(stats, param.get(2)?)?;
            (delta > 0).then_some((key, delta))
        }
        "PassStageWithActiveTotal" => {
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
            let delta = unit_defeats(stats, param.get(1)?)?;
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
