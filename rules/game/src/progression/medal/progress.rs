mod evaluation;
mod scope;
mod sources;

use evaluation::{conditions, progress, snapshot};

use sources::{act42d0, battle, counters, sandbox};

// 单场战报与限时通关只能由事件推进。累计事件须冻结初始存档进度，避免重复计入历史。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, OnceLock, Weak};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::{activity, ext};
use dtnext_rules_core::character::char_rarity;
use dtnext_rules_rlv2 as rlv2;

pub use dtnext_rules_core::medal::{
    MedalRefresh, record_manufacture, record_recycle,
    record_workshop_group, settle_collection_medals, workshop_group_progress,
};
use dtnext_rules_core::medal::{
    Derived, MedalDef, MedalDefs, MedalGoal, RosterRule, SavedMedal,
    activity_consumption,
    apply_derived, bump_counter, counter_definition, entry_done,
    finish_refresh, freeze_baselines, medal_defs, param_num, write_medal_progress,
    saved_progress, saved_target, settle_collection_defs, story_ids,
};

use snapshot::{
    claimed_missions, CrisisV1Season, CrisisV2Season,
    load_char_stories, load_crisis_points, load_crisis_v1, load_crisis_v2,
    load_item_times, load_no_mistake, load_rlv2, load_stages, load_story_groups,
    load_tower_best, rlv2_bp_level, Rlv2Theme,
};
pub(crate) use act42d0::settle_act42d0_medals;
pub(crate) use counters::{
    record_full_potential_overflow, record_rebuild_clear, record_rlv2_weather_clear,
    record_sandbox_v2, record_sandbox_v2_catch,
};
pub use counters::{
    record_activity_coin, record_checkin, record_crisis_assist, record_recruit,
};
use conditions::evaluate;
use progress::evaluate_progress;
use sandbox::sandbox_progress;
pub use scope::{
    settle_activity_coin_medals, settle_crisis_v1_medals, settle_crisis_v2_medals,
    settle_event_counter_medals, settle_story_group_medals,
};
pub(crate) use scope::{
    record_recruit_medals, record_shop_spend_medals, settle_activity_medals, settle_claim_medals,
    settle_medal_group, settle_recal_rune_stage_medals, settle_rlv2_action_medals,
    settle_sandbox_medals, settle_ungrouped_medals,
};
use scope::MedalScope;
use crate::activities::shared::medals::{self as activity_medals, Editions, Selection};

pub use battle::{record_battle_stats, BattleMedalOutcome, BattleMedalStats};

struct MedalChar {
    id: Option<String>,
    gain_time: Option<i64>,
    phase: i64,
    potential: i64,
    skill_level: i64,
    favor_points: i64,
}

fn char_entries(state: &mut PlayerState) -> Vec<MedalChar> {
    let path = &["troop", "chars"];
    if let Some(rows) = state.object_rows(path) {
        return rows.map(|(_, row)| MedalChar {
            id: row.get_str("charId").map(|id| id.into_owned()),
            gain_time: row.get_i64("gainTime"),
            phase: row.get_i64("evolvePhase").unwrap_or(0),
            potential: row.get_i64("potentialRank").unwrap_or(0),
            skill_level: row.get_i64("mainSkillLvl").unwrap_or(0),
            favor_points: crate::progression::favor::whole_points(row.get_f64("favorPoint").unwrap_or(0.0)),
        }).collect();
    }
    let Some(Value::Array(items)) = state.get(path) else { return Vec::new() };
    items.iter().map(|item| MedalChar {
        id: item["charId"].as_str().map(str::to_owned),
        gain_time: item["gainTime"].as_i64(),
        phase: item["evolvePhase"].i64_or_zero(),
        potential: item["potentialRank"].i64_or_zero(),
        skill_level: item["mainSkillLvl"].i64_or_zero(),
        favor_points: crate::progression::favor::whole_points(item["favorPoint"].as_f64().unwrap_or(0.0)),
    }).collect()
}

