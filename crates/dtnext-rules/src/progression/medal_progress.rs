mod evaluation;
use evaluation::{conditions, progress, snapshot};

mod sources;
use sources::{act42d0, battle, counters, sandbox};

// 单场战报与限时通关只能由事件推进。累计事件须冻结初始存档进度，避免重复计入历史。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, OnceLock, Weak};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::{activity, ext};
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER as CHARACTER_CONTAINER};
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE, MEDAL_CONTAINER, MEDAL_TABLE};
use dtnext_rules_rlv2::rlv2;

pub use dtnext_rules_core::medal::{
    MedalRefresh, mark_pending_finished, record_manufacture, record_recycle,
    record_workshop_group, settle_collection_medals, workshop_group_progress,
};
use dtnext_rules_core::medal::{
    Derived, MedalDef, MedalDefs, SavedMedal, StageList,
    activity_consumption,
    apply_derived, bump_counter, counter_key, counter_progress, counter_value, entry_done,
    ensure_medal_entry, finish_refresh, freeze_baselines, medal_defs, param_num,
    pending_finished, saved_progress, saved_target, settle_collection_defs, story_ids,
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
            refresh_medals_inner(state, pkg, now, MedalScope::CrisisV1(season_id))?;
        }
        Ok(())
    }

    pub fn settle_crisis_v2_medals(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        season_id: &str,
    ) -> RuleResult {
        refresh_medals_inner(state, pkg, now, MedalScope::CrisisV2(season_id))?;
        Ok(())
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
        settle_activity_medals(state, pkg, now, ActivityScope::Shop(shop_id))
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
        Rl04Progress,
        Rl02Progress,
        Rl06Ending,
        Rlv2ActionProgress { theme: &'a str, templates: &'a [&'static str] },
        SandboxV2(&'a str),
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
                    | Self::Rl06Ending
                    | Self::Rl02Progress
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
                Self::CounterTemplate(name) => template == name && def.counter_key.is_some(),
                Self::CrisisV1(season) => first == Some(season) && matches!(template,
                    "CrisisStageScoreSome" | "CrisisStageScoreBeforeTime" | "CrisisTaskSome"
                    | "CrisisUnlockPermRuneSome" | "CrisisTempClearSome" | "CrisisUseAssist"),
                Self::CrisisV2(season) => first == Some(season) && matches!(template,
                    "CrisisV2NodeSome" | "CrisisV2DimScoreTotal" | "CrisisV2DimScoreSome" | "CrisisV2UseAssist"),
                Self::Rl04Progress => first == Some("rogue_4"),
                Self::Rl02Progress => first == Some("rogue_2"),
                Self::Rl06Ending => first == Some("rogue_6")
                    && matches!(template, "Rlv2EndingCollect" | "Rlv2EndingWithModeGrade"),
                Self::Rlv2ActionProgress { theme, templates } => {
                    def.counter_key.is_some() && first == Some(theme) && templates.contains(&template)
                }
                Self::SandboxV2(topic) => template.starts_with("Sbv2") && first == Some(topic),
            }
        }
    }

    pub(crate) fn settle_sandbox_v2_medals(
        state: &mut PlayerState, pkg: &Package, now: i64, topic: &str,
    ) -> RuleResult {
        refresh_medals_inner(state, pkg, now, MedalScope::SandboxV2(topic))?;
        Ok(())
    }

    pub(crate) fn settle_rogue_4_medals(
        state: &mut PlayerState, pkg: &Package, now: i64, record: &Value,
    ) -> RuleResult {
        let count = |key: &str| record[key].i64_or_zero();
        let passed_nodes = count("cntArrivedNode").saturating_sub(record["cntArrivedNodeType"]["NONE"].i64_or_zero());
        let fixed_chars = record["troopChars"].array_items()
            .filter(|character| character["type"].as_str() == Some("MONTHLY")).count() as i64;
        let counters = [
            ("PermUpgrade", rlv2::rogue_4_run_count(state, "permUpgrade")),
            ("UseAlchemy", rlv2::rogue_4_run_count(state, "alchemy")),
            ("Rlv2Recruit", count("cntRecruitChar").saturating_sub(fixed_chars)),
            ("Rlv2PassZone", rlv2::rogue_4_run_count(state, "passedZone3")),
            ("Rlv2FinishBattleWithSpecChar", rlv2::rogue_4_run_count(state, "tinmanWins")),
            ("Rlv2PassNode", passed_nodes),
        ];
        for (template, delta) in counters {
            bump_counter(state, &format!("{template}|rogue_4"), delta);
        }
        refresh_medals_inner(state, pkg, now, MedalScope::Rl04Progress)?;
        Ok(())
    }

    /// 当前局完成唯一一次结算时，才把真实事件累积到账号；同步不重复消费局内计数。
    pub(crate) fn settle_rlv2_action_medals(
        state: &mut PlayerState, pkg: &Package, now: i64, theme: &str, mode: &str, record: &Value,
    ) -> RuleResult {
        let normal_or_month_team = matches!(mode, "NORMAL" | "MONTH_TEAM");
        let count = |state: &mut PlayerState, key: &str| {
            ext::ext_get_i64(state, &["rlv2", "run", key]).unwrap_or(0)
        };
        let counters = match theme {
            "rogue_5" => [
                Some(("Rlv2CopperDraw", count(state, "copperDraws"))),
                normal_or_month_team.then(|| ("Rlv2SpecialZoneEnter", count(state, "skyEntries"))),
            ],
            "rogue_6" if normal_or_month_team => [
                Some(("Rlv2MoveByScrap", count(state, "scrapMoves"))), None,
            ],
            "rogue_3" => [Some(("Rlv2TotemResonance", count(state, "totemResonance"))), None],
            "rogue_1" if normal_or_month_team => [
                Some(("Rlv2GainCapsule", record["capsuleList"].as_array().map_or(0, |capsules| capsules.len() as i64))),
                None,
            ],
            _ => return Ok(()),
        };
        let mut templates = Vec::new();
        for (template, delta) in counters.into_iter().flatten().filter(|&(_, delta)| delta > 0) {
            bump_counter(state, &format!("{template}|{theme}"), delta);
            templates.push(template);
        }
        if !templates.is_empty() {
            refresh_medals_inner(state, pkg, now, MedalScope::Rlv2ActionProgress {
                theme,
                templates: &templates,
            })?;
        }
        Ok(())
    }

    pub(crate) fn settle_rogue_2_medals(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
        refresh_medals_inner(state, pkg, now, MedalScope::Rl02Progress)?;
        Ok(())
    }

    pub(crate) fn settle_rogue_6_ending_medals(
        state: &mut PlayerState, pkg: &Package, now: i64,
    ) -> RuleResult {
        refresh_medals_inner(state, pkg, now, MedalScope::Rl06Ending)?;
        Ok(())
    }

    pub(crate) fn record_recruit_medals(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<Vec<String>> {
        record_recruit(state);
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
        record_activity_coin(state, shop_id, cost);
        match pkg {
            Some(pkg) if cost > 0 => settle_activity_coin_medals(state, pkg, now, shop_id),
            _ => Ok(Vec::new()),
        }
    }

    fn with_advanced<'a>(pkg: &'a Package, ids: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
        let mut all: Vec<_> = ids.collect();
        // 仅展开原始列表一层，进阶章统一排在基础章之后。
        for i in 0..all.len() {
            if let Some(variant) = pkg.record(MEDAL_TABLE, MEDAL_CONTAINER, all[i])
                .and_then(|row| row.nonempty_str("AdvancedMedal"))
            {
                all.push(variant);
            }
        }
        all
    }

    pub(crate) fn settle_ungrouped_medals(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        activity_id: &str,
    ) -> RuleResult<Vec<String>> {
        let list = pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id)
            .and_then(|record| record.list("UngroupedMedalIds"));
        let ids = with_advanced(pkg, dtnext_data::record::strings(list));
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let unfinished: Vec<_> = ids.iter().copied().filter(|id| !entry_done(state, id)).collect();
        refresh_medals_inner(state, pkg, now, MedalScope::Ids(&ids))?;
        Ok(unfinished.into_iter().filter(|id| entry_done(state, id)).map(str::to_owned).collect())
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
        refresh_medals_inner(state, pkg, now, MedalScope::RecalRuneStage { season, stage })?;
        Ok(())
    }

    /// 结算必须在活动写回回执前完成，调用方可立即使用本次达成的勋章。
    pub(crate) fn settle_activity_medals(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        scope: ActivityScope<'_>,
    ) -> RuleResult<Vec<String>> {
        Ok(refresh_medals_inner(state, pkg, now, MedalScope::Activity(scope))?.finished_ids)
    }

    /// 剧情解锁事件只结算该组及其集齐章，不补发其它模板或消费其它事件的 pending。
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
    load_campaign_kills, load_char_stories, load_crisis_points, load_crisis_v1, load_crisis_v2,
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
    record_recruit_medals, record_shop_spend_medals, settle_activity_medals, settle_medal_group,
    settle_recal_rune_stage_medals, settle_rogue_2_medals, settle_rogue_4_medals,
    settle_rogue_6_ending_medals, settle_rlv2_action_medals, settle_sandbox_v2_medals,
    settle_ungrouped_medals,
};
use scope::MedalScope;
use crate::activities::shared::medals::{self as activity_medals, Editions, Selection};

