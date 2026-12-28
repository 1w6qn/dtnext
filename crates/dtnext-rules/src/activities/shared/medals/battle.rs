use dtnext_rules_core::battle_stats;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity;
use dtnext_rules_core::medal::{
    ACTIVITY_BASIC_INFO, ACTIVITY_TABLE, MedalDef, act38side, act44side, act46side,
    param_num, stage_activity, stage_activity_id, stat_number,
};

use crate::activities::shared::battle::MedalEvent;
use crate::BattleMedalStats;
use dtnext_rules_core::activity::window::in_activity_window;
use super::{split_stat_list, stat_ids};

mod cumulative;
mod single;

pub(crate) use cumulative::{CUMULATIVE_BATTLE_TEMPLATES, cumulative_battle_delta};
pub(crate) use single::{BATTLE_MEDAL_TEMPLATES, SingleAward};

pub(crate) fn battle_event(
    stats: &BattleMedalStats<'_>,
    pkg: &Package,
    started_at: i64,
    now: i64,
) -> Option<MedalEvent> {
    let mut event = MedalEvent::resolve(
        pkg,
        stats.stage_id,
        stage_activity_id(stats.stage_id),
        stats.complete_state,
        started_at,
        now,
    )?;
    // 没有归属的关卡仍能满足通用单场条件，活动关卡进度则须有明确的开放窗口。
    event.open = event.open.or_else(|| {
        stage_activity(pkg, stats.stage_id).map(|activity| medal_activity_open(pkg, activity, event.time))
    });
    (event.open != Some(false)).then_some(event)
}

pub(crate) struct StageRule {
    pub wanted: Vec<String>,
    pub need: i64,
    pub target: i64,
    pub partial: bool,
}

impl MedalEvent {
    pub(crate) fn stage_rule(&self, def: &MedalDef, stats: &BattleMedalStats<'_>) -> Option<StageRule> {
        let need = param_num(&def.params, 0, 1);
        if stats.complete_state < need || self.open != Some(true) {
            return None;
        }
        let wanted = split_stat_list(def.params.get(1).map(String::as_str).unwrap_or(""));
        if !wanted.is_empty() && !wanted.iter().any(|id| id == stats.stage_id) {
            return None;
        }
        let target = match param_num(&def.params, 2, 0) {
            value if value > 0 => value,
            _ => wanted.len() as i64,
        };
        let partial = self.partial_stages || act38side::is_medal(&def.id)
            || act44side::is_medal(&def.id) || act46side::is_medal(&def.id);
        (target > 0).then_some(StageRule { wanted, need, target, partial })
    }
}

/// 原活动和复刻共享同一勋章套组，但不能把同名统计的其它活动误当成本活动。
fn same_medal_activity(left: dtnext_data::Record<'_>, right: dtnext_data::Record<'_>) -> bool {
    if left.str("Id").is_some_and(|id| right.str("Id") == Some(id)) {
        return true;
    }
    left.nonempty_str("MedalGroupId")
        .is_some_and(|group| right.str("MedalGroupId") == Some(group))
}

/// 勋章在原活动或共享套组的复刻开放时推进；常驻关卡重打不构成新的活动窗口。
fn medal_activity_open(pkg: &Package, activity: dtnext_data::Record<'_>, now: i64) -> bool {
    let window = |record| in_activity_window(record, now);
    if window(activity) {
        return true;
    }
    if activity.nonempty_str("MedalGroupId")
        .is_none()
    {
        return false;
    }
    pkg.keys(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO)
        .unwrap_or_default()
        .iter()
        .filter_map(|id| pkg.activity_info(id))
        .any(|other| same_medal_activity(activity, other) && window(other))
}

fn stage_belongs_to_activity(pkg: &Package, stage_id: &str, activity_id: &str) -> bool {
    let activity = some_or!(pkg.activity_info(activity_id), return false);
    if let Some(owner) = stage_activity(pkg, stage_id) {
        return same_medal_activity(owner, activity);
    }
    false
}

/// 活动累计默认要求通关。逐影集趣提交的败局也计入吹散云团奖章。
fn activity_cumulative_gate(
    pkg: &Package,
    activity: &str,
    stats: &BattleMedalStats<'_>,
    now: i64,
) -> bool {
    let count_defeat = stats.complete_state == 1 && crate::act_dp::is_activity(pkg, activity);
    if activity.is_empty() || (!rank_passed(stats.complete_state) && !count_defeat) {
        return false;
    }
    if matches!(activity, activity::act44side::ORIGINAL | activity::act44side::RERUN) {
        return crate::act44side::stage_belongs(stats.stage_id)
            && activity::act44side::active_id(pkg, now, false) == Some(activity);
    }
    if matches!(activity, activity::act46side::ORIGINAL | activity::act46side::RERUN) {
        return activity::act46side::stage_belongs(stats.stage_id)
            && activity::act46side::edition_at(pkg, now, false) == Some(activity);
    }
    if crate::act9d0::is_activity(pkg, activity) && !crate::act9d0::custom_edition(activity) {
        return crate::act9d0::edition_for_stage(pkg, stats.stage_id, now) == Some(activity);
    }
    if !stage_belongs_to_activity(pkg, stats.stage_id, activity) {
        return false;
    }
    pkg.activity_info(activity)
        .is_some_and(|record| medal_activity_open(pkg, record, now))
}

fn stage_in_spec(spec: &str, stage_id: &str) -> bool {
    let mut ids = stat_ids(spec).peekable();
    ids.peek().is_none() || ids.any(|id| id == stage_id)
}

fn enemy_defeats(stats: &Value, ids: &str) -> Option<i64> {
    battle_stats::required_total(stats, |key| {
        battle_stats::enemy_killed(key)
            && key["enemyId"].as_str().is_some_and(|id| stat_ids(ids).any(|want| want == id))
    })
}