fn skill_specializations(state: &mut PlayerState) -> Vec<i64> {
    let path = &["troop", "chars"];
    if let Some(rows) = state.object_rows(path) {
        return rows.flat_map(|(_, row)| crate::mission::progress::operator_profiles(row))
            .flat_map(|profile| crate::progression::specialization_levels(profile.data))
            .collect();
    }
    let Some(Value::Array(items)) = state.get(path) else { return Vec::new() };
    let mut levels = Vec::new();
    for item in &items {
        let Some(operator) = item.as_object() else { continue };
        let Some(base) = operator.field_str("charId") else { continue };
        let others = item["tmpl"].object_entries().map(|(id, _)| id.as_str()).filter(|id| *id != base);
        for id in std::iter::once(base).chain(others) {
            if let Some(skills) = dtnext_rules_core::character::ProfileRef::for_selection(operator, id)
                .and_then(|profile| profile.data.get("skills"))
            {
                levels.extend(crate::progression::specialization_levels_value(skills));
            }
        }
    }
    levels
}

/// 刷新一轮内共享的存档快照，避免每枚勋章都重扫干员列表与任务表。
struct Ctx<'a> {
    defs: &'a MedalDefs,
    editions: Editions<'a>,
    chars: std::cell::OnceCell<Vec<MedalChar>>,
    specializations: Option<Vec<i64>>,
    first_gain: Option<HashMap<String, i64>>,
    claimed: HashSet<String>,
    favor: Option<Vec<(i64, i64)>>,
    stages: Option<HashMap<Arc<str>, i64>>,

    char_stories: Option<HashMap<String, HashSet<Arc<str>>>>,
    story_groups: Option<HashMap<String, HashSet<String>>>,
    tower_best: Option<HashMap<String, (i64, i64)>>,
    no_mistake: Option<HashSet<String>>,
    item_times: Option<HashMap<String, i64>>,
    crisis_points: Option<HashMap<String, (i64, i64)>>,
    baselines: HashMap<&'a str, i64>,
    completed_furniture_themes: Option<i64>,
    crisis_v2: Option<HashMap<String, CrisisV2Season>>,
    rlv2: &'a OnceLock<HashMap<String, Rlv2Theme>>,
    sandbox_v3: HashMap<String, Option<Value>>,
    crisis_v1: Option<HashMap<String, CrisisV1Season>>,
}

impl Ctx<'_> {
    fn sandbox_v3_topic(
        &mut self,
        state: &mut PlayerState,
        theme: &str,
    ) -> Option<&Value> {
        self.sandbox_v3
            .entry(theme.to_owned())
            .or_insert_with(|| state.get(&["sandboxPerm", "template", "SANDBOX_V3", theme]))
            .as_ref()
    }

    fn rlv2_theme(&self, state: &mut PlayerState, theme: &str) -> Option<&Rlv2Theme> {
        self.rlv2.get_or_init(|| load_rlv2(state)).get(theme)
    }

    fn evaluate_definition(
        &mut self,
        pkg: &Package,
        state: &mut PlayerState,
        def: &MedalDef,
        now: i64,
        roster: Option<&RosterMedals>,
        consumption: &activity_consumption::Targets,
    ) -> Option<Derived> {
        match self.editions.select(state, def, &self.baselines, consumption)? {
            Selection::Computed(value) => Some(value),
            Selection::Table => {
                let mut compute = || evaluate(pkg, self, state, def, now);
                if let (Some(roster), Some((_, slot))) = (roster, def.roster) {
                    *roster.values[slot].get_or_init(compute)
                } else {
                    compute()
                }
            }
        }
    }
}

fn calendar_day(ts: i64) -> i64 {
    (ts.saturating_add(8 * 3600)).div_euclid(86400)
}

fn join_game_days(register_ts: i64, now: i64) -> i64 {
    // 官服 joingame_01 至 05 的完成时间均符合 UTC+8 日历日差，苏醒当天计为第 1 天。
    (calendar_day(now) - calendar_day(register_ts) + 1).max(0)
}

fn required_param(param: &[String], index: usize) -> Option<&str> {
    param.get(index).map(String::as_str).filter(|id| !id.is_empty())
}

fn positive_param(param: &[String], index: usize) -> Option<i64> {
    let n = param_num(param, index, 0);
    (n > 0).then_some(n)
}

