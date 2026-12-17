//! 勋章进度与达成结算。可从存档推导的进度在同步时回算，单场战报和限时通关由事件结算。
//! 累计事件用冻结的存档基线加 `dnExt.medal.counters` 增量，避免重复计算历史进度。
//!
//! 进度型勋章的 `val` 为 `[[进度, 目标]]`，目标优先沿用存档中的合法 Int32 值，
//! 缺失时从 `unlockParam` 推导。标记型勋章只写完成时间 `fts`。
//! 集齐章仅由前置章首次达成触发，延迟处理见 [`mark_pending_finished`]。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;
use super::str_list;

mod act38side;
mod act42d0;
mod act44side;
mod act46side;
mod activity_consumption;
mod autochess_season;
mod autochess_verify1;
mod battle;
mod edition_params;
mod conditions;
mod counters;
mod definitions;
mod progress;
mod sandbox;
mod scope;
mod snapshot;

use snapshot::{
    claimed_missions, crisis_v2_permanent_maps, CrisisV1Season, CrisisV2Season,
    load_campaign_kills, load_char_stories, load_crisis_points, load_crisis_v1, load_crisis_v2,
    load_item_times, load_no_mistake, load_rlv2, load_stages, load_story_groups,
    load_tower_best, load_tower_levels, rlv2_bp_level, Rlv2Theme,
};
use counters::{
    baseline_keys, bump_counter, counter_key, counter_progress, counter_value, freeze_baselines,
};
pub(crate) use counters::{
    record_full_potential_overflow, record_rebuild_clear, record_rlv2_weather_clear,
    record_sandbox_v2, record_sandbox_v2_catch,
};
pub use counters::{
    record_activity_coin, record_checkin, record_crisis_assist, record_manufacture,
    record_recruit, record_recycle, record_workshop_group, workshop_group_progress,
};
use conditions::evaluate;
use progress::evaluate_progress;
use sandbox::sandbox_progress;
pub use scope::{
    settle_activity_coin_medals, settle_crisis_v1_medals, settle_crisis_v2_medals,
    settle_event_counter_medals, settle_siracusano_medals, settle_story_group_medals,
};
pub(crate) use scope::{
    settle_act13side_medals, settle_act19side_medals, settle_act32side_recruitment_medal,
    settle_act44side_mission_medals, settle_act45side_character_medal,
    settle_act46side_mission_medals, settle_act55side_mission_medals,
    settle_activity_medal_group, settle_arkodc_medals, settle_carving_medals,
    settle_casimir_progress_medals, settle_deepsea_medals, settle_dossoles_medals,
    settle_firework_medals, settle_gunsmith_medals, settle_informant_medals,
    settle_lone_trail_medals, settle_multiplay_v3_medals, settle_newspaper_medals,
    settle_recal_rune_stage_medals, settle_rl02_medals, settle_rl04_medals,
    settle_rl06_ending_medals, settle_sandbox_v2_medals, settle_tuning_medals,
    settle_ungrouped_activity_medals, settle_volcano_medals, settle_wolumonde_medals,
};
use scope::MedalScope;
use definitions::{
    act19side_original_params, ideal_city_original_params, medal_defs, MedalActivity, MedalDef,
    MedalDefs, SavedMedal, siracusano_original_params, StageList, story_ids,
    tuning_original_params, volcano_original_params, wolumonde_original_params,
};

pub use battle::{
    record_battle_stats, BattleMedalOutcome, BattleMedalStats,
};
pub(crate) use battle::stat_number;

pub(crate) use act42d0::{settle_act42d0_claim_medals, settle_act42d0_medals};
pub(crate) use autochess_season::{
    record_autochess_perm_medals, record_autochess_perm_objectives, record_autochess_perm_spend,
    record_autochess_season_medals, AutoChessPermMedals,
};
pub(crate) use autochess_verify1::record_autochess_verify1_medals;

