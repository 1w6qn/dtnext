use std::collections::HashSet;
use dtnext_rules_core::prelude::*;
use super::super::activity_medals::battle::{
    BATTLE_MEDAL_TEMPLATES, CUMULATIVE_BATTLE_TEMPLATES, battle_event, cumulative_battle_delta,
};
use super::super::{
    MedalDef, MedalGoal, bump_counter, entry_done,
    finish_event_medals, freeze_baselines, load_stages, medal_defs, saved_progress, saved_target, write_medal_progress,
};

pub struct BattleMedalStats<'a> {
    pub runs: i64,
    pub stage_id: &'a str,
    pub complete_state: i64,
    pub is_practice: bool,
    /// stats.enemyStats：行形如 {"Key":{"enemyId":..,"counterType":..},"Value":N}。
    pub enemy_stats: &'a Value,
    /// stats.charStats：尚未激活的动力装甲由单位死亡计数记录。
    pub char_stats: &'a Value,
    pub extra_info: &'a Value,
    pub total_heal: i64,
    pub deepsea_tech: Option<&'a [String]>,
}

impl<'a> BattleMedalStats<'a> {
    pub(crate) fn from_stats(stage_id: &'a str, complete_state: i64, stats: &'a Value) -> Self {
        Self {
            runs: 1,
            stage_id,
            complete_state,
            is_practice: false,
            enemy_stats: &stats["enemyStats"],
            char_stats: &stats["charStats"],
            extra_info: &stats["extraBattleInfo"],
            total_heal: dtnext_rules_core::medal::stat_number(stats.get("totalHeal")).max(0),
            deepsea_tech: None,
        }
    }
}

#[derive(Debug, Default)]
pub struct BattleMedalOutcome {
    pub achieved: Vec<String>,
    pub counters: Vec<(String, i64)>,
    pub vals: Vec<(String, i64, i64)>,
}

impl BattleMedalOutcome {
    fn record_progress(
        &mut self,
        state: &mut PlayerState,
        now: i64,
        def: &MedalDef,
        progress: i64,
        target: i64,
        update_value: bool,
    ) -> RuleResult {
        let id = &def.id;
        let value = update_value.then_some((progress, target));
        write_medal_progress(state, now, id, value, progress >= target, &mut self.achieved)?;
        if update_value {
            self.vals.push((id.clone(), progress, target));
        }
        Ok(())
    }
}

pub fn record_battle_stats(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    started_at: i64,
    stats: &BattleMedalStats<'_>,
) -> RuleResult<BattleMedalOutcome> {
    let mut out = BattleMedalOutcome::default();
    let event = some_or!(battle_event(stats, pkg, started_at, now), return Ok(out));
    let defs = medal_defs(pkg, event.time);
    let passed = !stats.is_practice && rank_passed(stats.complete_state);
    for def in defs.iter() {
        if !passed
            || !BATTLE_MEDAL_TEMPLATES.contains(&def.template.as_str())
            || !def.available_at(event.single_time)
        {
            continue;
        }
        if entry_done(state, &def.id) {
            continue;
        }
        let award = some_or!(event.single_award(pkg, def, stats), continue);
        let value = match award {
            MedalGoal::Flag => None,
            MedalGoal::Count(1) => Some((1, 1)),
            MedalGoal::Count(_) => continue,
        };
        write_medal_progress(state, now, &def.id, value, true, &mut out.achieved)?;
    }
    // 活动关卡章仅在活动窗口内由通关事件推进。dungeon.stages 包含常驻后的通关，无法据此回补。
    let mut stages = None;
    for def in defs.iter().filter(|def| {
        passed && def.template == "PassStageSome" && def.available_at(event.time)
    }) {
        if entry_done(state, &def.id) {
            continue;
        }
        let rule = some_or!(event.stage_rule(def, stats), continue);
        let stages = stages.get_or_insert_with(|| load_stages(state));
        let progress = rule.ids.iter()
            .filter(|id| stages.get(id.as_str()).copied().unwrap_or(0) >= rule.need)
            .count() as i64;
        if progress > saved_progress(state, &def.id) {
            out.record_progress(state, now, def, progress, rule.target, true)?;
        }
    }
    let mut seen: HashSet<String> = HashSet::new();
    for def in defs.iter().filter(|def| def.available_at(event.time)) {
        let (key, delta) = some_or!(cumulative_battle_delta(pkg, def, stats, event.time), continue);
        if seen.insert(key.clone()) {
            out.counters.push((key, delta.saturating_mul(stats.runs)));
        }
    }
    if !out.counters.is_empty() {
        let consumption = super::super::activity_consumption::Targets::for_package(pkg);
        let baselines = freeze_baselines(state, &defs, &consumption)?;
        for (key, delta) in &out.counters {
            bump_counter(state, key, *delta)?;
        }
        for def in defs.iter() {
            if !CUMULATIVE_BATTLE_TEMPLATES.contains(&def.template.as_str())
                || !def.available_at(event.time)
                || entry_done(state, &def.id)
            {
                continue;
            }
            let counter = some_or!(def.counter.as_ref(), continue);
            if !seen.contains(&counter.key) {
                continue;
            }
            let target = some_or!(counter.target, continue);
            let saved = saved_progress(state, &def.id);
            let progress = def.reported_progress(counter.total(&baselines, state).max(saved), target);
            let changed = progress != saved || saved_target(state, &def.id) != Some(target);
            out.record_progress(state, now, def, progress, target, changed)?;
        }
    }
    finish_event_medals(state, &medal_defs(pkg, now), now, &mut out.achieved)?;
    Ok(out)
}