pub fn refresh_medals(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<MedalRefresh> {
    refresh_medals_inner(state, pkg, now, MedalScope::All)
}

#[derive(Clone, Default)]
pub(crate) struct SyncMedals {
    roster: Option<Arc<RosterMedals>>,
    rlv2: Option<Arc<Rlv2Medals>>,
}

struct Rlv2Medals {
    defs: Weak<MedalDefs>,
    outer: dtnext_state::ObjectStamp,
    progress: Option<dtnext_state::ObjectStamp>,
    themes: OnceLock<HashMap<String, Rlv2Theme>>,
}

impl Rlv2Medals {
    fn prepare<'a>(
        cached: &'a mut Option<Arc<Self>>,
        state: &mut PlayerState,
        defs: &Arc<MedalDefs>,
    ) -> Option<&'a Self> {
        let Some(outer) = state.object_stamp(&["rlv2", "outer"]) else {
            *cached = None;
            return None;
        };
        // 黑流树海还会合并隐藏进度中的结局，新增和移除该子树都要重算。
        let progress = state.object_stamp(&[ext::EXT, "rlv2"]);
        let valid = cached.as_ref().is_some_and(|last| {
            last.defs.as_ptr() == Arc::as_ptr(defs)
                && last.outer.matches(&outer)
                && match (&last.progress, &progress) {
                    (Some(a), Some(b)) => a.matches(b),
                    (None, None) => true,
                    _ => false,
                }
        });
        if !valid {
            *cached = Some(Arc::new(Self {
                defs: Arc::downgrade(defs),
                outer,
                progress,
                themes: OnceLock::new(),
            }));
        }
        cached.as_deref()
    }
}

struct RosterMedals {
    stamp: dtnext_state::ObjectStamp,
    defs: Weak<MedalDefs>,
    values: Box<[OnceLock<Option<Derived>>]>,
}

impl RosterMedals {
    fn prepare<'a>(
        cached: &'a mut Option<Arc<Self>>,
        state: &mut PlayerState,
        defs: &Arc<MedalDefs>,
    ) -> Option<&'a Self> {
        let Some(stamp) = state.object_stamp(&["troop", "chars"]) else {
            *cached = None;
            return None;
        };
        if cached.as_ref().is_none_or(|last| {
            last.defs.as_ptr() != Arc::as_ptr(defs) || !last.stamp.matches(&stamp)
        }) {
            *cached = Some(Arc::new(Self {
                stamp,
                defs: Arc::downgrade(defs),
                values: (0..defs.roster_count).map(|_| OnceLock::new()).collect(),
            }));
        }
        cached.as_deref()
    }
}

pub(crate) fn refresh_sync_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    cached: &mut SyncMedals,
) -> RuleResult<MedalRefresh> {
    let defs = medal_defs(pkg, now);
    refresh_with_defs(state, pkg, now, MedalScope::All, &defs, Some(cached))
}

fn refresh_medals_inner(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    scope: MedalScope<'_>,
) -> RuleResult<MedalRefresh> {
    if let MedalScope::Activity(activity) = scope {
        if !activity.active(state, pkg, now) {
            return Ok(MedalRefresh::default());
        }
    }
    refresh_with_defs(state, pkg, now, scope, &medal_defs(pkg, now), None)
}