pub use battle::{record_battle_stats, BattleMedalOutcome, BattleMedalStats};

/// 剿灭作战满击杀数（官方各剿灭图敌人总数都是 400，PRTS「剿灭作战」）。
const CAMPAIGN_FULL_KILLS: i64 = 400;

// GotChars 的 UnlockParam[1] 与内容包 Rarity 使用相同的零基索引。
fn char_rarity(pkg: &Package, char_id: &str) -> Option<i64> {
    let row = pkg.record(CHARACTER_TABLE, CHARACTER_CONTAINER, char_id)?;
    dtnext_rules_core::character::character_rarity(&row)
}

struct MedalChar {
    id: Option<String>,
    gain_time: Option<i64>,
    phase: i64,
    potential: i64,
    skill_level: i64,
    highest_spec: Option<i64>,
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
            highest_spec: super::highest_specialization(&row),
            favor_points: super::favor::whole_points(row.get_f64("favorPoint").unwrap_or(0.0)),
        }).collect();
    }
    let Some(Value::Array(items)) = state.get(path) else { return Vec::new() };
    items.iter().map(|item| MedalChar {
        id: item["charId"].as_str().map(str::to_owned),
        gain_time: item["gainTime"].as_i64(),
        phase: item["evolvePhase"].i64_or_zero(),
        potential: item["potentialRank"].i64_or_zero(),
        skill_level: item["mainSkillLvl"].i64_or_zero(),
        highest_spec: super::highest_specialization_value(&item["skills"]),
        favor_points: super::favor::whole_points(item["favorPoint"].as_f64().unwrap_or(0.0)),
    }).collect()
}

