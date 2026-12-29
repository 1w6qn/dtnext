mod evaluation;
use evaluation::{conditions, progress, snapshot};

mod sources;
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

mod scope {
    use super::*;
    use activity_medals::ActivityScope;

    pub fn settle_event_counter_medals(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        template: &str,
    ) -> RuleResult<Vec<String>> {
        if template.is_empty() {
            return Ok(Vec::new());
        }
        Ok(refresh_medals_inner(state, pkg, now, MedalScope::CounterTemplate(template))?.finished_ids)
    }

    /// 助战完成事件只结算当前模板与当前赛季，不能顺带回算其它赛季的助战章。
    pub fn settle_crisis_v1_medals(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        season_id: &str,
    ) -> RuleResult {
        if !season_id.is_empty() {
            refresh_medals_inner(state, pkg, now, MedalScope::CrisisV1(season_id))?.enqueue(state)?;
        }
        Ok(())
    }

    pub fn settle_crisis_v2_medals(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        season_id: &str,
    ) -> RuleResult {
        refresh_medals_inner(state, pkg, now, MedalScope::CrisisV2(season_id))?.enqueue(state)
    }

    pub fn settle_activity_coin_medals(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        shop_id: &str,
    ) -> RuleResult<Vec<String>> {
        if shop_id.is_empty() {
            return Ok(Vec::new());
        }
        Ok(refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::Shop(shop_id)))?.finished_ids)
    }

    #[derive(Clone, Copy)]
    pub(super) enum MedalScope<'a> {
        All,
        StoryGroup(&'a str),
        RecalRuneStage { season: &'a str, stage: &'a str },
        CounterTemplate(&'a str),
        CrisisV1(&'a str),
        CrisisV2(&'a str),
        Activity(ActivityScope<'a>),
        Ids(&'a [&'a str]),
        Rlv2(&'a str),
        Sandbox(&'a str),
    }

    impl MedalScope<'_> {
        pub(super) fn is_full(self) -> bool {
            matches!(self, Self::All)
        }

        pub(super) fn needs_baselines(self) -> bool {
            if let Self::Activity(scope) = self {
                return scope.needs_baselines();
            }
            !matches!(
                self,
                Self::StoryGroup(_)
                    | Self::RecalRuneStage { .. }
                    | Self::Ids(_)
            )
        }

        pub(super) fn includes(
            self,
            pkg: &Package,
            def: &MedalDef,
            consumption: &activity_consumption::Targets,
        ) -> bool {
            let template = def.template.as_str();
            let first = def.params.first().map(String::as_str);
            match self {
                Self::All => true,
                Self::StoryGroup(group) => template == "UnlockStoryGroup" && first == Some(group),
                Self::RecalRuneStage { season, stage } => {
                    template == "RecalRuneStageScoreSome" && first == Some(season)
                        && def.params.get(1).is_some_and(|id| id == stage)
                }
                Self::Ids(ids) => ids.contains(&def.id.as_str()),
                Self::Activity(scope) => scope.includes(pkg, def, consumption),
                Self::CounterTemplate(name) => template == name && def.counter.is_some(),
                Self::CrisisV1(season) => first == Some(season) && matches!(template,
                    "CrisisStageScoreSome" | "CrisisStageScoreBeforeTime" | "CrisisTaskSome"
                    | "CrisisUnlockPermRuneSome" | "CrisisTempClearSome" | "CrisisUseAssist"),
                Self::CrisisV2(season) => first == Some(season) && matches!(template,
                    "CrisisV2NodeSome" | "CrisisV2DimScoreTotal" | "CrisisV2DimScoreSome" | "CrisisV2UseAssist"),
                Self::Rlv2(theme) => first == Some(theme),
                Self::Sandbox(topic) => first == Some(topic)
                    && (template.starts_with("Sbv2") || template.starts_with("Sbv3")),
            }
        }
    }

    pub(crate) fn settle_sandbox_medals(
        state: &mut PlayerState, pkg: &Package, now: i64, topic: &str,
    ) -> RuleResult {
        refresh_medals_inner(state, pkg, now, MedalScope::Sandbox(topic))?.enqueue(state)
    }

    /// 仅在非预设探索结算时消费一次局内事件，按当前主题的勋章表选择目标。
    pub(crate) fn settle_rlv2_action_medals(
        state: &mut PlayerState, pkg: &Package, now: i64, run: &dtnext_rules_rlv2::Settlement<'_>,
    ) -> RuleResult {
        let defs = medal_defs(pkg, now);
        let scope = MedalScope::Rlv2(run.theme);
        let ordinary = matches!(run.mode, "NORMAL" | "MONTH_TEAM");
        let mut recorded = HashSet::new();
        for def in &defs.rows {
            if def.params.first().is_none_or(|theme| theme != run.theme) {
                continue;
            }
            let Some(counter) = &def.counter else { continue };
            if !recorded.insert(&counter.key) {
                continue;
            }
            let count = |state: &mut PlayerState, field: &str| {
                ext::ext_get_i64(state, &["rlv2", "run", field]).unwrap_or(0)
            };
            let delta = match def.template.as_str() {
                "Rlv2CopperDraw" => count(state, "copperDraws"),
                "Rlv2TotemResonance" => count(state, "totemResonance"),
                "Rlv2CompleteNodeMission" => count(state, "nodeMissions"),
                _ if !ordinary => continue,
                "PermUpgrade" => rlv2::rogue_4_run_count(state, "permUpgrade"),
                "UseAlchemy" => rlv2::rogue_4_run_count(state, "alchemy"),
                "Rlv2Recruit" => count(state, "hiredChars"),
                "Rlv2PassZone" => {
                    let Some(zone) = def.params.get(1) else { continue };
                    ext::ext_get_i64(state, &["rlv2", "run", "clearedZones", zone]).unwrap_or(0)
                }
                "Rlv2FinishBattleWithSpecChar" => count(state, "specCharWins"),
                "Rlv2PassNode" => run.record["cntArrivedNode"].i64_or_zero()
                    .saturating_sub(run.record["cntArrivedNodeType"]["NONE"].i64_or_zero()),
                "Rlv2PassNodeStrict" => count(state, "visitedNodes"),
                "Rlv2SpecialZoneEnter" => count(state, "skyEntries"),
                "Rlv2MoveByScrap" => count(state, "scrapMoves"),
                "Rlv2GainCapsule" => run.record["capsuleList"].array_items().count() as i64,
                _ => continue,
            };
            bump_counter(state, &counter.key, delta)?;
        }
        refresh_with_defs(state, pkg, now, scope, &defs, None)?.enqueue(state)
    }

    pub(crate) fn record_recruit_medals(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<Vec<String>> {
        record_recruit(state)?;
        settle_event_counter_medals(state, pkg, now, counters::RECRUIT_COUNT)
    }

    /// 没有内容包时仍记入实际消耗，勋章留待后续刷新。
    pub(crate) fn record_shop_spend_medals(
        state: &mut PlayerState,
        pkg: Option<&Package>,
        now: i64,
        shop_id: &str,
        cost: i64,
    ) -> RuleResult<Vec<String>> {
        record_activity_coin(state, shop_id, cost)?;
        match pkg {
            Some(pkg) if cost > 0 => settle_activity_coin_medals(state, pkg, now, shop_id),
            _ => Ok(Vec::new()),
        }
    }

    fn with_advanced<'a>(pkg: &'a Package, ids: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
        let mut all: Vec<_> = ids.collect();
        // 仅展开原始列表一层，进阶章统一排在基础章之后。
        for i in 0..all.len() {
            if let Some(variant) = pkg.medal(all[i])
                .and_then(|row| row.nonempty_str("AdvancedMedal"))
            {
                all.push(variant);
            }
        }
        all
    }

    pub(crate) fn settle_claim_medals(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        activity: &str,
    ) -> RuleResult {
        let defs = medal_defs(pkg, now);
        let ids: Vec<_> = defs.iter().filter(|def| {
            matches!(def.template.as_str(),
                "MissionCompleteSome" | "AutoChessMissionsSome" | "GotCharsBeforeTime"
                | "GotItemBeforeTime" | activity_medals::MILESTONE_POINT)
                && defs.groups.activities.get(&def.id).is_some_and(|ids| ids.contains(activity))
        }).map(|def| def.id.as_str()).collect();
        if ids.is_empty() {
            return Ok(());
        }
        refresh_with_defs(state, pkg, now, MedalScope::Ids(&ids), &defs, None)?.enqueue(state)
    }

    pub(crate) fn settle_ungrouped_medals(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        activity_id: &str,
    ) -> RuleResult<Vec<String>> {
        let list = pkg.activity_info(activity_id)
            .and_then(|record| record.list("UngroupedMedalIds"));
        let ids = with_advanced(pkg, dtnext_data::record::strings(list));
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        Ok(refresh_medals_inner(state, pkg, now, MedalScope::Ids(&ids))?.finished_ids)
    }

    pub(crate) fn settle_medal_group(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        group: Option<&str>,
    ) -> RuleResult<Vec<String>> {
        let Some(members) = group.and_then(|id| crate::social_ops::medal_group_medals(pkg, id)) else {
            return Ok(Vec::new());
        };
        let ids = with_advanced(pkg, members.iter().map(String::as_str));
        Ok(refresh_medals_inner(state, pkg, now, MedalScope::Ids(&ids))?.finished_ids)
    }

    pub(crate) fn settle_recal_rune_stage_medals(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        season: &str,
        stage: &str,
    ) -> RuleResult {
        refresh_medals_inner(state, pkg, now, MedalScope::RecalRuneStage { season, stage })?.enqueue(state)
    }

    pub(crate) fn settle_activity_medals(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        scope: ActivityScope<'_>,
    ) -> RuleResult {
        refresh_medals_inner(state, pkg, now, MedalScope::Activity(scope))?.enqueue(state)
    }

    /// 剧情解锁事件只结算该组及其集齐章，不补发其它模板。
    pub fn settle_story_group_medals(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        group_id: &str,
    ) -> RuleResult<MedalRefresh> {
        if group_id.is_empty() {
            return Ok(MedalRefresh::default());
        }
        refresh_medals_inner(state, pkg, now, MedalScope::StoryGroup(group_id))
    }
}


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