fn refresh_with_defs(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    scope: MedalScope<'_>,
    defs: &Arc<MedalDefs>,
    cached: Option<&mut SyncMedals>,
) -> RuleResult<MedalRefresh> {
    let mut out = MedalRefresh::default();
    // 尚无进度的勋章可能没有存档条目，须遍历内容包。
    let consumption = activity_consumption::Targets::for_package(pkg);
    if !scope.is_full() && !defs.iter().any(|def| scope.includes(pkg, def, &consumption)) {
        return Ok(out);
    }

    // 事件累计类模板的计数器基线（首次推导后冻结进 dnExt，避免回算值被重复当历史）。
    let baselines = if scope.needs_baselines() {
        freeze_baselines(state, defs, &consumption)?
    } else {
        HashMap::new()
    };
    let (roster, rlv2) = match cached {
        Some(cache) => (
            RosterMedals::prepare(&mut cache.roster, state, defs),
            Rlv2Medals::prepare(&mut cache.rlv2, state, defs),
        ),
        None => (None, None),
    };
    let local_themes = OnceLock::new();
    let mut ctx = Ctx {
        defs,
        chars: std::cell::OnceCell::new(),
        specializations: None,
        first_gain: None,
        claimed: claimed_missions(state),
        favor: None,
        stages: None,

        char_stories: None,
        story_groups: None,
        tower_best: None,
        no_mistake: None,
        item_times: None,
        crisis_points: None,
        crisis_v2: None,
        crisis_v1: None,
        rlv2: rlv2.map_or(&local_themes, |cached| &cached.themes),
        sandbox_v3: HashMap::new(),
        baselines,
        completed_furniture_themes: None,
        editions: Editions::load(pkg, now),
    };

    let saved = if scope.is_full() { defs.saved_entries(state) } else { Vec::new() };
    for (index, def) in defs.iter().enumerate() {
        let entry = saved.get(index).copied();
        if entry == Some(SavedMedal::Finished)
            || !def.available_at(now) || !scope.includes(pkg, def, &consumption)
        {
            continue;
        }
        let derived = match def.template.as_str() {
            "" => None,
            _ => ctx.evaluate_definition(pkg, state, def, now, roster, &consumption),
        };
        let derived = match derived {
            Some(progress) => progress,
            None if entry == Some(SavedMedal::Missing) => match def.goal(pkg) {
                Some(MedalGoal::Flag) => Derived::Flag(false),
                Some(MedalGoal::Count(target)) => Derived::Progress { progress: 0, target },
                None => continue,
            },
            None => continue,
        };
        apply_derived(state, now, def, entry, derived, &mut out)?;
    }

    finish_refresh(state, defs, now, out)
}

pub(crate) fn settle_activity_progress(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity: &str,
    progress: impl Fn(&mut PlayerState, &MedalDef) -> Option<(i64, i64)>,
) -> RuleResult<Vec<String>> {
    let defs = medal_defs(package, now);
    let mut finished = Vec::new();
    for def in defs.iter().filter(|def| {
        def.params.first().is_some_and(|id| id == activity) && def.available_at(now)
    }) {
        if entry_done(state, &def.id) {
            continue;
        }
        let (current, target) = some_or!(progress(state, def), continue);
        if target > 0 {
            write_medal_progress(
                state, now, &def.id, Some((current, target)), current >= target, &mut finished,
            )?;
        }
    }
    finish_event_medals(state, &defs, now, &mut finished)?;
    Ok(finished)
}

// 集齐章与最后一枚前置章在同一事件内达成，事件回执保留本次达成顺序。
fn finish_event_medals(
    state: &mut PlayerState,
    defs: &[MedalDef],
    now: i64,
    finished: &mut Vec<String>,
) -> RuleResult {
    let seeds = finished.iter().cloned().collect();
    finished.extend(settle_collection_defs(state, defs, now, seeds)?);
    Ok(())
}

pub(crate) fn record_car_accessory(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    accessory: &str,
) -> RuleResult {
    if activity_medals::car_accessory_edition(package, now).is_none() {
        return Ok(());
    }
    let defs = medal_defs(package, now);
    let mut finished = Vec::new();
    for def in defs.iter().filter(|def| def.available_at(now)) {
        let target = some_or!(activity_medals::car_accessory_target(def, accessory), continue);
        let id = &def.id;
        if state.get_i64_or_zero(&["medal", "medals", id, "fts"]) > 0 {
            continue;
        }
        let after = saved_progress(state, id).saturating_add(1);
        write_medal_progress(state, now, id, Some((after, target)), after >= target, &mut finished)?;
    }
    finish_event_medals(state, &defs, now, &mut finished)?;
    crate::system_push::enqueue_medals(state, finished)
}

pub fn settle_counter_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    template: &str,
) -> RuleResult {
    let medals = settle_event_counter_medals(state, package, now, template)?;
    crate::system_push::enqueue_medals(state, medals)
}
