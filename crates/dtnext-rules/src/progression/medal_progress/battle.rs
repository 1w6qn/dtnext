use std::collections::HashSet;
use dtnext_rules_core::prelude::*;
use super::activity_medals::battle::{
    BATTLE_MEDAL_TEMPLATES, CUMULATIVE_BATTLE_TEMPLATES, SingleAward, battle_event, cumulative_battle_delta,
};
use super::{
    MedalDef, bump_counter, counter_key, counter_value, entry_done,
    finish_event_medals, freeze_baselines, load_stages, medal_defs, saved_progress, saved_target, write_event_progress,
};

pub struct BattleMedalStats<'a> {
    pub stage_id: &'a str,
    pub complete_state: i64,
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
            stage_id,
            complete_state,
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
        partial: bool,
        update_value: bool,
    ) -> RuleResult {
        let id = &def.id;
        if progress < target && !partial && !state.contains(&["medal", "medals", id]) {
            return Ok(());
        }
        let value = update_value.then_some((progress, target));
        write_event_progress(state, now, id, value, progress >= target, &mut self.achieved)?;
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
    for def in defs.iter() {
        if stats.complete_state < 2 || !BATTLE_MEDAL_TEMPLATES.contains(&def.template.as_str()) {
            continue;
        }
        if entry_done(state, &def.id) {
            continue;
        }
        let award = some_or!(event.single_award(pkg, def, stats), continue);
        let value = matches!(award, SingleAward::Progress).then_some((1, 1));
        write_event_progress(state, now, &def.id, value, true, &mut out.achieved)?;
    }
    // 活动关卡章仅在活动窗口内由通关事件推进。dungeon.stages 包含常驻后的通关，无法据此回补。
    let mut stages = None;
    for def in defs.iter().filter(|def| stats.complete_state >= 2 && def.template == "PassStageSome") {
        if entry_done(state, &def.id) {
            continue;
        }
        let rule = some_or!(event.stage_rule(def, stats), continue);
        let stages = stages.get_or_insert_with(|| load_stages(state));
        let progress = rule.wanted.iter()
            .filter(|id| stages.get(id.as_str()).copied().unwrap_or(0) >= rule.need)
            .count() as i64;
        if progress > saved_progress(state, &def.id) {
            out.record_progress(state, now, def, progress, rule.target, rule.partial, true)?;
        }
    }
    let consumption = super::activity_consumption::Targets::for_package(pkg);
    let baselines = freeze_baselines(state, &defs, &consumption)?;
    let mut seen: HashSet<String> = HashSet::new();
    for def in defs.iter() {
        let (key, delta) = some_or!(cumulative_battle_delta(pkg, def, stats, event.time), continue);
        if seen.insert(key.clone()) {
            bump_counter(state, &key, delta);
            out.counters.push((key, delta));
        }
    }
    if !out.counters.is_empty() {
        for def in defs.iter() {
            if !CUMULATIVE_BATTLE_TEMPLATES.contains(&def.template.as_str())
                || entry_done(state, &def.id)
            {
                continue;
            }
            let key = some_or!(counter_key(&def.template, &def.params), continue);
            if !seen.contains(&key) {
                continue;
            }
            let rule = some_or!(event.counter_rule(def, saved_target(state, &def.id)), continue);
            let base = baselines.get(key.as_str()).copied().unwrap_or(0);
            let saved = saved_progress(state, &def.id);
            let progress = base.saturating_add(counter_value(state, &key)).max(saved);
            out.record_progress(
                state, now, def, progress, rule.target, rule.partial, progress > saved || rule.correct_target,
            )?;
        }
    }
    finish_event_medals(state, &medal_defs(pkg, now), now, &mut out.achieved)?;
    Ok(out)
}