const MEDAL_TABLE: &str = "medal_table";
const MEDAL_CONTAINER: &str = "MedalList";
const CHARACTER_TABLE: &str = "character_table";
const CHARACTER_CONTAINER: &str = "Characters";
/// 剿灭作战满击杀数（官方各剿灭图敌人总数都是 400，PRTS「剿灭作战」）。
const CAMPAIGN_FULL_KILLS: i64 = 400;
const TOWER_TABLE: &str = "climb_tower_table";
const TOWER_CONTAINER: &str = "Towers";
/// 活动表：`activity_table.BasicInfo.<activityId>` 带 `StartTime` / `EndTime`，
/// 用于判定活动关卡章是否处在活动期间（官服活动章只在活动期按通关事件累加）。
const ACTIVITY_TABLE: &str = "activity_table";
const ACTIVITY_BASIC_INFO: &str = "BasicInfo";
/// 活动表根类（读 `ZoneToActivity` 映射需要根记录）。
const ACTIVITY_CLASS: &str = "clz_Torappu_ActivityTable";
/// 区域 → 活动 id 映射（`activity_table.ZoneToActivity`，dict<string,string>）。
const ACTIVITY_ZONE_MAP: &str = "ZoneToActivity";
const ARKODC_VAR_MEDAL: &str = "ArkodcVarSeqAtLeast";
/// 关卡表（取 `Stages[stageId].ZoneId` 反查活动）。
const STAGE_TABLE: &str = "stage_table";
const STAGE_CONTAINER: &str = "Stages";
/// 事件侧点亮集合（`dnExt.medal.pendingFinished`）：battleFinish / 干员密录等直写 `fts`
/// 的路径把新达成 id 记在这里，下一轮 `refresh_medals` 并入 `newly_finished` 后清空，
/// 供集齐章（空 Template + PreMedalIdList）在「前置章达成事件」上结算。
const PENDING_FINISHED_PATH: &[&str] = &["medal", "pendingFinished"];

#[derive(Debug, Clone, Default)]
pub struct MedalRefresh {
    /// 进度被改写（或首次点 fts）的勋章数。
    pub updated: usize,
    /// 本轮新达成的勋章数。
    pub finished: usize,
    /// 本轮首次点亮、且内容包里带非空 MedalRewardGroup 的勋章 id（syncData 据此推 medalFinish）。
    ///
    /// 这是本仓沿用的保守推送范围；客户端可消费任意勋章 id 的 medalFinish，
    /// 官服完整推送时机尚未抓包确认，见 docs/research/medal-finish-push-spec.md。
    pub finished_ids: Vec<String>,
    /// 定向结算中首次点亮的所有勋章 id。
    event_finished: Vec<String>,
}

fn param_num(param: &[String], index: usize, default: i64) -> i64 {
    param
        .get(index)
        .and_then(|raw| raw.trim().parse::<i64>().ok())
        .unwrap_or(default)
}

fn split_stat_list(text: &str) -> Vec<String> {
    text.split(';')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

/// 关卡清单首段的所属活动 id（`act34side_01;act34side_ex01` → `act34side`）。
fn stage_spec_activity(spec: &str) -> String {
    let first = spec
        .split(';')
        .map(str::trim)
        .find(|item| !item.is_empty())
        .unwrap_or("");
    let base = first.split('#').next().unwrap_or(first);
    base.rsplit_once('_')
        .map(|(prefix, _)| prefix.to_string())
        .unwrap_or_default()
}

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
}

/// 事件直接写入 `fts` 后，下一次刷新无法识别首次达成，需保留事件供集齐章结算。
pub fn mark_pending_finished(state: &mut PlayerState, medal_ids: &[String]) {
    if medal_ids.is_empty() {
        return;
    }
    let mut current: Vec<String> = match crate::ext::ext_get(state, PENDING_FINISHED_PATH) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|value| value.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    };
    let mut changed = false;
    for id in medal_ids {
        if !current.iter().any(|known| known == id) {
            current.push(id.clone());
            changed = true;
        }
    }
    if changed {
        let _ = crate::ext::ext_set(state, PENDING_FINISHED_PATH, json!(current));
    }
}

