//! 勋章进度与达成结算。可从存档推导的进度在同步时回算，单场战报和限时通关由事件结算。
//! 累计事件用冻结的存档基线加 `dnExt.medal.counters` 增量，避免重复计算历史进度。
//!
//! 进度型勋章的 `val` 为 `[[进度, 目标]]`，目标优先沿用存档中的合法 Int32 值，
//! 缺失时从 `unlockParam` 推导。标记型勋章只写完成时间 `fts`。
//! 集齐章仅由前置章首次达成触发，延迟处理见 [`mark_pending_finished`]。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, OnceLock, Weak};

use dtnext_data::Package;
use dtnext_rules_core::{activity, ext};
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER as CHARACTER_CONTAINER};
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE, MEDAL_CONTAINER, MEDAL_TABLE};
use dtnext_rules_rlv2::rlv2;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;
pub use dtnext_rules_core::medal::{
    MedalRefresh, mark_pending_finished, record_manufacture, record_recycle,
    record_workshop_group, settle_collection_medals, workshop_group_progress,
};
use dtnext_rules_core::medal::{
    Derived, MedalDef, MedalDefs, SavedMedal, StageList,
    activity_consumption,
    apply_derived, bump_counter, counter_key, counter_progress, counter_value, entry_done,
    ensure_medal_entry, finish_refresh, freeze_baselines, medal_defs, param_num,
    pending_finished, settle_collection_defs, story_ids,
};

mod act42d0;
mod autochess_season;
mod autochess_verify1;
mod battle;
mod conditions;
mod counters;
mod progress;
mod sandbox;
mod scope;
mod snapshot;

use snapshot::{
    claimed_missions, CrisisV1Season, CrisisV2Season,
    load_campaign_kills, load_char_stories, load_crisis_points, load_crisis_v1, load_crisis_v2,
    load_item_times, load_no_mistake, load_rlv2, load_stages, load_story_groups,
    load_tower_best, rlv2_bp_level, Rlv2Theme,
};
pub(crate) use counters::{
    record_full_potential_overflow, record_rlv2_weather_clear,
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
    settle_event_counter_medals, settle_siracusano_medals, settle_story_group_medals,
};
pub(crate) use scope::{
    settle_act19side_medals, settle_act32side_recruitment_medal,
    settle_act44side_mission_medals, settle_act45side_character_medal,
    settle_act46side_mission_medals, settle_act55side_mission_medals,
    settle_activity_medal_group,
    settle_casimir_progress_medals, settle_dossoles_medals,
    settle_firework_medals, settle_gunsmith_medals,
    settle_lone_trail_medals, settle_multiplay_v3_medals,
    settle_recal_rune_stage_medals, settle_rl02_medals, settle_rl04_medals,
    settle_rl06_ending_medals, settle_sandbox_v2_medals, settle_tuning_medals,
    settle_ungrouped_activity_medals, settle_volcano_medals, settle_wolumonde_medals,
};
use scope::MedalScope;
use crate::activities::shared::medals::{self as activity_medals, Editions, Selection};

pub use battle::{
    record_battle_stats, BattleMedalOutcome, BattleMedalStats,
};

pub(crate) use autochess_season::{
    record_autochess_perm_medals, record_autochess_perm_objectives, record_autochess_perm_spend,
    record_autochess_season_medals, AutoChessPermMedals,
};
pub(crate) use autochess_verify1::record_autochess_verify1_medals;

/// 剿灭作战满击杀数（官方各剿灭图敌人总数都是 400，PRTS「剿灭作战」）。
const CAMPAIGN_FULL_KILLS: i64 = 400;

/// 干员稀有度索引（character_table.Rarity 枚举：TIER_1 = 0 … TIER_6 = 5）。
///
/// 注意 Rarity 在内容包里是 **整数枚举**（不是 "TIER_N" 字符串）；勋章
/// GotChars 模板的 UnlockParam[1] 也是同一 0 基索引（参考实现 rarityToIndex 口径）。
fn char_rarity(pkg: &Package, char_id: &str) -> i64 {
    pkg.record(CHARACTER_TABLE, CHARACTER_CONTAINER, char_id)
        .and_then(|rec| rec.i64("Rarity"))
        .unwrap_or(0)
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
        phase: item["evolvePhase"].as_i64().unwrap_or(0),
        potential: item["potentialRank"].as_i64().unwrap_or(0),
        skill_level: item["mainSkillLvl"].as_i64().unwrap_or(0),
        highest_spec: super::highest_specialization_value(&item["skills"]),
        favor_points: super::favor::whole_points(item["favorPoint"].as_f64().unwrap_or(0.0)),
    }).collect()
}

