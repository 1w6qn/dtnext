use std::collections::HashSet;
use dtnext_rules_core::prelude::*;
use super::activity_medals::battle::{
    BATTLE_MEDAL_TEMPLATES, CUMULATIVE_BATTLE_TEMPLATES, SingleAward, battle_event, cumulative_battle_delta,
};
use super::{
    MedalDef, bump_counter, counter_key, counter_value, ensure_medal_entry, entry_done,
    freeze_baselines, load_stages, mark_pending_finished, medal_defs, saved_progress, saved_target,
    settle_collection_medals,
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
        ensure_medal_entry(state, &def.id)?;
        if matches!(award, SingleAward::Progress) {
            state.set_value(
                &["medal", "medals", def.id.as_str(), "val"],
                json!([[1, 1]]),
            )?;
        }
        state.set_i64(&["medal", "medals", def.id.as_str(), "fts"], now)?;
        out.achieved.push(def.id.clone());
    }
    // 活动关卡章仅在活动窗口内由通关事件推进。dungeon.stages 包含常驻后的通关，无法据此回补。
    let stage_medals: Vec<&MedalDef> = defs
        .iter()
        .filter(|def| stats.complete_state >= 2 && def.template == "PassStageSome")
        .collect();
    if !stage_medals.is_empty() {
        // 仅命中活动关卡章时才加载关卡快照，避免每场扫描全表。
        let mut stages = None;
        for def in stage_medals {
            if entry_done(state, &def.id) {
                continue;
            }
            let rule = some_or!(event.stage_rule(def, stats), continue);
            let target = rule.target;
            let stages = stages.get_or_insert_with(|| load_stages(state));
            let progress = rule.wanted
                .iter()
                .filter(|id| stages.get(id.as_str()).copied().unwrap_or(0) >= rule.need)
                .count() as i64;
            if progress <= saved_progress(state, &def.id) {
                continue;
            }
            let exists = state.get(&["medal", "medals", def.id.as_str()]).is_some();
            if !exists && progress < target && !rule.partial {
                continue;
            }
            ensure_medal_entry(state, &def.id)?;
            state.set_value(
                &["medal", "medals", def.id.as_str(), "val"],
                json!([[progress, target]]),
            )?;
            out.vals.push((def.id.clone(), progress, target));
            if progress >= target {
                state.set_i64(&["medal", "medals", def.id.as_str(), "fts"], now)?;
                out.achieved.push(def.id.clone());
            }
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
            let target = rule.target;
            let base = baselines.get(key.as_str()).copied().unwrap_or(0);
            let progress = base
                .saturating_add(counter_value(state, &key))
                .max(saved_progress(state, &def.id));
            let exists = state.contains(&["medal", "medals", &def.id]);
            if progress < target && !exists && !rule.partial {
                continue;
            }
            ensure_medal_entry(state, &def.id)?;
            if progress > saved_progress(state, &def.id) || rule.correct_target {
                state.set_value(
                    &["medal", "medals", def.id.as_str(), "val"],
                    json!([[progress, target]]),
                )?;
                out.vals.push((def.id.clone(), progress, target));
            }
            if progress >= target {
                state.set_i64(&["medal", "medals", def.id.as_str(), "fts"], now)?;
                out.achieved.push(def.id.clone());
            }
        }
    }
    // 集齐章与最后一枚前置章在同一事件内达成。
    let collections = settle_collection_medals(state, pkg, now, &out.achieved)?;
    out.achieved.extend(collections);
    mark_pending_finished(state, &out.achieved)?;
    Ok(out)
}