/// 读事件侧点亮集合（不删除；刷新成功后再清空，失败时下一轮还能重试）。
fn pending_finished(state: &mut PlayerState) -> HashSet<String> {
    let mut out = HashSet::new();
    if let Some(Value::Array(items)) = crate::ext::ext_get(state, PENDING_FINISHED_PATH) {
        for item in items {
            if let Some(id) = item.as_str() {
                out.insert(id.to_string());
            }
        }
    }
    out
}

fn clear_pending_finished(state: &mut PlayerState) {
    let _ = crate::ext::ext_remove(state, PENDING_FINISHED_PATH);
}

/// 关卡 id 所属活动 id：去掉 `#f#`（突袭）后缀，按 `_` 前缀截断且前缀以 `act` 开头。
fn stage_activity_id(stage_id: &str) -> Option<&str> {
    let base = stage_id.split('#').next().unwrap_or(stage_id);
    let (prefix, _) = base.rsplit_once('_')?;
    if prefix.starts_with("act") {
        Some(prefix)
    } else {
        None
    }
}

/// 当前时刻是否在活动窗口内（0/缺失表示该侧不限）。
fn in_activity_window(window: (i64, i64), now: i64) -> bool {
    let (start, end) = window;
    (start <= 0 || now >= start) && (end <= 0 || now <= end)
}

struct ZoneActivities(HashMap<String, Option<String>>);

impl ZoneActivities {
    fn load(pkg: &Package) -> Self {
        let mut zones = HashMap::new();
        if let Some(list) = pkg.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
            .and_then(|root| root.list(ACTIVITY_ZONE_MAP))
        {
            for index in 0..list.len() {
                let Some(entry) = list.table(index) else { continue };
                let Some(zone) = entry.str("Key") else { continue };
                // 与顺序查找一致，首条映射即使缺少 Value 也不能回退到后续重复键。
                zones.entry(zone.to_owned()).or_insert_with(|| entry.str("Value").map(str::to_owned));
            }
        }
        Self(zones)
    }
}

/// 关卡所属原活动：复刻仍使用原关卡 id，优先读该 id 对应的活动，缺失时走区域映射。
fn stage_activity<'a>(pkg: &'a Package, stage_id: &str) -> Option<dtnext_data::Record<'a>> {
    if let Some(id) = stage_activity_id(stage_id) {
        if let Some(activity) = pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id) {
            return Some(activity);
        }
    }
    let stage = pkg.record(STAGE_TABLE, STAGE_CONTAINER, stage_id)?;
    let zone = stage.str("ZoneId")?;
    let zones = pkg.cached_projection(|| ZoneActivities::load(pkg));
    pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, zones.0.get(zone)?.as_deref()?)
}

fn calendar_day(ts: i64) -> i64 {
    (ts.saturating_add(8 * 3600)).div_euclid(86400)
}

fn join_game_days(register_ts: i64, now: i64) -> i64 {
    // 官服 joingame_01 至 05 的完成时间均符合 UTC+8 日历日差，苏醒当天计为第 1 天。
    (calendar_day(now) - calendar_day(register_ts) + 1).max(0)
}

fn activity_template_shop<'a>(pkg: &'a Package, activity_id: &str) -> Option<&'a str> {
    pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id)?
        .str("TemplateShopId")
        .filter(|shop| !shop.is_empty())
}

/// 把进度条型回算结果摊平成 (进度, 目标)（`evaluate_progress` 的返回形状）。
fn progress_pair(derived: Derived) -> Option<(i64, i64)> {
    match derived {
        Derived::Progress { progress, target } => Some((progress, target)),
        Derived::Flag(_) => None,
    }
}

