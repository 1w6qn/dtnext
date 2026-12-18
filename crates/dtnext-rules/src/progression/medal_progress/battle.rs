//! 战报勋章的进度写入、累计计数与集齐章结算。

use std::collections::HashSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::json;

use crate::RuleError;

use crate::medal_events::BattleMedalStats;
use super::activity_medals::battle::{
    BATTLE_MEDAL_TEMPLATES, CUMULATIVE_BATTLE_TEMPLATES, SingleAward, battle_event, cumulative_battle_delta,
};
use super::{
    MedalDef, bump_counter, counter_key, counter_value, ensure_medal_entry, entry_done,
    freeze_baselines, load_stages, mark_pending_finished, medal_defs, saved_progress, saved_target,
    settle_collection_medals,
};

#[derive(Debug, Default)]
pub struct BattleMedalOutcome {
    /// 本场新达成的勋章 id（单场达成型 + 累计型跨过目标）。
    pub achieved: Vec<String>,
    /// 累计计数增量：(counter_key, delta)，同一计数器键只记一次。
    pub counters: Vec<(String, i64)>,
    /// 达成时冻结的 (medal_id, progress, target)。
    pub vals: Vec<(String, i64, i64)>,
}

/// 战斗结算后按战报统计结算勋章，返回本场新达成的 id 与累计计数增量。
///
/// 单场统计族（达成型）在本场满足条件即点亮；累计族（TotalSimpleTokenCount /
/// PassStageKilledTotal）先把本场增量记账进 `dnExt.medal.counters.<key>`，再按「存档基线 +
/// 计数器」判是否跨过目标（目标位优先沿用存档冻结值）。已达成的章直接跳过，因此重复结算/
/// 旧存档不会回退。
pub fn record_battle_stats(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    started_at: i64,
    stats: &BattleMedalStats<'_>,
) -> Result<BattleMedalOutcome, RuleError> {
    let mut out = BattleMedalOutcome::default();
    let Some(event) = battle_event(stats, pkg, started_at, now) else {
        return Ok(out);
    };
    let defs = medal_defs(pkg, event.time);
    for def in defs.iter() {
        if stats.complete_state < 2 || !BATTLE_MEDAL_TEMPLATES.contains(&def.template.as_str()) {
            continue;
        }
        if entry_done(state, &def.id) {
            continue;
        }
        let Some(award) = event.single_award(pkg, def, stats) else {
            continue;
        };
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
    // 活动关卡章（PassStageSome）：官方只在活动期间按「通关事件」累加进度——存档里
    // `dungeon.stages` 是历史累计状态，转常驻后的重打不再推进勋章（官服档里
    // 13 枚活动章 val 冻结在部分进度、fts=-1，而对应关卡早已全部 state=3）。
    // 因此这里只在本场关卡命中清单且处于活动窗口时，把「清单内已达标关卡数」写回进度；
    // refresh_medals 的回算路径对这类章直接跳过（见 evaluate 的 PassStageSome 分支）。
    let stage_medals: Vec<&MedalDef> = defs
        .iter()
        .filter(|def| stats.complete_state >= 2 && def.template == "PassStageSome")
        .collect();
    if !stage_medals.is_empty() {
        // 关卡状态快照按需加载：绝大多数战斗没有命中任何活动关卡章，避免每场都扫 1922 关。
        let mut stages = None;
        for def in stage_medals {
            if entry_done(state, &def.id) {
                continue;
            }
            let Some(rule) = event.stage_rule(def, stats) else {
                continue;
            };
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
    // 累计族：先冻结基线（首次见到某计数器键时取存档里同族最高进度），再按本场增量记账。
    let consumption = super::activity_consumption::Targets::for_package(pkg);
    let baselines = freeze_baselines(state, &defs, &consumption);
    let mut seen: HashSet<String> = HashSet::new();
    for def in defs.iter() {
        let Some((key, delta)) = cumulative_battle_delta(pkg, def, stats, event.time) else {
            continue;
        };
        if seen.insert(key.clone()) {
            bump_counter(state, &key, delta);
            out.counters.push((key, delta));
        }
    }
    if !out.counters.is_empty() {
        // 跨过目标的累计族勋章：val 写真实进度（不夹到目标位），目标位优先沿用存档冻结值。
        for def in defs.iter() {
            if !CUMULATIVE_BATTLE_TEMPLATES.contains(&def.template.as_str())
                || entry_done(state, &def.id)
            {
                continue;
            }
            let Some(key) = counter_key(&def.template, &def.params) else {
                continue;
            };
            if !seen.contains(&key) {
                continue;
            }
            let Some(rule) = event.counter_rule(def, saved_target(state, &def.id)) else {
                continue;
            };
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
    mark_pending_finished(state, &out.achieved);
    Ok(out)
}