/// 刷新一轮内共享的存档快照，避免每枚勋章都重扫干员列表与任务表。
struct Ctx<'a> {
    defs: &'a MedalDefs,
    editions: Editions<'a>,
    /// troop.chars 的条目（一次读取，供 CharNum/GotChars/… 复用）。
    chars: std::cell::OnceCell<Vec<MedalChar>>,
    first_gain: Option<HashMap<String, i64>>,
    /// 已完成（state=3）的任务 id 集合。
    claimed: HashSet<String>,
    /// 每种信赖点数对应的百分比与干员人数。
    favor: Option<Vec<(i64, i64)>>,
    /// dungeon.stages 的 stageId → state（PassStageSome 用；惰性加载）。
    stages: Option<HashMap<Arc<str>, i64>>,
    /// campaignsV2.instances 的 剿灭图 id → maxKills（CampaignsComplete 用；惰性加载）。
    campaign_kills: Option<HashMap<String, i64>>,
    /// 已解锁的干员密录（"charId|storyId"；troop.addon.<char>.story.<set>.fts > 0）。
    char_stories: Option<HashMap<String, HashSet<Arc<str>>>>,
    /// 剧情组 id → 已解锁剧情 id 集合（按内容表匹配时排除重复/其它组条目）。
    story_groups: Option<HashMap<String, HashSet<String>>>,
    /// 塔 id → (best, hardBest)（tower.outer.towers；PassTower 用；惰性加载）。
    tower_best: Option<HashMap<String, (i64, i64)>>,
    /// 已完成「无失误通关」的塔 id 集合（dnExt.tower.noMistake；PassTower 隐藏章用）。
    no_mistake: Option<HashSet<String>>,
    /// 物品 id → 获得时间戳（skin.skinTs / background.bgs[].unlock / avatar.avatar_icon[].ts）。
    item_times: Option<HashMap<String, i64>>,
    /// 危机合约赛季 id → (常驻行动地点分数, 轮换行动地点分数)。
    crisis_points: Option<HashMap<String, (i64, i64)>>,
    /// 事件累计类模板的存档基线（同一模板族里存档 val 的最高进度）。
    baselines: HashMap<&'a str, i64>,
    /// 已集齐（完整收集）的家具主题数（BuildingGotFurnitureThemeCount；惰性计算）。
    themes: Option<i64>,
    /// 危机合约 V2 赛季快照（crisisV2.seasons；CrisisV2* 勋章用；惰性加载）。
    crisis_v2: Option<HashMap<String, CrisisV2Season>>,
    /// 集成战略各主题快照（rlv2.outer；Rlv2* 静态勋章用；惰性加载）。
    rlv2: &'a OnceLock<HashMap<String, Rlv2Theme>>,
    sandbox_v3: HashMap<String, Option<Value>>,
    /// 危机合约 V1 赛季快照（crisis.season；CrisisTaskSome/CrisisUnlockPermRuneSome 用；惰性加载）。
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

/// 把进度条型回算结果摊平成 (进度, 目标)（`evaluate_progress` 的返回形状）。
fn progress_pair(derived: Derived) -> Option<(i64, i64)> {
    match derived {
        Derived::Progress { progress, target } => Some((progress, target)),
        Derived::Flag(_) => None,
    }
}

/// 存档条目里官方冻结的目标位（`val[0][1]`）；缺省/非法时返回 None。
fn saved_target(state: &mut PlayerState, medal_id: &str) -> Option<i64> {
    state
        .get(&["medal", "medals", medal_id])
        .and_then(|value| value.get("val").cloned())
        .and_then(|val| val.as_array().and_then(|items| items.first().cloned()))
        .and_then(|first| first.as_array().and_then(|pair| pair.get(1).cloned()))
        .and_then(|value| value.as_i64())
        .filter(|value| *value > 0)
}