/// 单个模板的回算结果：带进度条的模板写 `val`，只有达成标记的模板（Flag）只点 `fts`。
#[derive(Clone, Copy)]
enum Derived {
    Progress { progress: i64, target: i64 },
    Flag(bool),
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

fn entry_done(state: &mut PlayerState, medal_id: &str) -> bool {
    let Some(Value::Object(entry)) = state.get(&["medal", "medals", medal_id]) else {
        return false;
    };
    if entry.get("fts").and_then(Value::as_i64).unwrap_or(-1) > 0 {
        return true;
    }
    let Some(Value::Array(val)) = entry.get("val") else {
        return false;
    };
    let Some(Value::Array(first)) = val.first() else {
        return false;
    };
    match (
        first.first().and_then(Value::as_i64),
        first.get(1).and_then(Value::as_i64),
    ) {
        (Some(progress), Some(target)) => target > 0 && progress >= target,
        _ => false,
    }
}

/// 存档里还没有这条勋章时，按官方条目形状建一条空条目（val 空、未达成）。
fn ensure_medal_entry(state: &mut PlayerState, medal_id: &str) -> Result<(), RuleError> {
    if state.contains(&["medal", "medals", medal_id]) {
        return Ok(());
    }
    state.set_value(
        &["medal", "medals", medal_id],
        json!({ "id": medal_id, "val": [], "fts": -1, "rts": -1 }),
    )?;
    Ok(())
}

fn note_finished(out: &mut MedalRefresh, def: &MedalDef) {
    if def.has_reward_group {
        out.finished_ids.push(def.id.clone());
    }
}

/// 仅由新达成的前置章触发，迭代至嵌套的集齐章全部结算。
/// 延迟处理仍沿用最后一枚前置章的完成时间。
pub fn settle_collection_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    finished_ids: &[String],
) -> Result<Vec<String>, RuleError> {
    let defs = medal_defs(pkg, now);
    let seeds = finished_ids.iter().cloned().collect();
    settle_collection_defs(state, &defs, now, seeds)
}