/// 刷新一轮内共享的存档快照，避免每枚勋章都重扫干员列表与任务表。
struct Ctx<'a> {
    defs: &'a MedalDefs,
    editions: Editions<'a>,
    chars: std::cell::OnceCell<Vec<MedalChar>>,
    first_gain: Option<HashMap<String, i64>>,
    claimed: HashSet<String>,
    favor: Option<Vec<(i64, i64)>>,
    stages: Option<HashMap<Arc<str>, i64>>,
    campaign_kills: Option<HashMap<String, i64>>,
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
        match self.editions.select(state, def, &self.claimed, &self.baselines, consumption)? {
            Selection::Computed(value) => Some(value),
            Selection::Override(params) => evaluate(pkg, self, state, def, &params, now),
            Selection::Table => {
                let mut compute = || evaluate(pkg, self, state, def, &def.params, now);
                if let (Some(roster), Some(slot)) = (roster, def.roster_slot) {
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
    outer: dtnext_state::ObjectStamp,
    progress: Option<dtnext_state::ObjectStamp>,
    themes: OnceLock<HashMap<String, Rlv2Theme>>,
}

impl Rlv2Medals {
    fn prepare<'a>(
        cached: &'a mut Option<Arc<Self>>,
        state: &mut PlayerState,
    ) -> Option<&'a Self> {
        let Some(outer) = state.object_stamp(&["rlv2", "outer"]) else {
            *cached = None;
            return None;
        };
        // 黑流树海还会合并隐藏进度中的结局，新增和移除该子树都要重算。
        let progress = state.object_stamp(&[ext::EXT, "rlv2"]);
        let valid = cached.as_ref().is_some_and(|last| {
            last.outer.matches(&outer) && match (&last.progress, &progress) {
                (Some(a), Some(b)) => a.matches(b),
                (None, None) => true,
                _ => false,
            }
        });
        if !valid {
            *cached = Some(Arc::new(Self { outer, progress, themes: OnceLock::new() }));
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
    // 只有全量刷新可以消费其他事件留下的 pending。
    let mut newly_finished: HashSet<String> = if scope.is_full() {
        pending_finished(state)?
    } else {
        HashSet::new()
    };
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
            Rlv2Medals::prepare(&mut cache.rlv2, state),
        ),
        None => (None, None),
    };
    let local_themes = OnceLock::new();
    let mut ctx = Ctx {
        defs,
        chars: std::cell::OnceCell::new(),
        first_gain: None,
        claimed: claimed_missions(state),
        favor: None,
        stages: None,
        campaign_kills: None,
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
        if def.template.is_empty() || entry == Some(SavedMedal::Finished)
            || !scope.includes(pkg, def, &consumption)
        {
            continue;
        }
        let derived = ctx.evaluate_definition(pkg, state, def, now, roster, &consumption);
        let derived = some_or!(derived, continue);
        apply_derived(state, now, def, entry, derived, &mut newly_finished, &mut out)?;
    }

    finish_refresh(state, defs, now, newly_finished, scope.is_full(), out)
}

fn write_event_progress(
    state: &mut PlayerState,
    now: i64,
    id: &str,
    value: Option<(i64, i64)>,
    completed: bool,
    finished: &mut Vec<String>,
) -> RuleResult {
    ensure_medal_entry(state, id)?;
    if let Some((progress, target)) = value {
        state.set_value(&["medal", "medals", id, "val"], json!([[progress, target]]))?;
    }
    if completed {
        state.set_i64(&["medal", "medals", id, "fts"], now)?;
        finished.push(id.to_owned());
    }
    Ok(())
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
    mark_pending_finished(state, finished)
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
    for def in defs.iter() {
        let target = some_or!(activity_medals::car_accessory_target(def, accessory), continue);
        let id = &def.id;
        if state.get_i64_or_zero(&["medal", "medals", id, "fts"]) > 0 {
            continue;
        }
        let after = saved_progress(state, id).saturating_add(1);
        write_event_progress(state, now, id, Some((after, target)), after >= target, &mut finished)?;
    }
    finish_event_medals(state, &defs, now, &mut finished)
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