/// 存档条目里的当前进度（`val[0][0]`）。
fn saved_progress(state: &mut PlayerState, medal_id: &str) -> i64 {
    state
        .get(&["medal", "medals", medal_id])
        .and_then(|value| value.get("val").cloned())
        .and_then(|val| val.as_array().and_then(|items| items.first().cloned()))
        .and_then(|first| first.as_array().and_then(|pair| pair.first().cloned()))
        .and_then(|value| value.as_i64())
        .unwrap_or(0)
        .max(0)
}

pub fn refresh_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<MedalRefresh, RuleError> {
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
) -> Result<MedalRefresh, RuleError> {
    let defs = medal_defs(pkg, now);
    refresh_with_defs(state, pkg, now, MedalScope::All, &defs, Some(cached))
}

fn refresh_medals_inner(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    scope: MedalScope<'_>,
) -> Result<MedalRefresh, RuleError> {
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
) -> Result<MedalRefresh, RuleError> {
    let mut out = MedalRefresh::default();
    // 只有全量刷新可以消费其他事件留下的 pending。
    let mut newly_finished: HashSet<String> = if scope.is_full() {
        pending_finished(state)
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
        freeze_baselines(state, defs, &consumption)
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
        themes: None,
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
        let Some(derived) = derived else {
            continue;
        };
        apply_derived(state, now, def, entry, derived, &mut newly_finished, &mut out)?;
    }

    finish_refresh(state, defs, now, newly_finished, scope.is_full(), out)
}

impl activity_medals::ActivityMedals for PlayerState {
    fn settle_activity_medals(
        &mut self,
        pkg: &Package,
        now: i64,
        scope: activity_medals::ActivityScope<'_>,
    ) -> Result<Vec<String>, RuleError> {
        Ok(refresh_medals_inner(self, pkg, now, MedalScope::Activity(scope))?.finished_ids)
    }

    fn record_rebuild_clear(&mut self, pkg: &Package, now: i64, id: &str) -> Result<(), RuleError> {
        counters::record_rebuild_clear(self, pkg, now, id)
    }

    fn settle_ungrouped_medals(
        &mut self,
        pkg: &Package,
        now: i64,
        id: &str,
    ) -> Result<Vec<String>, RuleError> {
        settle_ungrouped_activity_medals(self, pkg, now, id)
    }

    fn settle_challenge_medals(
        &mut self,
        pkg: &Package,
        now: i64,
        battle: activity_medals::Act42D0Battle<'_>,
    ) -> Result<Vec<String>, RuleError> {
        act42d0::settle_act42d0_medals(self, pkg, now, battle)
    }

    fn record_activity_battle_medals(
        &mut self,
        pkg: &Package,
        now: i64,
        started_at: i64,
        stats: &BattleMedalStats<'_>,
    ) -> Result<Vec<String>, RuleError> {
        Ok(record_battle_stats(self, pkg, now, started_at, stats)?.achieved)
    }

    fn record_car_accessory(
        &mut self,
        package: &Package,
        now: i64,
        accessory: &str,
    ) -> Result<(), RuleError> {
        if activity_medals::car_accessory_edition(package, now).is_none() {
            return Ok(());
        }
        let defs = medal_defs(package, now);
        let mut finished = HashSet::new();
        for def in defs.iter() {
            let Some(target) = activity_medals::car_accessory_target(def, accessory) else {
                continue;
            };
            let id = &def.id;
            if self
                .get_i64(&["medal", "medals", id, "fts"])
                .is_some_and(|v| v > 0)
            {
                continue;
            }
            let before = self
                .get(&["medal", "medals", id, "val"])
                .and_then(|value| value[0][0].as_i64())
                .unwrap_or_default()
                .max(0);
            let after = before.saturating_add(1);
            ensure_medal_entry(self, id)?;
            self.set_value(&["medal", "medals", id, "val"], json!([[after, target]]))?;
            if after >= target {
                self.set_i64(&["medal", "medals", id, "fts"], now)?;
                finished.insert(id.clone());
            }
        }
        let mut events: Vec<_> = finished.iter().cloned().collect();
        events.extend(settle_collection_defs(self, &defs, now, finished)?);
        if !events.is_empty() {
            mark_pending_finished(self, &events);
        }
        Ok(())
    }
}