fn settle_collection_defs(
    state: &mut PlayerState,
    defs: &[MedalDef],
    now: i64,
    mut newly_finished: HashSet<String>,
) -> Result<Vec<String>, RuleError> {
    let mut finished = Vec::new();
    if newly_finished.is_empty() {
        return Ok(finished);
    }
    loop {
        let mut lit_any = false;
        for def in defs.iter().filter(|def| def.template.is_empty()) {
            if def.pre.is_empty()
                || entry_done(state, &def.id)
                || !def.pre.iter().any(|id| newly_finished.contains(id))
                || !def.pre.iter().all(|id| entry_done(state, id))
            {
                continue;
            }
            let finished_ts = def
                .pre
                .iter()
                .filter_map(|id| state.get_i64(&["medal", "medals", id, "fts"]))
                .filter(|ts| *ts > 0)
                .max()
                .unwrap_or(now);
            ensure_medal_entry(state, &def.id)?;
            state.set_i64(&["medal", "medals", &def.id, "fts"], finished_ts)?;
            newly_finished.insert(def.id.clone());
            finished.push(def.id.clone());
            lit_any = true;
        }
        if !lit_any {
            return Ok(finished);
        }
    }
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
        let progress = state.object_stamp(&[crate::ext::EXT, "rlv2"]);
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
    };

    let wolumonde_edition = crate::act11d0::edition_at(pkg, now, true);
    let casimir_open = crate::act13d5::edition_at(pkg, now, true).is_some();
    let ideal_city_edition = crate::act20side::reward_id(pkg, now);
    let act19side_edition = crate::act19side::edition_at(pkg, now, true);
    let siracusano_edition = crate::act21side::edition_at(pkg, now, true);
    let lone_trail_edition = crate::act25side::content::edition_at(pkg, now, true);
    let volcano_edition = crate::act27side::reward_edition(pkg, now);
    let tuning_edition = crate::mission::act29side_reward_edition(pkg, now);
    let firework_edition = crate::act38side::edition_at(pkg, now, true);
    let gunsmith_edition = crate::act42side::content::edition_at(pkg, now, true);
    let ruin_edition = crate::act44side::edition_at(pkg, now, true);
    let snow_edition = crate::act46side::edition_at(pkg, now, true);
    let saved = if scope.is_full() { defs.saved_entries(state) } else { Vec::new() };
    for (index, def) in defs.iter().enumerate() {
        let entry = saved.get(index).copied();
        if def.template.is_empty() || entry == Some(SavedMedal::Finished)
            || !scope.includes(pkg, def, &consumption)
        {
            continue;
        }
        let medal_id = &def.id;
        if !casimir_open && def.activity == MedalActivity::Casimir {
            continue;
        }
        let template = def.template.as_str();
        let wolumonde = def.activity == MedalActivity::Wolumonde;
        let ideal_city = def.activity == MedalActivity::IdealCity;
        let act19side = def.activity == MedalActivity::Act19side;
        let siracusano = def.activity == MedalActivity::Siracusano;
        let tuning = def.activity == MedalActivity::Tuning;
        let volcano = def.activity == MedalActivity::Volcano;
        let lone_trail = def.activity == MedalActivity::LoneTrail;
        let firework = def.activity == MedalActivity::Firework;
        let gunsmith = def.activity == MedalActivity::Gunsmith;
        let ruin = def.activity == MedalActivity::Ruin;
        let snow = def.activity == MedalActivity::Snow;
        let halfidle = def.activity == MedalActivity::Halfidle;
        let autochess_objectives = def.activity == MedalActivity::AutochessObjectives;
        if (wolumonde && wolumonde_edition.is_none())
            || (ideal_city && ideal_city_edition.is_none())
            || (act19side && (act19side_edition.is_none() || !crate::act19side::entered(state)))
            || (siracusano && siracusano_edition.is_none())
            || (lone_trail && lone_trail_edition.is_none())
            || (volcano && volcano_edition.is_none())
            || (tuning && tuning_edition.is_none())
            || (firework && firework_edition.is_none())
            || (gunsmith && gunsmith_edition.is_none())
            || (ruin && ruin_edition.is_none())
            || (snow && snow_edition.is_none())
        {
            continue;
        }
        let params = if volcano && volcano_edition == Some(crate::act27side::ORIGINAL) {
            volcano_original_params(pkg, def)
        } else if siracusano && siracusano_edition == Some(crate::act21side::ORIGINAL) {
            siracusano_original_params(pkg, def)
        } else if wolumonde && wolumonde_edition == Some(crate::act11d0::ORIGINAL) {
            wolumonde_original_params(def)
        } else if act19side && act19side_edition == Some(crate::act19side::ORIGINAL) {
            act19side_original_params(pkg, def)
        } else if ideal_city && ideal_city_edition == Some(crate::act20side::ORIGINAL) {
            ideal_city_original_params(pkg, def)
        } else if tuning && tuning_edition == Some(crate::act29side::ORIGINAL) {
            tuning_original_params(pkg, def)
        } else {
            None
        };
        let param = params.as_deref().unwrap_or(&def.params);
        let dossoles = def.activity == MedalActivity::Dossoles;
        // 活动专用规则回退到通用模板时同样复用干员快照，期次覆盖参数时独立回算。
        let evaluate_default = |ctx: &mut Ctx, state: &mut PlayerState| {
            if let (Some(roster), Some(slot), None) = (roster, def.roster_slot, &params) {
                *roster.values[slot].get_or_init(|| evaluate(pkg, ctx, state, def, param, now))
            } else {
                evaluate(pkg, ctx, state, def, param, now)
            }
        };
        let policy = if template == "ActivityCoinCost" { consumption.get(def) } else { None };
        let derived = if let Some(policy) = policy {
            let baseline = ctx.baselines.get(policy.baseline_key()).copied().unwrap_or(0);
            policy.evaluate(pkg, state, baseline, now, |state| {
                evaluate(pkg, &mut ctx, state, def, param, now)
            })
        } else if dossoles {
            let Some(edition) = crate::act12side::medal_edition(pkg, now) else {
                continue;
            };
            match medal_id.as_str() {
                "medal_activity_12side_03" | "medal_activity_12side_04"
                | "medal_activity_12side_11" | "medal_activity_12side_12" => {
                    crate::act12side::medal_progress(state, pkg, edition, medal_id, param, &ctx.claimed)
                        .map(|(progress, target)| Derived::Progress { progress, target })
                }
                "medal_activity_12side_05" if crate::act12side::original_edition(edition) => {
                    let spent = counter_value(state, "ActivityCoinCost|shop_act12side");
                    Some(Derived::Progress { progress: spent, target: 10_000 })
                }
                "medal_activity_12side_06" | "medal_activity_12side_07" | "medal_activity_12side_08"
                | "medal_activity_12side_09" | "medal_activity_12side_10"
                    if crate::act12side::active_id(pkg, now).is_none() => None,
                _ => evaluate_default(&mut ctx, state),
            }
        } else {
            evaluate_default(&mut ctx, state)
        };
        let Some(derived) = derived else {
            continue;
        };
        let current = match entry {
            Some(SavedMedal::Missing) => None,
            _ => state.object_row(&["medal", "medals", medal_id.as_str()]),
        };
        // 官服勋章达成后冻结进度，包括 66/30 等超额值。
        if current.as_ref().and_then(|row| row.get_i64("fts")).is_some_and(|fts| fts > 0) {
            continue;
        }
        match derived {
            Derived::Flag(done) => {
                if done {
                    ensure_medal_entry(state, medal_id)?;
                    state.set_i64(&["medal", "medals", medal_id.as_str(), "fts"], now)?;
                    newly_finished.insert(medal_id.clone());
                    out.updated += 1;
                    out.finished += 1;
                    note_finished(&mut out, def);
                }
            }
            Derived::Progress {
                progress,
                target: derived_target,
            } => {
                let val = current.as_ref().and_then(|row| row.get_value("val"));
                let pair = val.as_ref()
                    .and_then(Value::as_array)
                    .and_then(|val| val.first())
                    .and_then(Value::as_array);
                let existing_target = pair.and_then(|first| first.get(1)).and_then(Value::as_i64);
                let target = match existing_target {
                    Some(value)
                        if value > 0
                            && !wolumonde
                            && !dossoles
                            && !matches!(
                                medal_id.as_str(),
                                "medal_activity_13d5_02" | "medal_activity_13d5_10"
                            )
                            && !matches!(medal_id.as_str(), "medal_activity_13side_04" | "medal_activity_13side_06")
                            && !ideal_city
                            && !act19side
                            && !siracusano
                            && !lone_trail
                            && !volcano
                            && !tuning
                            && !firework
                            && !gunsmith
                            && !ruin
                            && !snow
                            && !halfidle
                            && template != crate::act44side::MEDAL_TEMPLATE
                            && template != crate::football::MEDAL_TEMPLATE => value,
                    _ => derived_target,
                };
                if target <= 0 {
                    continue;
                }
                let current_progress = pair.and_then(|first| first.first()).and_then(Value::as_i64);
                // 独立期次的任务按本期重新计算，其余进度保留历史最高值。
                let saved_progress = current_progress.unwrap_or(0).max(0);
                let progress = if (wolumonde || ideal_city || siracusano || lone_trail || volcano || tuning || firework || ruin || snow)
                    && template == "MissionCompleteSome"
                    || snow && matches!(template, "ActivityCoinCost" | crate::act46side::MEDAL_TEMPLATE)
                    || (siracusano || lone_trail || tuning) && template == "ActivityCoinCost"
                    || act19side && matches!(template, "MissionCompleteSome" | "ActivityCoinCost")
                    || gunsmith && matches!(template, "MissionCompleteSome" | "ActivityCoinCost" | crate::act42side::MEDAL_TEMPLATE)
                {
                    progress.max(0)
                } else {
                    progress.max(0).max(saved_progress)
                };
                // 首次同步不补零进度条目，仅为明确支持的模板写入未达标进度。
                if current.is_none()
                    && progress < target
                    && (progress == 0 || (!firework && !wolumonde && !dossoles && !ideal_city && !siracusano && !lone_trail && !volcano && !tuning && !ruin && !act19side && !snow && !halfidle
                        && !autochess_objectives
                        && template != crate::football::MEDAL_TEMPLATE))
                {
                    continue;
                }
                ensure_medal_entry(state, medal_id)?;
                if current_progress != Some(progress) || existing_target != Some(target) {
                    state.set_value(
                        &["medal", "medals", medal_id.as_str(), "val"],
                        json!([[progress, target]]),
                    )?;
                    out.updated += 1;
                }
                if progress >= target {
                    state.set_i64(&["medal", "medals", medal_id.as_str(), "fts"], now)?;
                    newly_finished.insert(medal_id.clone());
                    out.updated += 1;
                    out.finished += 1;
                    note_finished(&mut out, def);
                }
            }
        }
    }

    // 不补发仅有历史前置的集齐章，见官服 stage_complete_02（docs/research/activity-medal-spec.md §2.3/§5）。
    let mut event_finished: Vec<String> = if !scope.is_full() {
        newly_finished.iter().cloned().collect()
    } else {
        Vec::new()
    };
    for id in settle_collection_defs(state, defs, now, newly_finished)? {
        if !scope.is_full() {
            event_finished.push(id.clone());
        }
        out.updated += 1;
        out.finished += 1;
        if let Some(def) = defs.iter().find(|def| def.id == id) {
            note_finished(&mut out, def);
        }
    }
    // 结算成功后再清除 pending，失败时保留供重试。
    if scope.is_full() {
        clear_pending_finished(state);
    } else if !event_finished.is_empty() {
        event_finished.sort();
        event_finished.dedup();
        mark_pending_finished(state, &event_finished);
        out.event_finished = event_finished;
    }
    Ok(out)
}

pub(crate) fn record_car_accessory(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    accessory: &str,
) -> Result<(), RuleError> {
    if crate::act20side::reward_id(package, now).is_none() {
        return Ok(());
    }
    let defs = medal_defs(package, now);
    let mut finished = HashSet::new();
    for def in defs.iter().filter(|def| def.template == "GainCarAccessories") {
        if !def.params.first().is_some_and(|ids| ids.split(';').any(|id| id == accessory)) {
            continue;
        }
        let target = param_num(&def.params, 1, 0);
        let id = &def.id;
        if target <= 0 || state.get_i64(&["medal", "medals", id, "fts"]).is_some_and(|v| v > 0) {
            continue;
        }
        let before = state.get(&["medal", "medals", id, "val"])
            .and_then(|value| value[0][0].as_i64())
            .unwrap_or_default().max(0);
        let after = before.saturating_add(1);
        ensure_medal_entry(state, id)?;
        state.set_value(&["medal", "medals", id, "val"], json!([[after, target]]))?;
        if after >= target {
            state.set_i64(&["medal", "medals", id, "fts"], now)?;
            finished.insert(id.clone());
        }
    }
    let mut events: Vec<_> = finished.iter().cloned().collect();
    events.extend(settle_collection_defs(state, &defs, now, finished)?);
    if !events.is_empty() {
        mark_pending_finished(state, &events);
    }
    Ok(())
}
