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

fn load_stages(state: &mut PlayerState) -> HashMap<Arc<str>, i64> {
    let Some(rows) = state.object_rows(&["dungeon", "stages"]) else {
        return HashMap::new();
    };
    rows.map(|(id, row)| (Arc::clone(id), row.get_i64("state").unwrap_or(0))).collect()
}

fn load_campaign_kills(state: &mut PlayerState) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    let Some(Value::Object(map)) = state.get(&["campaignsV2", "instances"]) else {
        return out;
    };
    for (camp_id, entry) in map {
        out.insert(
            camp_id,
            entry.get("maxKills").and_then(Value::as_i64).unwrap_or(0),
        );
    }
    out
}

/// 已解锁的干员密录：`troop.addon.<charId>.story.<storyId>.fts > 0`。
fn load_char_stories(state: &mut PlayerState) -> HashMap<String, HashSet<Arc<str>>> {
    let mut out = HashMap::new();
    let Some(char_ids) = state.object_keys(&["troop", "addon"]) else {
        return out;
    };
    for char_id in char_ids {
        let Some(rows) = state.object_rows(&["troop", "addon", &char_id, "story"]) else {
            continue;
        };
        let unlocked: HashSet<_> = rows
            .filter(|(_, row)| row.get_i64("fts").unwrap_or(-1) > 0)
            .map(|(id, _)| Arc::clone(id))
            .collect();
        if !unlocked.is_empty() {
            out.insert(char_id, unlocked);
        }
    }
    out
}

/// 已解锁剧情 id：`storyreview.groups.<group>.stories[].id`，同一剧情只计一次。
fn load_story_groups(state: &mut PlayerState) -> HashMap<String, HashSet<String>> {
    let mut out = HashMap::new();
    let Some(groups) = state.object_keys(&["storyreview", "groups"]) else {
        return out;
    };
    for group in groups {
        let ids = match state.get(&["storyreview", "groups", group.as_str(), "stories"]) {
            Some(Value::Array(stories)) => stories
                .into_iter()
                .filter_map(|story| story.get("id").and_then(Value::as_str).map(str::to_string))
                .collect(),
            _ => HashSet::new(),
        };
        out.insert(group, ids);
    }
    out
}

/// 限时获得类勋章所需的物品获得时间。
fn load_item_times(state: &mut PlayerState) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    if let Some(Value::Object(map)) = state.get(&["skin", "skinTs"]) {
        for (id, value) in map {
            if let Some(ts) = value.as_i64() {
                out.insert(id, ts);
            }
        }
    }
    if let Some(Value::Object(map)) = state.get(&["background", "bgs"]) {
        for (id, entry) in map {
            if let Some(ts) = entry.get("unlock").and_then(Value::as_i64) {
                out.insert(id, ts);
            }
        }
    }
    if let Some(Value::Object(map)) = state.get(&["homeTheme", "themes"]) {
        for (id, entry) in map {
            if let Some(ts) = entry.get("unlock").and_then(Value::as_i64) {
                out.insert(id, ts);
            }
        }
    }
    if let Some(Value::Object(map)) = state.get(&["avatar", "avatar_icon"]) {
        for (id, entry) in map {
            if let Some(ts) = entry.get("ts").and_then(Value::as_i64) {
                out.insert(id, ts);
            }
        }
    }
    if let Some(Value::Object(map)) = state.get(&["building", "solution", "furnitureTs"]) {
        for (id, value) in map {
            if let Some(ts) = value.as_i64() {
                out.insert(id, ts);
            }
        }
    }
    out
}

/// 危机合约各赛季的分数：`crisis.season.<season>.{permanent,temporary}.point`。
fn load_crisis_points(state: &mut PlayerState) -> HashMap<String, (i64, i64)> {
    let mut out = HashMap::new();
    let Some(Value::Object(map)) = state.get(&["crisis", "season"]) else {
        return out;
    };
    for (season_id, entry) in map {
        let permanent = entry
            .get("permanent")
            .and_then(|value| value.get("point"))
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        let temporary = entry
            .get("temporary")
            .and_then(|value| value.get("point"))
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        out.insert(season_id, (permanent, temporary));
    }
    out
}

/// 集成战略（rlv2）一个主题里本仓需要回算的部分。
#[derive(Default)]
struct Rlv2Theme {
    /// `record.stageCnt` 各关通关次数合计（Rlv2PassNode）。
    stage_sum: i64,
    /// `record.endingCnt` 常规/实践者列表两模式下已达成结局 id 的去重并集（Rlv2EndingCollect）。
    ending_modes: HashSet<String>,
    ending_grade: HashMap<String, i64>,
    /// `collect.relic` 里 state == 2（已收藏）的收藏品数（Rlv2CollectRelic）。
    relics_owned: i64,
    /// `monthTeam.reward` 的委托报酬键数（Rlv2GetTeamReward）。
    team_rewards: i64,
    /// `bp.point` 源流堆栈累积点数（Rlv2BpLevel；等级由内容表 milestones 阈值换算）。
    bp_point: i64,
}

/// 集成战略各主题快照：`rlv2.outer.<theme>.*`（官方 PlayerRlv2Outer 的只读回算）。
fn load_rlv2(state: &mut PlayerState) -> HashMap<String, Rlv2Theme> {
    let mut out = HashMap::new();
    let Some(themes) = state.object_keys(&["rlv2", "outer"]) else {
        return out;
    };
    for theme in themes {
        let mut row = Rlv2Theme::default();
        if let Some(counts) = state.object_rows(&["rlv2", "outer", &theme, "record", "stageCnt"]) {
            row.stage_sum = counts.filter_map(|(_, value)| value.as_i64()).sum();
        }
        for mode in ["NORMAL", "MONTH_TEAM"] {
            if let Some(ids) = state.object_keys(&["rlv2", "outer", &theme, "record", "endingCnt", mode]) {
                row.ending_modes.extend(ids);
            }
        }
        // 结局等级沿用各主题的判定，只展开它们读取的 record。
        let mut entry = Value::Null;
        if matches!(theme.as_str(), "rogue_2" | "rogue_4" | "rogue_6") {
            entry["record"] = state.get(&["rlv2", "outer", &theme, "record"]).unwrap_or_default();
        }
        if theme == "rogue_4" {
            if let Some(grade) = crate::rlv2::sarkaz::progress::best_normal_grade(&entry) {
                row.ending_grade.insert("NORMAL".into(), grade);
            }
        }
        if theme == "rogue_2" {
            if let Some(grade) = crate::rlv2::caerula::progress::best_normal_grade(&entry) {
                row.ending_grade.insert("NORMAL".into(), grade);
            }
        }
        if theme == "rogue_6" {
            for mode in ["NORMAL", "MONTH_TEAM"] {
                let endings = crate::rlv2::blackstream::progress::ending_clears(state, &entry, mode);
                if let Some(grade) = endings.values().map(|ending| ending.grade).max() {
                    row.ending_grade.insert(mode.into(), grade);
                }
                row.ending_modes.extend(endings.into_keys());
            }
        }
        if let Some(relics) = state.object_rows(&["rlv2", "outer", &theme, "collect", "relic"]) {
            row.relics_owned = relics
                .filter(|(_, item)| item.get_i64("state").or_else(|| item.as_i64()) == Some(2))
                .count() as i64;
        }
        row.team_rewards = state.object_len(&["rlv2", "outer", &theme, "monthTeam", "reward"])
            .unwrap_or(0) as i64;
        row.bp_point = state.get_i64(&["rlv2", "outer", &theme, "bp", "point"]).unwrap_or(0);
        out.insert(theme, row);
    }
    out
}

/// 源流堆栈点数 → 等级：`roguelike_topic_table.details.<theme>.milestones[].{level,tokenNum}`
/// 里 tokenNum 不超过该点数的最高 level（官服档校验：奖励键数 == 换算等级，155/170/155/140）。
fn rlv2_bp_level(pkg: &Package, theme: &str, point: i64) -> i64 {
    if point <= 0 {
        return 0;
    }
    let Some(detail) = pkg.record("roguelike_topic_table", "Details", theme) else {
        return 0;
    };
    let Some(milestones) = detail.list("Milestones") else {
        return 0;
    };
    let mut level = 0;
    for index in 0..milestones.len() {
        let Some(item) = milestones.table(index) else {
            continue;
        };
        let threshold = item.i64("TokenNum").unwrap_or(-1);
        let candidate = item.i64("Level").unwrap_or(-1);
        if threshold >= 0 && threshold <= point && candidate > level {
            level = candidate;
        }
    }
    level
}

/// 危机合约 V2 一个赛季里本仓需要回算的部分。
#[derive(Default, Clone)]
struct CrisisV2Season {
    /// 主测试地单局各维历史最高分（`permanent.scoreSingle`）。
    score_single: Vec<i64>,
    /// 主测试地最高总分那一局的完整分数组（`permanent.scoreTotal`）。
    score_total: Vec<i64>,
    /// 常驻地已达成（state ≥ 1）的挑战节点键 / 指标集键 / 奖励节点键。
    permanent_challenge: HashSet<String>,
    rune_pack: HashSet<String>,
    reward_done: HashSet<String>,
    /// 轮换地图 id → 该图历史最高各维分（`temporary.<mapId>.scoreTotal`）。
    temp_scores: HashMap<String, Vec<i64>>,
    /// 轮换地图 id → 已达成挑战节点键（`temporary.<mapId>.challenge`）。
    temp_challenge: HashMap<String, HashSet<String>>,
}

/// 危机合约 V1 一个赛季里本仓需要回算的部分。
#[derive(Default, Clone)]
struct CrisisV1Season {
    /// 已领取的常驻任务 id（`permanent.challenge.taskList.<id>.fts > 0`）。
    tasks_done: HashSet<String>,
    /// 永久词条 id → 已解锁等级（`permanent.rune`；0/1/2/3）。
    rune_levels: HashMap<String, i64>,
}

fn json_dims(value: Option<&Value>) -> Vec<i64> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| item.as_i64().unwrap_or(0))
                .collect()
        })
        .unwrap_or_default()
}

/// 节点类记录（值为数字或 `{state}`）里 state ≥ 1 的键集合。
fn collect_state_keys(entries: Option<&Value>) -> HashSet<String> {
    let mut out = HashSet::new();
    let Some(Value::Object(entries)) = entries else {
        return out;
    };
    for (key, value) in entries {
        let state = value
            .get("state")
            .and_then(Value::as_i64)
            .or_else(|| value.as_i64())
            .unwrap_or(0);
        if state >= 1 {
            out.insert(key.clone());
        }
    }
    out
}

/// 危机合约 V2 存档快照：赛季 id → 常驻地分数/节点、轮换地图分数/节点。
fn load_crisis_v2(state: &mut PlayerState) -> HashMap<String, CrisisV2Season> {
    let mut out = HashMap::new();
    let Some(Value::Object(seasons)) = state.get(&["crisisV2", "seasons"]) else {
        return out;
    };
    for (season_id, entry) in seasons {
        let permanent = entry.get("permanent");
        let mut season = CrisisV2Season {
            score_single: json_dims(permanent.and_then(|p| p.get("scoreSingle"))),
            score_total: json_dims(permanent.and_then(|p| p.get("scoreTotal"))),
            permanent_challenge: collect_state_keys(permanent.and_then(|p| p.get("challenge"))),
            rune_pack: collect_state_keys(permanent.and_then(|p| p.get("runePack"))),
            reward_done: collect_state_keys(permanent.and_then(|p| p.get("reward"))),
            ..Default::default()
        };
        // 只有最佳总分那一局时，它的任一维也可证明该维曾达成；反向不能把分维最高拼成单局。
        if season.score_single.is_empty() {
            season.score_single = json_dims(permanent.and_then(|p| p.get("scoreTotal")));
        }
        if let Some(Value::Object(temp)) = entry.get("temporary") {
            for (map_id, map) in temp {
                season
                    .temp_scores
                    .insert(map_id.clone(), json_dims(map.get("scoreTotal")));
                season
                    .temp_challenge
                    .insert(map_id.clone(), collect_state_keys(map.get("challenge")));
            }
        }
        out.insert(season_id, season);
    }
    out
}

/// 危机合约 V1 存档快照：赛季 id → 常驻任务领奖集合、永久词条状态。
fn load_crisis_v1(state: &mut PlayerState) -> HashMap<String, CrisisV1Season> {
    let mut out = HashMap::new();
    let Some(Value::Object(seasons)) = state.get(&["crisis", "season"]) else {
        return out;
    };
    for (season_id, entry) in seasons {
        let permanent = entry.get("permanent");
        let mut season = CrisisV1Season::default();
        // 任务与词条都挂在 permanent.challenge / permanent.rune 下（不是 season 顶层）。
        if let Some(Value::Object(tasks)) = permanent
            .and_then(|p| p.get("challenge"))
            .and_then(|c| c.get("taskList"))
        {
            for (task_id, task) in tasks {
                if task.get("rts").and_then(Value::as_i64).unwrap_or(-1) >= 0 {
                    season.tasks_done.insert(task_id.clone());
                }
            }
        }
        if let Some(Value::Object(runes)) = permanent.and_then(|p| p.get("rune")) {
            for (rune_id, level) in runes {
                season
                    .rune_levels
                    .insert(rune_id.clone(), level.as_i64().unwrap_or(0));
            }
        }
        out.insert(season_id, season);
    }
    out
}

/// V2 赛季 id → 主测试地地图 id：指标集（pack_）与奖励节点（reward_）只存在于主测试地，
/// 勋章节点清单里出现这两类键的节点前缀即该赛季的主测试地。
fn crisis_v2_permanent_maps(defs: &[MedalDef]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for def in defs {
        if def.template != "CrisisV2NodeSome" {
            continue;
        }
        let season_id = def.params.first().map(String::as_str).unwrap_or("");
        let nodes = def.params.get(1).map(String::as_str).unwrap_or("");
        if season_id.is_empty() || nodes.is_empty() {
            continue;
        }
        for node in nodes.split(';') {
            let Some((map_id, key)) = node.split_once('^') else {
                continue;
            };
            if key.starts_with("pack_") || key.starts_with("reward_") {
                out.entry(season_id.to_string())
                    .or_insert_with(|| map_id.to_string());
            }
        }
    }
    out
}

/// 内容包里每座塔的层数：(普通 Levels, 困难 HardLevels)。
fn load_tower_levels(pkg: &Package) -> HashMap<String, (i64, i64)> {
    let mut out = HashMap::new();
    let Some(tower_ids) = pkg.keys(TOWER_TABLE, TOWER_CONTAINER) else {
        return out;
    };
    for tower_id in tower_ids {
        let Some(record) = pkg.record(TOWER_TABLE, TOWER_CONTAINER, &tower_id) else {
            continue;
        };
        let normal = record
            .list("Levels")
            .map(|list| list.len() as i64)
            .unwrap_or(0);
        let hard = record
            .list("HardLevels")
            .map(|list| list.len() as i64)
            .unwrap_or(0);
        out.insert(tower_id, (normal, hard));
    }
    out
}

/// 存档里的每座塔进度：`tower.outer.towers.<id>.{best, hardBest}`。
fn load_tower_best(state: &mut PlayerState) -> HashMap<String, (i64, i64)> {
    let mut out = HashMap::new();
    let Some(Value::Object(map)) = state.get(&["tower", "outer", "towers"]) else {
        return out;
    };
    for (tower_id, entry) in map {
        let best = entry.get("best").and_then(Value::as_i64).unwrap_or(0);
        let hard_best = entry.get("hardBest").and_then(Value::as_i64).unwrap_or(0);
        out.insert(tower_id, (best, hard_best));
    }
    out
}

/// 已完成「无失误通关」的塔（`dnExt.tower.noMistake.<towerId>`；服务端专用分区）。
fn load_no_mistake(state: &mut PlayerState) -> HashSet<String> {
    let mut out = HashSet::new();
    let Some(Value::Object(map)) = crate::ext::ext_get(state, &["tower", "noMistake"]) else {
        return out;
    };
    for (tower_id, value) in map {
        if value.as_i64().unwrap_or(0) == 1 {
            out.insert(tower_id);
        }
    }
    out
}

fn claimed_missions(state: &mut PlayerState) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    let Some(buckets) = state.object_keys(&["mission", "missions"]) else {
        return out;
    };
    for bucket in buckets {
        let Some(rows) = state.object_rows(&["mission", "missions", bucket.as_str()]) else {
            continue;
        };
        for (id, row) in rows {
            if row.get_i64("state") == Some(3) {
                out.insert(id.to_string());
            }
        }
    }
    out
}

// —— 事件累计类模板的计数器（服务端专用分区 dnExt） ——

/// 事件累计类模板的计数器键：同一键的多个勋章共享同一累计量。
///
/// 键同时用于「存档基线」与「dnExt 计数器」，两者相加即真实累计值
/// （官方只在事件发生时累加，存档里只留最近写入的进度，因此基线取同族最高值）。
fn counter_key(template: &str, param: &[String]) -> Option<String> {
    match template {
        "RecruitCount"
        | "BuildingManufactureProductTimes"
        | "BuildingRecycleProductCount"
        | "TotalCheckinCount"
        | "FullPotentialOverflow" => Some(template.to_string()),
        "Sbv2BattleFinishWithChar" => {
            let topic = param.first().filter(|id| !id.is_empty())?;
            let char_id = param.get(1).filter(|id| !id.is_empty())?;
            Some(format!("{template}|{topic}|{char_id}"))
        }
        "Sbv2PassRiftCount" => {
            let topic = param.first().filter(|id| !id.is_empty())?;
            Some(format!("{template}|{topic}"))
        }
        "PermUpgrade" | "UseAlchemy" | "Rlv2Recruit" | "Rlv2PassZone" | "Rlv2FinishBattleWithSpecChar" | "Rlv2PassNode"
            if param.first().is_some_and(|theme| theme == "rogue_4") =>
        {
            Some(format!("{template}|rogue_4"))
        }
        "Rlv2KillWeather" => {
            let theme = param.first().filter(|id| !id.is_empty())?;
            Some(format!("{template}|{theme}"))
        }
        "BuildingWorkshopSynthesisGroupByID" => {
            // 保留旧存储键供分类/迁移识别；新求值只读已知去重配方集合。
            let group = param.get(1).map(String::as_str).unwrap_or("");
            if group.is_empty() {
                None
            } else {
                Some(format!("{template}|{group}"))
            }
        }
        "ActivityCoinCost" | crate::act46side::MEDAL_TEMPLATE => {
            let activity = param.first().map(String::as_str).unwrap_or("");
            let activity = if template == "ActivityCoinCost" && activity == crate::act13d5::ORIGINAL {
                crate::act13d5::RERUN
            } else {
                activity
            };
            if activity.is_empty() {
                None
            } else {
                Some(format!("{template}|{activity}"))
            }
        }
        "TotalSimpleTokenCount" => {
            // param = [活动 id, 战斗统计键, 目标计数, (排除关卡清单)]；同活动同统计键共享累计量。
            let activity = param.first().map(String::as_str).unwrap_or("");
            let stat = param.get(1).map(String::as_str).unwrap_or("");
            let activity = if act44side::is_battle_stat(activity, stat) {
                // 复用现行内容包已经使用的计数键，首开与复刻之间保留历史进度。
                crate::act44side::RERUN
            } else if act46side::is_battle_stat(activity, stat) {
                crate::act46side::RERUN
            } else {
                activity
            };
            if activity.is_empty() || stat.is_empty() {
                None
            } else {
                Some(format!("{template}|{activity}|{stat}"))
            }
        }
        "PassStageKilledTotal" => {
            // param = [通关门槛, 关卡清单, 敌人清单, 目标击杀数]；关卡清单首段即活动 id。
            let activity = stage_spec_activity(param.get(1).map(String::as_str).unwrap_or(""));
            if activity.is_empty() {
                None
            } else {
                Some(format!("{template}|{activity}"))
            }
        }
        "PassStageWithActiveTotal" => {
            // param = [通关门槛, 关卡清单, 装置键, 目标累计数]；关卡清单首段即活动 id。
            let activity = stage_spec_activity(param.get(1).map(String::as_str).unwrap_or(""));
            let stat = param.get(2).map(String::as_str).unwrap_or("");
            if activity.is_empty() || stat.is_empty() {
                None
            } else {
                Some(format!("{template}|{activity}|{stat}"))
            }
        }
        // 同活动、同统计键的勋章共享累计量。
        "ActivityHoldTaichi" => Some(template.to_owned()),
        "ActivityKilledTotal" | "ActivityBattleHeal" => {
            let activity = param.first().map(String::as_str).unwrap_or("");
            let activity = if template == "ActivityKilledTotal" && activity == crate::act13d5::ORIGINAL {
                crate::act13d5::RERUN
            } else {
                activity
            };
            if activity.is_empty() {
                None
            } else {
                Some(format!("{template}|{activity}"))
            }
        }
        "ActivityCutTree" | "ActivityConfinementTotal" | "Act25SideSimpleEventAtLeast" => {
            let activity = param.first().map(String::as_str).unwrap_or("");
            let stat = param.get(1).map(String::as_str).unwrap_or("");
            if activity.is_empty() || stat.is_empty() {
                None
            } else {
                Some(format!("{template}|{activity}|{stat}"))
            }
        }
        "ActVecBreakV2SimpleEventAtLeast" => {
            let activity = param.first().map(String::as_str).unwrap_or("");
            let stat = param.get(2).map(String::as_str).unwrap_or("");
            if activity.is_empty() || stat.is_empty() {
                None
            } else {
                Some(format!("{template}|{activity}|{stat}"))
            }
        }
        // 危机合约助战按赛季累计。
        "CrisisUseAssist" | "CrisisV2UseAssist" => {
            let season = param.first().map(String::as_str).unwrap_or("");
            if season.is_empty() {
                None
            } else {
                Some(format!("{template}|{season}"))
            }
        }
        _ => None,
    }
}

/// 同一计数器键在存档里的最高进度（官方累计值只写进了已达成勋章的 val）。
fn additive_baselines(
    state: &mut PlayerState,
    defs: &[MedalDef],
    consumption: &activity_consumption::Targets,
) -> HashMap<String, i64> {
    let mut out: HashMap<String, i64> = HashMap::new();
    for def in defs {
        let Some(key) = &def.counter_key else {
            continue;
        };
        let Some(val) = state.get(&["medal", "medals", &def.id, "val"]) else {
            continue;
        };
        let mut key = key.clone();
        let progress = val.as_array().and_then(|items| items.first())
            .and_then(|first| {
                let pair = first.as_array()?;
                if def.id == "medal_activity_11d0_09" && pair.get(1).and_then(Value::as_i64) == Some(4000) {
                    key = "ActivityCoinCost|act11d0".to_string();
                }
                if def.id == "medal_activity_21side_04" && pair.get(1).and_then(Value::as_i64) == Some(4000) {
                    key = "ActivityCoinCost|act21side".to_string();
                }
                if def.id == "medal_activity_19side_04" && pair.get(1).and_then(Value::as_i64) == Some(4000) {
                    key = "ActivityCoinCost|act19side".to_string();
                }
                if let Some(historical_key) = consumption
                    .get(def)
                    .and_then(|policy| policy.baseline_key_for_target(pair.get(1).and_then(Value::as_i64)))
                {
                    key = historical_key.to_owned();
                }
                if def.id == "medal_activity_25side_03"
                    && pair.get(1).and_then(Value::as_i64) != Some(param_num(&def.params, 2, 0))
                {
                    return None;
                }
                if def.id == "medal_activity_29side_03" && pair.get(1).and_then(Value::as_i64) == Some(4000) {
                    key = "ActivityCoinCost|act29side".to_string();
                }
                let target = pair.get(1).and_then(Value::as_i64);
                let edition = match (def.id.as_str(), target) {
                    (act38side::SHOP, Some(act38side::ORIGINAL_SPEND)) => Some(crate::act38side::ORIGINAL),
                    (act38side::SHOP, _) => Some(crate::act38side::RERUN),
                    (act44side::SHOP, Some(act44side::ORIGINAL_SPEND)) => Some(crate::act44side::ORIGINAL),
                    (act44side::SHOP, _) => Some(crate::act44side::RERUN),
                    (act46side::SHOP, Some(act46side::ORIGINAL_SPEND)) => Some(crate::act46side::ORIGINAL),
                    (act46side::SHOP, _) => Some(crate::act46side::RERUN),
                    _ => None,
                };
                if let Some(edition) = edition {
                    key = format!("ActivityCoinCost|{edition}");
                }
                pair.first().and_then(Value::as_i64)
            })
            .unwrap_or(0)
            .max(0);
        let slot = out.entry(key).or_insert(0);
        if progress > *slot {
            *slot = progress;
        }
    }
    out
}

fn baseline_keys(
    defs: &[MedalDef],
    consumption: &activity_consumption::Targets,
) -> Vec<String> {
    let mut keys: Vec<String> = defs
        .iter()
        .filter_map(|def| def.counter_key.clone())
        .collect();
    if defs.iter().any(|def| def.id == "medal_activity_11d0_09") {
        keys.push("ActivityCoinCost|act11d0".to_owned());
    }
    if defs.iter().any(|def| def.id == "medal_activity_21side_04") {
        keys.push("ActivityCoinCost|act21side".to_owned());
    }
    if defs.iter().any(|def| def.id == "medal_activity_19side_04") {
        keys.push("ActivityCoinCost|act19side".to_owned());
    }
    keys.extend(defs.iter().filter_map(|def| {
        consumption.get(def).map(|policy| policy.baseline_key().to_owned())
    }));
    if defs.iter().any(|def| def.id == "medal_activity_29side_03") {
        keys.push("ActivityCoinCost|act29side".to_owned());
    }
    if defs.iter().any(|def| def.id == act38side::SHOP) {
        keys.extend(
            [crate::act38side::ORIGINAL, crate::act38side::RERUN]
                .map(|id| format!("ActivityCoinCost|{id}")),
        );
    }
    if defs.iter().any(|def| def.id == act44side::SHOP) {
        keys.extend(
            [crate::act44side::ORIGINAL, crate::act44side::RERUN]
                .map(|id| format!("ActivityCoinCost|{id}")),
        );
    }
    if defs.iter().any(|def| def.id == act46side::SHOP) {
        keys.extend(
            [crate::act46side::ORIGINAL, crate::act46side::RERUN]
                .map(|id| format!("ActivityCoinCost|{id}")),
        );
    }
    keys.sort();
    keys.dedup();
    keys
}

/// 冻结计数器基线：首次见到某个计数器键时，把当时存档里的官方累计进度写进
/// `dnExt.medal.baseline.<key>`，之后一律用该值。
///
/// 回算会把基线与计数器的和写回 val。再次从 val 推导基线会重复累计（活动代币实测从 150 变为 300）。
fn freeze_baselines<'a>(
    state: &mut PlayerState,
    defs: &'a MedalDefs,
    consumption: &activity_consumption::Targets,
) -> HashMap<&'a str, i64> {
    let mut out = HashMap::with_capacity(defs.baseline_keys.len());
    if let Some(row) = state.object_row(&[crate::ext::EXT, "medal", "baseline"]) {
        for key in &defs.baseline_keys {
            if let Some(value) = row.get_i64(key) {
                out.insert(key.as_str(), value);
            }
        }
    }
    if out.len() < defs.baseline_keys.len() {
        let historical = additive_baselines(state, defs, consumption);
        for key in &defs.baseline_keys {
            out.entry(key.as_str()).or_insert_with(|| {
                let value = historical.get(key).copied().unwrap_or(0);
                let _ = crate::ext::ext_set_i64(state, &["medal", "baseline", key], value);
                value
            });
        }
    }
    out
}

/// 读 `dnExt.medal.counters.<key>`（缺省 0）。
fn counter_value(state: &mut PlayerState, key: &str) -> i64 {
    crate::ext::ext_get_i64(state, &["medal", "counters", key])
        .unwrap_or(0)
        .max(0)
}

fn bump_counter(state: &mut PlayerState, key: &str, delta: i64) {
    if delta <= 0 {
        return;
    }
    let next = counter_value(state, key).saturating_add(delta);
    let _ = crate::ext::ext_set_i64(state, &["medal", "counters", key], next);
}

pub(crate) fn record_sandbox_v2(state: &mut PlayerState, topic: &str, char_id: Option<&str>) {
    let key = match char_id {
        Some(id) => format!("Sbv2BattleFinishWithChar|{topic}|{id}"),
        None => format!("Sbv2PassRiftCount|{topic}"),
    };
    bump_counter(state, &key, 1);
}

pub(crate) fn record_sandbox_v2_catch(state: &mut PlayerState, topic: &str, item: &str, count: i64) {
    if count <= 0 {
        return;
    }
    let path = &["medal", "sandboxV2Catches", topic, item];
    let total = crate::ext::ext_get_i64(state, path).unwrap_or(0).saturating_add(count);
    let _ = crate::ext::ext_set_i64(state, path, total);
}

pub(crate) fn record_rlv2_weather_clear(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
) -> Result<(), RuleError> {
    let template = "Rlv2KillWeather";
    bump_counter(state, &format!("{template}|{theme}"), 1);
    settle_event_counter_medals(state, pkg, now, template)?;
    Ok(())
}

// —— 事件侧点亮集合（pendingFinished） ——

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

// —— 活动关卡窗口 ——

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

/// 勋章 RecruitCount：每次公开招募完成 +1（`recruit::finish_normal_gacha` 调用）。
pub fn record_recruit(state: &mut PlayerState) {
    bump_counter(state, "RecruitCount", 1);
}

/// 勋章 BuildingManufactureProductTimes：制造站结算产出的方案数（`manufacture::settle_manufacture`）。
pub fn record_manufacture(state: &mut PlayerState, produced: i64) {
    bump_counter(state, "BuildingManufactureProductTimes", produced);
}

/// 勋章 BuildingRecycleProductCount：回收站每轮产出 +次数（回收站生产结算尚未实现，预留入口）。
pub fn record_recycle(state: &mut PlayerState, times: i64) {
    bump_counter(state, "BuildingRecycleProductCount", times);
}

/// 勋章 BuildingWorkshopSynthesisGroupByID：记录实际加工过的不同配方，同一配方批量/拆单都只计一次。
pub fn record_workshop_group(state: &mut PlayerState, group: &str, formula_id: &str) {
    if group.is_empty() || formula_id.is_empty() {
        return;
    }
    let path = &["medal", "workshopRecipes", group, formula_id];
    if crate::ext::ext_get_i64(state, path) != Some(1) {
        let _ = crate::ext::ext_set_i64(state, path, 1);
    }
}

/// 已知加工配方的去重数量，只是导入旧档时的保守下界。
///
/// 客户端存档没有配方历史；旧请求次数 counter 与历史 val 都无法反推出配方 id，
/// 因此不能把它们与新观察集合直接相加。调用方以 max(saved_progress, known_count)
/// 保留原有有效进度，已授章仍保持冻结。
pub fn workshop_group_progress(state: &mut PlayerState, group: &str) -> i64 {
    match crate::ext::ext_get(state, &["medal", "workshopRecipes", group]) {
        Some(Value::Object(recipes)) => recipes
            .values()
            .filter(|value| value.as_i64() == Some(1))
            .count() as i64,
        _ => 0,
    }
}

/// 勋章 ActivityCoinCost：活动商店代币消耗累计（按商店 id 记账，刷新时按活动 id 汇总）。
pub fn record_activity_coin(state: &mut PlayerState, shop_id: &str, cost: i64) {
    if shop_id.is_empty() || cost <= 0 {
        return;
    }
    bump_counter(state, &format!("ActivityCoinCost|{shop_id}"), cost);
}

/// TotalCheckinCount 只计成功签到。
pub fn record_checkin(state: &mut PlayerState) {
    bump_counter(state, "TotalCheckinCount", 1);
}

/// 勋章 CrisisUseAssist / CrisisV2UseAssist：危机合约结算确认「使用助战」时按赛季 +1。
///
/// 计数器键 `模板|赛季`：V1/V2 各自独立；refresh_medals 按「存档基线 + 该计数器」回算进度。
pub fn record_crisis_assist(state: &mut PlayerState, template: &str, season_id: &str) {
    let Some(key) = counter_key(template, &[season_id.to_string()]) else {
        return;
    };
    bump_counter(state, &key, 1);
}

pub(crate) fn record_rebuild_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> Result<(), RuleError> {
    let template = crate::act46side::MEDAL_TEMPLATE;
    let key = format!("{template}|{activity_id}");
    bump_counter(state, &key, 1);
    settle_event_counter_medals(state, package, now, template)?;
    Ok(())
}

pub(crate) fn record_full_potential_overflow(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let template = "FullPotentialOverflow";
    let next = counter_value(state, template).saturating_add(1);
    crate::ext::ext_set_i64(state, &["medal", "counters", template], next)?;
    settle_event_counter_medals(state, package, now, template)?;
    Ok(())
}

/// 同一事件内结算指定累计模板及其集齐章，只返回需要推送的勋章 id。
pub fn settle_event_counter_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    template: &str,
) -> Result<Vec<String>, RuleError> {
    if template.is_empty() {
        return Ok(Vec::new());
    }
    Ok(refresh_medals_inner(state, pkg, now, MedalScope::CounterTemplate(template))?.finished_ids)
}

/// 铭刻勋章根据已完成的课程集合回算，不属于写累计计数器的事件。
pub(crate) fn settle_carving_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Carving)?;
    Ok(())
}

/// 助战完成事件只结算当前模板与当前赛季，不能顺带回算其它赛季的助战章。
pub fn settle_crisis_v1_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    season_id: &str,
) -> Result<(), RuleError> {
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
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::CrisisV2(season_id))?;
    Ok(())
}

/// 购买事件只结算由官方 BasicInfo.TemplateShopId 精确指向当前商店的活动消费章。
pub fn settle_activity_coin_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    shop_id: &str,
) -> Result<Vec<String>, RuleError> {
    if shop_id.is_empty() {
        return Ok(Vec::new());
    }
    Ok(refresh_medals_inner(state, pkg, now, MedalScope::ActivityShop(shop_id))?.finished_ids)
}

fn activity_template_shop<'a>(pkg: &'a Package, activity_id: &str) -> Option<&'a str> {
    pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id)?
        .str("TemplateShopId")
        .filter(|shop| !shop.is_empty())
}

/// 事件模板进度：累计量使用基线 + 计数器；不同加工配方只取已知去重集合下界。
fn counter_progress(
    ctx: &Ctx,
    state: &mut PlayerState,
    template: &str,
    param: &[String],
    target: i64,
) -> Option<Derived> {
    if target <= 0 {
        return None;
    }
    let key = counter_key(template, param)?;
    let progress = if template == "BuildingWorkshopSynthesisGroupByID" {
        workshop_group_progress(state, param.get(1).map(String::as_str).unwrap_or(""))
    } else {
        ctx.baselines
            .get(key.as_str())
            .copied()
            .unwrap_or(0)
            .saturating_add(counter_value(state, &key))
    };
    Some(Derived::Progress { progress, target })
}

/// 把进度条型回算结果摊平成 (进度, 目标)（`evaluate_progress` 的返回形状）。
fn progress_pair(derived: Derived) -> Option<(i64, i64)> {
    match derived {
        Derived::Progress { progress, target } => Some((progress, target)),
        Derived::Flag(_) => None,
    }
}

/// 2026-11-12 官服档的 142 件家具覆盖 13 个主题，仅集齐 4 个。
/// `medal_build_furniset_02/03` 的进度分别为 4/5、4/10，按集齐数计算。
fn furniture_theme_count(state: &mut PlayerState, pkg: &Package) -> i64 {
    let Some(owned) = state.object_rows(&["building", "furniture"]) else {
        return 0;
    };
    let index = pkg.cached_projection(|| crate::furniture::load_furniture_index(pkg));
    index.complete_theme_count(owned.map(|(id, _)| id.as_ref()))
}

/// 单个模板的回算结果：带进度条的模板写 `val`，只有达成标记的模板（Flag）只点 `fts`。
#[derive(Clone, Copy)]
enum Derived {
    Progress { progress: i64, target: i64 },
    Flag(bool),
}

/// 模板回算入口：先处理只有达成标记的模板，其余交给进度条回算。
fn evaluate(
    pkg: &Package,
    ctx: &mut Ctx,
    state: &mut PlayerState,
    def: &MedalDef,
    param: &[String],
    now: i64,
) -> Option<Derived> {
    let template = def.template.as_str();
    match template {
        "PassStageSome" => {
            // param = [要求 state, 分号分隔的关卡列表, 目标数量]（目标缺省 = 列表长度）。
            let need = param_num(param, 0, 1);
            let raw = param.get(1)?;
            let override_list;
            let list = if def.params.get(1) == Some(raw) {
                def.stages.as_deref()?
            } else {
                // 部分原版活动在刷新时覆盖复刻参数。
                override_list = StageList::parse(pkg, raw);
                &override_list
            };
            let wanted = &list.ids;
            if wanted.is_empty() {
                return None;
            }
            if list.halfidle {
                if !crate::halfidle::missions::active(state, pkg, now) {
                    return None;
                }
                let target = param_num(param, 2, wanted.len() as i64);
                let saved = crate::halfidle::missions::Progress::read(state);
                let progress = wanted.iter().filter(|id| saved.killed_boss(id)).count() as i64;
                return Some(Derived::Progress { progress, target });
            }
            // 活动关卡章：官服只在活动期间按「通关事件」累加（活动结束后复刻/重打不再推进），
            // 存档里 `dungeon.stages` 是历史累计状态，回算会把活动结束后的通关也补上
            // （官服档 13 枚活动章 val 冻结在部分进度、fts=-1）。这类章退出回算，
            // 改由战斗结算的事件路径 `record_battle_stats` 在活动窗口内累加。
            // 活动配置已下架也不能退化成永久回算章；没有窗口证据时保留历史值。
            let dorothy_rerun = raw.starts_with("act19side_")
                && crate::act19side::edition_at(pkg, now, true) == Some(crate::act19side::RERUN);
            // 崔林特尔梅之金和揭幕者们在复刻时继续按共享的关卡成绩评定。
            let shares_stage_progress = raw.starts_with("act29side_")
                || (raw.starts_with("act38side_")
                    && crate::act38side::edition_at(pkg, now, true).is_some())
                || (raw.starts_with("act46side_")
                    && crate::act46side::edition_at(pkg, now, true) == Some(crate::act46side::RERUN));
            if list.activity_owned && !dorothy_rerun && !shares_stage_progress {
                return None;
            }
            let target = match param.get(2).and_then(|raw| raw.trim().parse::<i64>().ok()) {
                Some(value) if value > 0 => value,
                _ => wanted.len() as i64,
            };
            if ctx.stages.is_none() {
                ctx.stages = Some(load_stages(state));
            }
            let stages = ctx.stages.as_ref()?;
            let progress = wanted
                .iter()
                .filter(|id| stages.get(id.as_str()).copied().unwrap_or(0) >= need)
                .count() as i64;
            Some(Derived::Progress { progress, target })
        }
        "Act1HalfidleUpgradeChar" => {
            if param.first().map(String::as_str) != Some(crate::halfidle::ID)
                || !crate::halfidle::missions::active(state, pkg, now)
            {
                return None;
            }
            let target = param.get(1)?.parse::<i64>().ok()?;
            let phase = param.get(3)?.parse::<i64>().ok()?;
            let progress = crate::halfidle::missions::Progress::read(state).elite_count(phase);
            Some(Derived::Progress { progress, target })
        }
        "PassStoryStageSome" => {
            // param = [分号分隔的剧情关卡清单, 目标数量]；进度 = 清单内已通关（state>=3）的关卡数。
            // 与 PassStageSome 区别：没有「要求 state 门槛」的首参数（剧情关通关即 state=3）。
            let raw = param.first().map(String::as_str).unwrap_or("");
            let wanted: Vec<&str> = raw.split(';').filter(|id| !id.trim().is_empty()).collect();
            if wanted.is_empty() {
                return None;
            }
            let target = param_num(param, 1, wanted.len() as i64);
            if target <= 0 {
                return None;
            }
            if ctx.stages.is_none() {
                ctx.stages = Some(load_stages(state));
            }
            let stages = ctx.stages.as_ref()?;
            let progress = wanted
                .iter()
                .filter(|id| stages.get(**id).copied().unwrap_or(0) >= 3)
                .count() as i64;
            Some(Derived::Progress { progress, target })
        }
        "CampaignsComplete" => {
            // param = [剿灭图 id]；满击杀 400 即视为完成该剿灭图。
            let camp_id = param.first().map(String::as_str).unwrap_or("");
            if camp_id.is_empty() {
                return None;
            }
            if ctx.campaign_kills.is_none() {
                ctx.campaign_kills = Some(load_campaign_kills(state));
            }
            let kills = ctx
                .campaign_kills
                .as_ref()
                .and_then(|map| map.get(camp_id).copied())
                .unwrap_or(0);
            Some(Derived::Flag(kills >= CAMPAIGN_FULL_KILLS))
        }
        "CharStoryUnlock" => {
            // param = [干员 id, 密录组 id]。
            let char_id = param.first().map(String::as_str).unwrap_or("");
            let story_id = param.get(1).map(String::as_str).unwrap_or("");
            if char_id.is_empty() || story_id.is_empty() {
                return None;
            }
            let stories = ctx.char_stories.get_or_insert_with(|| load_char_stories(state));
            Some(Derived::Flag(
                stories.get(char_id).is_some_and(|ids| ids.contains(story_id)),
            ))
        }
        "UnlockStoryGroup" => {
            // param 只有剧情组 id；「全部故事」是该组 InfoUnlockDatas 的指定 StoryId 列表。
            // 新档目标由内容表推导，不能依赖尚不存在的 medal.val；已有正目标仍由刷新层沿用。
            let group = param.first().map(String::as_str).unwrap_or("");
            if group.is_empty() {
                return None;
            }
            let override_stories;
            let wanted = if def.params.first() == param.first() {
                def.story_ids.as_deref()?
            } else {
                override_stories = story_ids(pkg, group)?;
                &override_stories
            };
            if wanted.is_empty() {
                return None;
            }
            if ctx.story_groups.is_none() {
                ctx.story_groups = Some(load_story_groups(state));
            }
            let progress = ctx
                .story_groups
                .as_ref()
                .and_then(|map| map.get(group))
                .map(|unlocked| {
                    unlocked
                        .iter()
                        .filter(|id| wanted.contains(id.as_str()))
                        .count() as i64
                })
                .unwrap_or(0);
            Some(Derived::Progress {
                progress,
                target: wanted.len() as i64,
            })
        }
        "PassTower" => {
            // param = [塔 id, 勋章类别, 困难标记]：类别 1 = 隐藏章（「保全工作没有出现失误」），
            // 0 = 普通/困难通关章（以 困难标记 区分）。参数里的塔 id 是 `tower_n_XX`，与内容包
            // `climb_tower_table.towers` 的 id 一致。
            let tower_id = param.first().map(String::as_str).unwrap_or("");
            if tower_id.is_empty() {
                return None;
            }
            let hidden = param.get(1).map(String::as_str) == Some("1");
            let hard = param.get(2).map(String::as_str) == Some("1");
            if hidden {
                if ctx.no_mistake.is_none() {
                    ctx.no_mistake = Some(load_no_mistake(state));
                }
                let done = ctx
                    .no_mistake
                    .as_ref()
                    .is_some_and(|set| set.contains(tower_id));
                return Some(Derived::Progress {
                    progress: i64::from(done),
                    target: 1,
                });
            }
            let counts = ctx.defs.tower_levels.get(tower_id).copied();
            let Some((normal, hard_count)) = counts else {
                // 塔已从内容包下架（tower_n_01..04）：无法回算，保持存档原值。
                return None;
            };
            let need = if hard { hard_count } else { normal };
            if need <= 0 {
                return None;
            }
            if ctx.tower_best.is_none() {
                ctx.tower_best = Some(load_tower_best(state));
            }
            let (best, hard_best) = ctx
                .tower_best
                .as_ref()
                .and_then(|map| map.get(tower_id).copied())
                .unwrap_or((0, 0));
            let have = if hard { hard_best } else { best };
            Some(Derived::Progress {
                progress: i64::from(have >= need),
                target: 1,
            })
        }
        "GotCharsBeforeTime" => {
            let ids: BTreeSet<_> = param.first()?.split(';').map(str::trim)
                .filter(|id| !id.is_empty()).collect();
            let deadline = param.get(1)?.trim().parse::<i64>().ok()?;
            if ids.is_empty() {
                return None;
            }
            let first_gain = ctx.first_gain.get_or_insert_with(|| {
                let mut times = HashMap::<String, i64>::new();
                for entry in ctx.chars.get_or_init(|| char_entries(state)) {
                    let (Some(id), Some(ts)) = (&entry.id, entry.gain_time) else { continue };
                    times.entry(id.to_owned()).and_modify(|t| *t = (*t).min(ts)).or_insert(ts);
                }
                times
            });
            let progress = ids.iter().filter(|&&id| first_gain.get(id).is_some_and(|&ts| ts <= deadline))
                .count() as i64;
            Some(Derived::Progress { progress, target: ids.len() as i64 })
        }
        crate::act35side::MEDAL_TEMPLATE => Some(Derived::Progress {
            progress: crate::act35side::cleared_courses(state, pkg, param.first()?)?,
            target: param_num(param, 1, 0),
        }),
        crate::act44side::MEDAL_TEMPLATE => {
            let target = param_num(param, 1, 0);
            let id = param.first()?;
            let (progress, target) = if id == crate::multiplay_verify2::ID {
                crate::mission::multiplay_verify2_medal_progress(state, pkg, now, template, param)?
            } else if crate::act27side::is_activity(id) {
                crate::act27side::medal_progress(state, pkg, now, target)?
            } else {
                crate::act44side::medal_progress(state, pkg, now, id, target)?
            };
            (target > 0).then_some(Derived::Progress { progress, target })
        }
        crate::act42side::MEDAL_TEMPLATE => Some(Derived::Progress {
            progress: crate::act42side::medal_progress(state, pkg, now)?,
            target: param_num(param, 1, 0),
        }),
        crate::act13d5::MEDAL_TEMPLATE => Some(Derived::Progress {
            progress: crate::act9d0::read_count(state, pkg, param.first()?)?,
            target: param_num(param, 1, 0),
        }),
        ARKODC_VAR_MEDAL => {
            let topic = param.first().filter(|topic| !topic.is_empty())?;
            let variable = param.get(1).filter(|variable| !variable.is_empty())?;
            let target = param_num(param, 2, 0);
            let progress = state.get_i64(&["arkodc", "topics", topic, "varSeqs", variable])?;
            (target > 0).then_some(Derived::Progress { progress, target })
        }
        "Act1ArcadeCollectAllBadge" => {
            crate::arcade::has_all_badges(state, pkg, now, param.first()?).map(Derived::Flag)
        }
        crate::football::MEDAL_TEMPLATE => {
            let activity = param.first()?;
            let target = param.get(1)?.parse::<i64>().ok()?;
            let net = param.get(2)?.parse::<i64>().ok()?;
            if target <= 0 || net <= 0 {
                return None;
            }
            let progress = crate::football::medal_progress(state, pkg, activity, net, param.get(3)?)?;
            Some(Derived::Progress { progress, target })
        }
        "ActivityEnemyDuelRank" => {
            let activity = param.first()?;
            let limit = param.get(1)?.parse::<i64>().ok()?;
            let target = param.get(2)?.parse::<i64>().ok()?;
            let progress = crate::enemy_duel::rank_progress(state, activity, limit)?;
            (target > 0).then_some(Derived::Progress { progress, target })
        }
        crate::act55side::MEDAL_ALL => {
            crate::act55side::completed_all(state, pkg, param.first()?).map(Derived::Flag)
        }
        crate::act55side::MEDAL_SCORE => {
            let score = crate::act55side::high_score(state, param.first()?, param.get(1)?)?;
            let target = param.get(2)?.parse::<i64>().ok()?;
            Some(Derived::Flag(score >= target))
        }
        crate::act29side::MEDAL_FORMS | crate::act29side::MEDAL_DAILY => {
            let id = param.first()?.as_str();
            let target = param.get(1)?.parse::<i64>().ok()?;
            let progress = if template == crate::act29side::MEDAL_FORMS {
                crate::act29side::discovered_forms(state, pkg, id)?
            } else {
                crate::act29side::daily_completed(state, id)
                    .max(crate::mission::saved_tuning_completions(state, pkg, id))
            };
            (target > 0).then_some(Derived::Progress { progress, target })
        }
        "ActivityCostAgenda" => {
            let configured = param.first()?.as_str();
            let id = crate::act13side::reward_period_id(pkg, now)?;
            if !matches!(configured, crate::act13side::ORIGINAL | crate::act13side::RERUN) {
                return None;
            }
            let target = if id == crate::act13side::ORIGINAL {
                50
            } else {
                param.get(1)?.parse::<i64>().ok()?
            };
            let progress = crate::act13side::agenda_spent(state, id)
                .max(crate::act13side::agenda_spent(state, crate::act13side::ORIGINAL));
            Some(Derived::Progress { progress, target })
        }
        "ActivityReachPrestigeLevel" => {
            let configured = param.first()?.as_str();
            let id = crate::act13side::reward_period_id(pkg, now)?;
            if !matches!(configured, crate::act13side::ORIGINAL | crate::act13side::RERUN) {
                return None;
            }
            let target = param.get(1)?.parse::<i64>().ok()?;
            let progress = crate::act13side::prestige_count(state, pkg, id, param.get(2)?)?;
            Some(Derived::Progress { progress, target })
        }
        "GotItemBeforeTime" => {
            // param = [数量, 物品 id, 截止时间戳]：在截止时间之前获得该物品。
            // 数量目前恒为 1（活动赠品/时装/家具/头像），>1 的语义无法还原，交给存档原值。
            let need = param_num(param, 0, 1);
            let item_id = param.get(1).map(String::as_str).unwrap_or("");
            let deadline = param.get(2).and_then(|raw| raw.trim().parse::<i64>().ok());
            if item_id.is_empty() || need > 1 {
                return None;
            }
            let Some(deadline) = deadline else {
                return None;
            };
            if ctx.item_times.is_none() {
                ctx.item_times = Some(load_item_times(state));
            }
            let ts = ctx
                .item_times
                .as_ref()
                .and_then(|map| map.get(item_id).copied());
            Some(Derived::Progress {
                progress: i64::from(ts.is_some_and(|ts| ts <= deadline)),
                target: 1,
            })
        }
        "CrisisStageScoreSome" => {
            // param = [赛季 id, 关卡 id（可为分号列表）, 评价类型, 分数门槛]。
            let season_id = param.first().map(String::as_str).unwrap_or("");
            let stages = param.get(1).map(String::as_str).unwrap_or("");
            let threshold = param.get(3).and_then(|raw| raw.trim().parse::<i64>().ok());
            if season_id.is_empty() || stages.is_empty() {
                return None;
            }
            let Some(threshold) = threshold else {
                return None;
            };
            if ctx.crisis_points.is_none() {
                ctx.crisis_points = Some(load_crisis_points(state));
            }
            let Some((permanent, temporary)) = ctx
                .crisis_points
                .as_ref()
                .and_then(|map| map.get(season_id).copied())
            else {
                return None;
            };
            let scores = crate::ext::ext_get(state, &["crisis", "v1Progress", season_id, "scores"]);
            let score = if stages.contains(';') {
                scores.as_ref().map_or(temporary, |scores| {
                    stages.split(';').filter_map(|stage| scores[stage].as_i64()).max().unwrap_or(-1)
                })
            } else {
                scores.as_ref().and_then(|scores| scores[stages].as_i64()).unwrap_or(permanent)
            };
            Some(Derived::Progress {
                progress: i64::from(score >= threshold),
                target: 1,
            })
        }
        "RecruitCount" | "FullPotentialOverflow" => {
            counter_progress(ctx, state, template, param, param_num(param, 0, 0))
        }
        "BuildingManufactureProductTimes" => {
            // param = [累计制造产出方案数目标]。
            counter_progress(ctx, state, template, param, param_num(param, 0, 0))
        }
        "BuildingRecycleProductCount" => {
            // param = [回收站累计产出次数目标]（计数器已就绪，等回收站生产结算接入）。
            counter_progress(ctx, state, template, param, param_num(param, 0, 0))
        }
        "TotalCheckinCount" => {
            // param = [累计签到天数目标]；进度 = max(存档 showCount, 同族基线 + dnExt 计数器)。
            // showCount 是参考实现每日自动签到天数（checkin.ts:19-43），仅作导入档兜底；
            // 真实官服档无该字段时只信签到事件计数器，避免多点亮（slice120 裁决 a）。
            let target = param_num(param, 0, 0);
            let Some(Derived::Progress { progress, .. }) =
                counter_progress(ctx, state, template, param, target)
            else {
                return None;
            };
            let shown = state
                .get(&["checkIn", "showCount"])
                .and_then(|value| value.as_i64())
                .unwrap_or(0);
            Some(Derived::Progress {
                progress: progress.max(shown),
                target,
            })
        }
        "BuildingGotFurnitureThemeCount" => {
            // param = [主题家具套数目标]；进度 = 已拥有家具的去重 ThemeId 数。
            let target = param_num(param, 0, 0);
            if target <= 0 {
                return None;
            }
            if ctx.themes.is_none() {
                ctx.themes = Some(furniture_theme_count(state, pkg));
            }
            Some(Derived::Progress {
                progress: ctx.themes.unwrap_or(0),
                target,
            })
        }
        "BuildingWorkshopSynthesisGroupByID" => {
            // param = [不同配方种数目标, 配方族]；旧次数 counter 不能当作去重配方数。
            counter_progress(ctx, state, template, param, param_num(param, 0, 0))
        }
        "ActivityCoinCost" => {
            // param = [活动 id, 代币物品 id（可能带 _rep_N 后缀）, 累计消耗目标]。
            // 活动与商店关系来自 BasicInfo.TemplateShopId；无明确映射时不按名称猜测。
            let mut activity = param.first().map(String::as_str).unwrap_or("");
            let mut target = param_num(param, 2, 0);
            if activity == crate::act17side::REISSUE {
                activity = crate::act17side::score_shop_activity(pkg, now)?;
                if activity == crate::act17side::ORIGINAL {
                    target = 4000;
                }
            }
            if activity.is_empty() || target <= 0 {
                return None;
            }
            if crate::act27side::is_activity(activity) {
                let edition = crate::act27side::reward_edition(pkg, now)?;
                let original = counter_value(state, "ActivityCoinCost|shop_act27side");
                let (progress, target) = if edition == crate::act27side::ORIGINAL {
                    (original, 4000)
                } else {
                    (original.max(counter_value(state, "ActivityCoinCost|shop_act27sre")), target)
                };
                return Some(Derived::Progress { progress, target });
            }
            if matches!(activity, crate::act13side::ORIGINAL | crate::act13side::RERUN) {
                let activity = crate::act13side::reward_period_id(pkg, now)?;
                let original = counter_value(state, "ActivityCoinCost|shop_act13side");
                let (progress, target) = if activity == crate::act13side::ORIGINAL {
                    (original, 4000)
                } else {
                    (original.max(counter_value(state, "ActivityCoinCost|shop_act13sre")), target)
                };
                return Some(Derived::Progress { progress, target });
            }
            let Some(key) = counter_key(template, param) else {
                return None;
            };
            let shop_id = activity_template_shop(pkg, activity)?;
            let base = ctx.baselines.get(key.as_str()).copied().unwrap_or(0);
            let mut spent = counter_value(state, &format!("ActivityCoinCost|{shop_id}"));
            if activity == crate::act19side::RERUN {
                let original = ctx.baselines
                    .get("ActivityCoinCost|act19side")
                    .copied()
                    .unwrap_or(0)
                    .saturating_add(counter_value(state, "ActivityCoinCost|shop_act19side"));
                return Some(Derived::Progress {
                    progress: original.max(base.saturating_add(spent)),
                    target,
                });
            }
            if activity == crate::act29side::RERUN {
                // 两期货币分开消费，首开记录满足复刻下调的目标时仍可点亮。
                let original = ctx.baselines
                    .get("ActivityCoinCost|act29side")
                    .copied()
                    .unwrap_or(0)
                    .saturating_add(counter_value(state, "ActivityCoinCost|shop_act29side"));
                return Some(Derived::Progress {
                    progress: original.max(base.saturating_add(spent)),
                    target,
                });
            }
            if activity == crate::act13d5::RERUN {
                if let Some(original_shop) = activity_template_shop(pkg, crate::act13d5::ORIGINAL) {
                    spent = spent.max(counter_value(
                        state,
                        &format!("ActivityCoinCost|{original_shop}"),
                    ));
                }
            }
            let mut progress = base.saturating_add(spent);
            let original = match activity {
                crate::act38side::RERUN => Some(crate::act38side::ORIGINAL),
                crate::act44side::RERUN => Some(crate::act44side::ORIGINAL),
                crate::act46side::RERUN => Some(crate::act46side::ORIGINAL),
                _ => None,
            };
            if let Some(original) = original {
                let original_key = format!("ActivityCoinCost|{original}");
                let original_base = ctx.baselines.get(original_key.as_str()).copied().unwrap_or(0);
                if let Some(original_shop) = activity_template_shop(pkg, original) {
                    let original_spent = counter_value(state, &format!("ActivityCoinCost|{original_shop}"));
                    progress = progress.max(original_base.saturating_add(original_spent));
                }
            }
            Some(Derived::Progress { progress, target })
        }
        _ => evaluate_progress(pkg, ctx, state, template, param, now)
            .map(|(progress, target)| Derived::Progress { progress, target }),
    }
}
/// Sbv3 成就桥接：读 `sandboxPerm.template.SANDBOX_V3.<主题>.collect`。
///
/// - `complete.achievement` 含 `achieve` ⇒ 该成就已完成，返回内容表阈值 `complete_threshold`
///   （成就阈值是「完成时已达」，只能当下界用）；
/// - 否则读 `pending.achievement[achieve] = [cur, max]` 的 `cur`；无条目/`cur<=0` 返回 `None`
///   （不让半程为 0 的勋章占条目）。
///
fn sandbox_v3_achievement(
    ctx: &mut Ctx,
    state: &mut PlayerState,
    theme: &str,
    achieve: &str,
    complete_threshold: i64,
) -> Option<i64> {
    let topic = ctx.sandbox_v3_topic(state, theme)?;
    let collect = topic.get("collect");
    let done = collect
        .and_then(|collect| collect.get("complete"))
        .and_then(|complete| complete.get("achievement"))
        .and_then(Value::as_array)
        .is_some_and(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .any(|id| id == achieve)
        });
    if done {
        return Some(complete_threshold);
    }
    let cur = collect
        .and_then(|collect| collect.get("pending"))
        .and_then(|pending| pending.get("achievement"))
        .and_then(|achievement| achievement.get(achieve))
        .and_then(Value::as_array)
        .and_then(|pair| pair.first())
        .and_then(Value::as_i64)
        .unwrap_or(0);
    (cur > 0).then_some(cur)
}

/// 单个模板 → 当前进度/目标（进度条类）。返回 None 表示该模板本轮不处理。
fn evaluate_progress(
    pkg: &Package,
    ctx: &mut Ctx,
    state: &mut PlayerState,
    template: &str,
    param: &[String],
    now: i64,
) -> Option<(i64, i64)> {
    match template {
        template if template.starts_with("ActMultiV3") => {
            crate::mission::multiplay_v3_medal_progress(state, pkg, now, template, param)
        }
        "ActMultiplayVerify2StageTotalScore" | "ActMultiplayVerify2PassStageWithScore" => {
            crate::mission::multiplay_verify2_medal_progress(state, pkg, now, template, param)
        }
        "PlayerLevel" => {
            let level = state.get_i64(&["status", "level"]).unwrap_or(0);
            Some((level, param_num(param, 0, 0)))
        }
        "JoinGameDays" => {
            let register = state.get_i64(&["status", "registerTs"]).unwrap_or(0);
            if register <= 0 {
                return None;
            }
            let target = param_num(param, 0, 0);
            if target <= 0 {
                return None;
            }
            Some((join_game_days(register, now), target))
        }
        "CharNum" => {
            let count = ctx.chars.get_or_init(|| char_entries(state)).len() as i64;
            Some((count, param_num(param, 0, 0)))
        }
        "GotChars" => {
            let raw = param.first().map(String::as_str).unwrap_or("");
            let chars = ctx.chars.get_or_init(|| char_entries(state));
            if raw.contains(';') {
                let wanted: Vec<&str> = raw.split(';').filter(|s| !s.is_empty()).collect();
                let hits = chars
                    .iter()
                    .filter(|entry| {
                        entry.id.as_deref().is_some_and(|id| wanted.contains(&id))
                    })
                    .count() as i64;
                Some((hits, wanted.len() as i64))
            } else {
                let need = param_num(param, 1, 5);
                let hits = chars
                    .iter()
                    .filter(|entry| {
                        entry.id.as_deref().is_some_and(|id| char_rarity(pkg, id) >= need)
                    })
                    .count() as i64;
                Some((hits, param_num(param, 0, 0)))
            }
        }
        "CharEvolveCount" => {
            let need = param_num(param, 1, 2);
            let hits = ctx
                .chars.get_or_init(|| char_entries(state))
                .iter()
                .filter(|entry| entry.phase >= need)
                .count() as i64;
            Some((hits, param_num(param, 0, 0)))
        }
        "CharPotential" => {
            // param = [分号分隔的干员清单, 潜能等级]；getMethod 文案是「…并提升潜能至满级」，
            // 官服档 char_286_cast3 的 potentialRank 为 4，medal_growth_potential_03 仍为 0/2，判定时不加一。
            let need = param_num(param, 1, 5);
            let raw = param.first().map(String::as_str).unwrap_or("");
            let wanted: Vec<&str> = raw.split(';').filter(|s| !s.is_empty()).collect();
            if !wanted.is_empty() {
                let hits = ctx
                    .chars.get_or_init(|| char_entries(state))
                    .iter()
                    .filter(|entry| {
                        entry.id.as_deref().is_some_and(|id| wanted.contains(&id))
                            && entry.potential >= need
                    })
                    .count() as i64;
                Some((hits, wanted.len() as i64))
            } else {
                let hits = ctx
                    .chars.get_or_init(|| char_entries(state))
                    .iter()
                    .filter(|entry| entry.potential >= need)
                    .count() as i64;
                Some((hits, param_num(param, 0, 0)))
            }
        }
        "CharSkillSpecCount" => {
            let need = param_num(param, 1, 3);
            let hits = ctx
                .chars.get_or_init(|| char_entries(state))
                .iter()
                .filter(|entry| entry.highest_spec.is_some_and(|level| level >= need))
                .count() as i64;
            Some((hits, param_num(param, 0, 0)))
        }
        "CharSkillCount" => {
            // param = [目标人数, 技能等级]（官服文案「拥有 N 名技能等级 Rank7 的干员」）。
            // 进度 = mainSkillLvl >= 等级的干员数；upgradeSkill 会写该字段，syncData 回算即推进。
            let target = param_num(param, 0, 0);
            let need = param_num(param, 1, 7);
            if target <= 0 {
                return None;
            }
            let hits = ctx
                .chars.get_or_init(|| char_entries(state))
                .iter()
                .filter(|entry| entry.skill_level >= need)
                .count() as i64;
            Some((hits, target))
        }
        "CharEvolvePhase" => {
            // param = [干员 id, 精英化阶段]：注意 param[0] 是干员而不是目标数量
            //（参考实现按 parseInt 解析会得到 NaN，这里按数据语义）。
            let char_id = param.first().map(String::as_str).unwrap_or("");
            let need = param_num(param, 1, 2);
            if char_id.is_empty() {
                return None;
            }
            let hit = ctx.chars.get_or_init(|| char_entries(state)).iter().any(|entry| {
                entry.id.as_deref() == Some(char_id)
                    && entry.phase >= need
            });
            Some((i64::from(hit), 1))
        }
        "GainSixStarGroupPoint" => {
            // param = [章节组（main_15/16/17）, 积分目标]；数据源 dungeon.sixStar.groups.<group>.point
            //（客户端 PlayerSixStarMilestone.point）。官方六星里程碑计点由通关事件累加，
            // 本仓暂不实现计点写入，故该模板只服务导入档 / 已有点数的存档。
            let group = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if group.is_empty() || target <= 0 {
                return None;
            }
            let point = state
                .get(&["dungeon", "sixStar", "groups", group, "point"])
                .and_then(|value| value.as_i64())?;
            Some((point, target))
        }
        "Rlv2KillWeather" => {
            counter_progress(ctx, state, template, param, param_num(param, 1, 0))
                .and_then(progress_pair)
        }
        "PermUpgrade" | "UseAlchemy" | "Rlv2Recruit" | "Rlv2PassZone" | "Rlv2FinishBattleWithSpecChar"
            if param.first().is_some_and(|theme| theme == "rogue_4") =>
        {
            let target_index = match template {
                "Rlv2PassZone" => 2,
                "Rlv2FinishBattleWithSpecChar" => 3,
                _ => 1,
            };
            counter_progress(ctx, state, template, param, param_num(param, target_index, 0))
                .and_then(progress_pair)
        }
        "Rlv2PassNode" => {
            // param = [主题, 节点数]。进度 = record.stageCnt 各关通关次数合计
            //（官服档 val 是达成时冻结值，当前合计只会更大；主题不存在 = 不处理）。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let stage_sum = ctx.rlv2_theme(state, theme)?.stage_sum;
            let passed = if theme == "rogue_4" {
                stage_sum.max(counter_progress(ctx, state, template, param, target)
                    .and_then(progress_pair).map(|(value, _)| value).unwrap_or(0))
            } else if theme == "rogue_2" {
                stage_sum.max(crate::rlv2::caerula::progress::progress(state, "passedNodes"))
            } else {
                stage_sum
            };
            Some((passed, target))
        }
        "Rlv2EndingCollect" => {
            // param = [主题, 结局种数]；官服文案限定「常规行动或实践者列表下」，
            // 因此只并集 NORMAL 与 MONTH_TEAM 两个模式的 endingCnt（EASY/CHALLENGE/HARD 不计）。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let row = ctx.rlv2_theme(state, theme)?;
            Some((row.ending_modes.len() as i64, target))
        }
        "Rlv2EndingWithModeGrade" if param.first().is_some_and(|theme| matches!(theme.as_str(), "rogue_2" | "rogue_4" | "rogue_6")) => {
            let target = param_num(param, 2, 0);
            if target <= 0 { return None; }
            let row = ctx.rlv2_theme(state, param.first()?)?;
            let best = param.get(1)?.split(',')
                .filter_map(|mode| row.ending_grade.get(mode))
                .copied().max().unwrap_or(0);
            Some((best, target))
        }
        "Rlv2PassZone" | "Rlv2CompleteNodeMission" | "Rlv2Recruit" | "Rlv2FinishBattleWithSpecChar"
            if param.first().is_some_and(|theme| theme == "rogue_2") =>
        {
            let (key, target) = match template {
                "Rlv2PassZone" => ("passedZone3", param_num(param, 2, 0)),
                "Rlv2CompleteNodeMission" => ("nodeMissions", param_num(param, 1, 0)),
                "Rlv2Recruit" => ("recruits", param_num(param, 1, 0)),
                _ => ("highmoreWins", param_num(param, 3, 0)),
            };
            (target > 0).then(|| (crate::rlv2::caerula::progress::progress(state, key), target))
        }
        "Rlv2UnlockBand" if param.first().is_some_and(|theme| theme == "rogue_2") => {
            let band = state.get(&["rlv2", "outer", "rogue_2", "collect", "band"])?;
            let count = band.as_object()?.iter().filter(|(id, row)| {
                crate::rlv2::caerula::progress::conditionally_unlocked_band(id)
                    && row["state"].as_i64() == Some(1)
            }).count();
            Some((count as i64, param_num(param, 1, 0)))
        }
        "Rlv2CollectRelic" => {
            // param = [主题, 收藏品数]；进度 = collect.relic 里 state == 2（已收进编目）的件数。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let row = ctx.rlv2_theme(state, theme)?;
            Some((row.relics_owned, target))
        }
        "Rlv2GetTeamReward" => {
            // param = [主题, 次数]；进度 = monthTeam.reward 的键数（不同实践者列表各一次）。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let row = ctx.rlv2_theme(state, theme)?;
            Some((row.team_rewards, target))
        }
        "Rlv2BpLevel" => {
            // param = [主题, 等级]；进度 = bp.point 按内容表 milestones 的 tokenNum 阈值换算出的等级。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let row = ctx.rlv2_theme(state, theme)?;
            let level = rlv2_bp_level(pkg, theme, row.bp_point);
            Some((level, target))
        }
        "Sbv2BattleFinishWithChar" | "Sbv2PassRiftCount" => {
            let index = if template == "Sbv2BattleFinishWithChar" { 2 } else { 1 };
            progress_pair(counter_progress(ctx, state, template, param, param_num(param, index, 0))?)
        }
        "Sbv2UpgradeBase" => {
            // param = [主题, 目标等级]；进度 = 驻扎地等级 base.baseLv（客户端 BaseInfo.baseLv）。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let topic = state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let level = topic.member("base").and_then(|base| base.get_i64("baseLv")).unwrap_or(0);
            Some((level, target))
        }
        "Sbv2FinishQuest" => {
            // param = [主题, 主线条件 id]；getMethod 是「完成全部主线剧情」，达成即 1/1。
            // Sbv2 的 quest.complete 存的是任务行 id（真实官服档 49 项里精确含 mainline3c），
            // 与参数完全同名，故精确相等即可；不存在 mainline3c_* 族，前缀匹配会放宽口径。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let cond = param.get(1).map(String::as_str).unwrap_or("");
            if theme.is_empty() || cond.is_empty() {
                return None;
            }
            state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let done = state.get(&["sandboxPerm", "template", "SANDBOX_V2", theme, "quest", "complete"])
                .as_ref().and_then(Value::as_array)
                .is_some_and(|list| list.iter().any(|item| item.as_str() == Some(cond)));
            Some((i64::from(done), 1))
        }
        "Sbv2UnlockCook" => {
            // param = [主题, 菜谱数]；进度 = cook.book 的键数（已解锁的食品调和配方）。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let count = state.object_len(&["sandboxPerm", "template", "SANDBOX_V2", theme, "cook", "book"])
                .unwrap_or(0) as i64;
            Some((count, target))
        }
        "Sbv2PlaceBuilding" => {
            // param = [主题, 建筑 id]；getMethod 指「摆放作战中心」，判指定建筑是否已放在
            // 主地图任一节点（main.stage.node[*].building[].key）；参数为空时退化为「任一建筑」。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let building_id = param.get(1).map(String::as_str).unwrap_or("");
            if theme.is_empty() {
                return None;
            }
            state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let placed = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "main", "stage", "node"])
                .is_some_and(|mut nodes| nodes.any(|(_, node)| {
                    node.get_value("building").as_ref().and_then(Value::as_array).is_some_and(|list| {
                        list.iter().any(|item| {
                            let key = item.get("key").and_then(Value::as_str).unwrap_or("");
                            building_id.is_empty() || key == building_id
                        })
                    })
                }));
            Some((i64::from(placed), 1))
        }
        "Sbv2PassRiftLevel" => {
            // param = [主题, 难度 id]；getMethod 指「完成一次难度等级 3 的百变陌域探索」。
            // riftInfo.difficultyLvMax 的键是陌域地图 id、值是最高通关难度等级；内容表
            // riftDifficultyData.difficulty_3={riftId:"random_dungeon_1",difficultyLevel:3}，
            // 而 hunt_difficulty_3 属于狩猎陌域（hunt_dungeon_1），与百变陌域不是同一体系。
            // 故只统计 random_dungeon_* 地图的最高难度，hunt_dungeon_* 不计入。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let difficulty = param.get(1).map(String::as_str).unwrap_or("");
            if theme.is_empty() {
                return None;
            }
            let need = difficulty
                .rsplit("_")
                .next()
                .and_then(|tail| tail.parse::<i64>().ok());
            state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let done = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "riftInfo", "difficultyLvMax"])
                .is_some_and(|mut levels| levels.any(|(id, level)| {
                    id.starts_with("random_dungeon_")
                        && need.is_none_or(|need| level.as_i64().is_some_and(|level| level >= need))
                }));
            Some((i64::from(done), 1))
        }
        "Sbv2CatchAnimal" => {
            // param = [主题, 目标只数, 分号分隔的动物 id 清单]。已捕获动物有两个落点：
            // ① main.stage.node[*].animal[].enemy[]——兽栏已放入的猎获动物（官方真实档 1002.json
            //    HOME 节点含 sandbox_1_animal_7 count=1，且该档 _09 已达成）；
            // ② build.animal——背包里的动物道具库存（同上真实档 6 键值全 0）。
            // 导入档仅能从兽栏和仓库取下界。新捕捉记录可能与这两处重叠。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let wanted: Vec<&str> = param
                .get(2)
                .map(String::as_str)
                .unwrap_or("")
                .split(";")
                .filter(|id| !id.is_empty())
                .collect();
            let in_wanted = |id: &str| wanted.is_empty() || wanted.contains(&id);
            state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let mut caught = 0i64;
            if let Some(nodes) = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "main", "stage", "node"]) {
                for (_, node) in nodes {
                    let Some(Value::Array(animals)) = node.get_value("animal") else {
                        continue;
                    };
                    for animal in animals {
                        let Some(enemies) = animal.get("enemy").and_then(Value::as_array) else {
                            continue;
                        };
                        for enemy in enemies {
                            let id = enemy.get("id").and_then(Value::as_str).unwrap_or("");
                            if !in_wanted(id) {
                                continue;
                            }
                            caught += enemy.get("count").and_then(Value::as_i64).unwrap_or(0);
                        }
                    }
                }
            }
            if let Some(book) = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "build", "animal"]) {
                for (id, count) in book {
                    if in_wanted(id) {
                        caught += count.as_i64().unwrap_or(0);
                    }
                }
            }
            let recorded = state.object_rows(&[crate::ext::EXT, "medal", "sandboxV2Catches", theme])
                .into_iter().flatten()
                .filter(|(id, _)| in_wanted(id))
                .filter_map(|(_, count)| count.as_i64())
                .fold(0i64, i64::saturating_add);
            Some((caught.max(recorded), target))
        }
        "Sbv2UnlockTech" => {
            // param = [主题, 科技节点数]；进度 = tech.unlock 的长度（已点亮技术脉络节点）。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let count = state.get(&["sandboxPerm", "template", "SANDBOX_V2", theme, "tech", "unlock"])
                .as_ref().and_then(Value::as_array).map_or(0, |items| items.len() as i64);
            Some((count, target))
        }
        "Sbv2SurviveDays" => {
            // param = [主题, 模式, 天数]；getMethod 是「单局险途测试演算生存 6 日」。
            // 险途最佳天数在 challenge.best.day（客户端 History.day；官方伪档 99999、真实档无
            // 险途记录时为 null）；当前进行中的险途局才读 main.game.day。
            // summary.SANDBOX_V2.<主题>.day/inChallenge 只是镜像，不作主来源。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let mode = param.get(1).map(String::as_str).unwrap_or("");
            let target = param_num(param, 2, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let topic = state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let history_best = topic.member("challenge")
                .and_then(|challenge| challenge.member("best")?.get_i64("day"))
                .unwrap_or(0);
            let running = if mode == "challenge"
                && topic.member("status").and_then(|status| status.get_value("isChallenge")) == Some(Value::Bool(true))
            {
                topic.member("main")
                    .and_then(|main| main.member("game")?.get_i64("day"))
                    .unwrap_or(0)
            } else {
                0
            };
            Some((history_best.max(running), target))
        }
        "Sbv2KillBoss" => {
            // param = [主题, 首领数]；进度 = base.bossKill 的长度（使生命值归零的无主地区块数）。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let count = state.get(&["sandboxPerm", "template", "SANDBOX_V2", theme, "base", "bossKill"])
                .as_ref().and_then(Value::as_array).map_or(0, |items| items.len() as i64);
            Some((count, target))
        }
        "Sbv3BaseUpgrade" => {
            // param = [主题, 目标等级]；进度 = 主题档的 base.level。
            //
            // 不能回退到 summary.SANDBOX_V3.<主题>.baseLv：官服真实档（2026-11-12 抓包）里
            // SANDBOX_V3.sandbox_2 整档为 null、summary.baseLv=1，而该勋章 val 是 [[0,5]]
            // ⇒ 官方只认主题档里的 base.level（无档 = 0），summary 是进局快照、不是勋章口径。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let level = ctx.sandbox_v3_topic(state, theme)
                .and_then(|topic| {
                    topic
                        .get("base")
                        .and_then(|base| base.get("level"))
                        .and_then(Value::as_i64)
                })
                .unwrap_or(0);
            Some((level.max(0), target))
        }
        "Sbv3QuestFinish" => {
            // param = [主题, 主线终点任务 id]；getMethod 是「完成全部主线剧情」。
            // Sbv3 的 quest.complete 存的是 questLine id（客户端默认档为 mainline1..4），不是任务 id；
            // 内容表 sandbox_perm_table 的 questData[<任务 id>].questLine 给出映射（如
            // mainline4_7.questLine=mainline4）。本仓数据层暂无字典嵌套读取器，故用「任务 id 去掉
            // 末段数字得 line id」的等价推导；同时也接受服务端直接写入任务 id 的形态，并兼容
            // pending 中该任务 state>=1（COMPLETED）的中间态。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let quest = param.get(1).map(String::as_str).unwrap_or("");
            if theme.is_empty() || quest.is_empty() {
                return None;
            }
            let line = quest
                .rsplit_once('_')
                .filter(|(_, tail)| !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()))
                .map(|(line, _)| line)
                .unwrap_or(quest);
            let topic = ctx.sandbox_v3_topic(state, theme)?;
            let group = topic.get("quest");
            let complete_done = group
                .and_then(|group| group.get("complete"))
                .and_then(Value::as_array)
                .is_some_and(|list| {
                    list.iter()
                        .filter_map(Value::as_str)
                        .any(|id| id == quest || id == line)
                });
            let pending_done = group
                .and_then(|group| group.get("pending"))
                .and_then(Value::as_array)
                .is_some_and(|list| {
                    list.iter().any(|item| {
                        item.get("id").and_then(Value::as_str) == Some(quest)
                            && item.get("state").and_then(Value::as_i64).unwrap_or(0) >= 1
                    })
                });
            Some((i64::from(complete_done || pending_done), 1))
        }
        "Sbv3BattleTaskCount" => {
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let progress = sandbox_v3_achievement(ctx, state, theme, "achieve_3_26", 50)?;
            Some((progress, target))
        }
        "Sbv3DungeonKillEnemyType" => {
            let theme = param.first()?.as_str();
            let min_level = param_num(param, 1, 0);
            let target = param_num(param, 3, 0);
            if param.get(2)?.as_str() != "BOSS" || target <= 0 {
                return None;
            }
            let progress = state.get(&["dnExt", "sandboxV3", theme, "dungeonBossKills"])?;
            let count = progress.as_object()?.iter()
                .filter(|(key, _)| key.parse::<i64>().is_ok_and(|level| level >= min_level))
                .map(|(_, value)| value.as_i64().unwrap_or(0))
                .fold(0i64, i64::saturating_add);
            Some((count, target))
        }
        "Sbv3ElectricScore" => {
            // param = [主题, 产能]；getMethod「能源产能达到 3000」。
            // 产能进度保存在主题成就，完成阈值为 4000。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let progress = sandbox_v3_achievement(ctx, state, theme, "achieve_2_3", 4000)?;
            Some((progress, target))
        }
        "Sbv3GainCookbook" => {
            // param = [主题, 食谱数]；进度 = inventory.cookbook 的长度（已解锁食谱）。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let topic = ctx.sandbox_v3_topic(state, theme)?;
            let count = topic
                .get("inventory")
                .and_then(|inventory| inventory.get("cookbook"))
                .and_then(Value::as_array)
                .map(|list| list.len() as i64)
                .unwrap_or(0);
            Some((count, target))
        }
        "Sbv3ClearDebris" => {
            // param = [主题, 地块数]；进度 = base.debris 的长度（每条是一个已清理地块坐标）。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let topic = ctx.sandbox_v3_topic(state, theme)?;
            let count = topic
                .get("base")
                .and_then(|base| base.get("debris"))
                .and_then(Value::as_array)
                .map(|list| list.len() as i64)
                .unwrap_or(0);
            Some((count, target))
        }
        "Sbv3DeployBuilding" => {
            // param = [主题, 建筑类型, 数量]；getMethod「累计部署 3 个装饰建筑」。
            // base.building 的键是已摆放建筑的 itemId（值是该建筑的坐标/朝向列表）；
            // 当前主题的装饰建筑 itemId 以 <主题>_building_base_decoration 开头。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let kind = param.get(1).map(String::as_str).unwrap_or("");
            let target = param_num(param, 2, 0);
            if theme.is_empty() || target <= 0 || kind != "DECORATION" {
                return None;
            }
            let prefix = format!("{theme}_building_base_decoration");
            let topic = ctx.sandbox_v3_topic(state, theme)?;
            let count = topic
                .get("base")
                .and_then(|base| base.get("building"))
                .and_then(Value::as_object)
                .map(|building| {
                    let mut hits = 0i64;
                    for (id, entries) in building {
                        if id.starts_with(&prefix) {
                            hits += entries.as_array().map_or(0, |entries| entries.len() as i64);
                        }
                    }
                    hits
                })
                .unwrap_or(0);
            Some((count, target))
        }
        "Sbv3PassDungeon" => {
            // param = [主题, 次数, 难度下限]；getMethod「累计建设 N 次待开发区」。进度 =
            // 导入档保留难度通关下界，新局按实际完成次数累计。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let min_level = param
                .get(2)
                .and_then(|value| value.parse::<i64>().ok())
                .unwrap_or(0);
            let topic = ctx.sandbox_v3_topic(state, theme)?;
            let mut cleared = 0i64;
            if let Some(map) = topic
                .get("dungeon")
                .and_then(|dungeon| dungeon.get("difficulty"))
                .and_then(Value::as_object)
            {
                for (id, entry) in map {
                    let level = id
                        .rsplit("_")
                        .next()
                        .and_then(|tail| tail.parse::<i64>().ok())
                        .unwrap_or(min_level);
                    if level < min_level {
                        continue;
                    }
                    if entry.get("state").and_then(Value::as_i64).unwrap_or(0) >= 2 {
                        cleared += 1;
                    }
                }
            }
            if let Some(counts) = state.get(&["dnExt", "sandboxV3", theme, "dungeonClears"]) {
                let count = counts.as_object().into_iter().flatten()
                    .filter(|(key, _)| key.parse::<i64>().is_ok_and(|level| level >= min_level))
                    .map(|(_, value)| value.as_i64().unwrap_or(0))
                    .fold(0i64, i64::saturating_add);
                cleared = cleared.max(count);
            }
            Some((cleared, target))
        }
        "Sbv3TechUnlock" => {
            // param = [主题, 节点数]；进度 = tech.unlock 的长度（已点亮统筹系统节点）。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let topic = ctx.sandbox_v3_topic(state, theme)?;
            let count = topic
                .get("tech")
                .and_then(|tech| tech.get("unlock"))
                .and_then(Value::as_array)
                .map(|list| list.len() as i64)
                .unwrap_or(0);
            Some((count, target))
        }
        "CharFavorCount" => {
            let need = param_num(param, 1, 200);
            let counts = ctx.favor.get_or_insert_with(|| {
                let chars = ctx.chars.get_or_init(|| char_entries(state));
                super::favor::percent_counts(pkg, chars.iter().map(|entry| entry.favor_points))
            });
            let hits = counts.iter().filter(|(percent, _)| *percent >= need).map(|(_, count)| count).sum();
            Some((hits, param_num(param, 0, 0)))
        }
        "MissionCompleteSome" => {
            // param = [分号分隔的任务列表, 需要数量]；目标取 param[1]（列表长度只是可选任务总数）。
            let raw = param.first().map(String::as_str).unwrap_or("");
            if raw.contains(';') {
                let original = raw.starts_with("13sreActivity_")
                    && crate::act13side::reward_period_id(pkg, now) == Some(crate::act13side::ORIGINAL);
                let mut total = 0;
                let mut hits = 0;
                for id in raw.split(';').filter(|id| !id.is_empty()) {
                    total += 1;
                    let claimed = if original {
                        id.strip_prefix("13sreActivity_").is_some_and(|suffix| {
                            ctx.claimed.contains(&format!("13sideActivity_{suffix}"))
                        })
                    } else {
                        ctx.claimed.contains(id)
                    };
                    hits += i64::from(claimed);
                }
                let target = param_num(param, 1, total);
                Some((hits, target))
            } else {
                Some((ctx.claimed.len() as i64, param_num(param, 0, 0)))
            }
        }

        "CrisisV2NodeSome" => {
            // param = [赛季 id, 分号分隔的节点清单（<地图 id>^<节点键>）, 目标节点数]。
            // 「达成」按存档 state ≥ 1 计（ACTIVED 待领取也算，与参考实现阈值一致）：
            // 主测试地在 permanent.{challenge,runePack,reward}，轮换测试地在 temporary.<map>.challenge。
            let season_id = param.first().map(String::as_str).unwrap_or("");
            let nodes = param.get(1).map(String::as_str).unwrap_or("");
            if season_id.is_empty() || nodes.is_empty() {
                return None;
            }
            if ctx.crisis_v2.is_none() {
                ctx.crisis_v2 = Some(load_crisis_v2(state));
            }
            let Some(season) = ctx.crisis_v2.as_ref().and_then(|map| map.get(season_id)) else {
                return None;
            };
            let permanent_map = ctx.defs.crisis_perm_maps.get(season_id).map(String::as_str);
            let mut hits = 0i64;
            let mut listed = 0i64;
            for node in nodes.split(';').filter(|node| !node.is_empty()) {
                listed += 1;
                let Some((map_id, key)) = node.split_once('^') else {
                    continue;
                };
                let done = if permanent_map == Some(map_id) {
                    season.permanent_challenge.contains(key)
                        || season.rune_pack.contains(key)
                        || season.reward_done.contains(key)
                } else {
                    season
                        .temp_challenge
                        .get(map_id)
                        .is_some_and(|done| done.contains(key))
                };
                if done {
                    hits += 1;
                }
            }
            Some((hits, param_num(param, 2, listed)))
        }
        "CrisisV2DimScoreTotal" | "CrisisV2DimScoreSome" => {
            // param = [赛季 id, 主测试地关卡 id（level_ 前缀）, 维度表, 分数门槛]；目标恒 1。
            // DimScoreTotal = 「单局各维之和 ≥ 门槛」，读取最佳单局完整分数组。
            // DimScoreSome = 「任一维历史最高 ≥ 门槛」，读取各维历史最高。
            let season_id = param.first().map(String::as_str).unwrap_or("");
            let raw_map = param.get(1).map(String::as_str).unwrap_or("");
            let map_id = raw_map.strip_prefix("level_").unwrap_or(raw_map);
            let need = param.get(3).and_then(|raw| raw.trim().parse::<i64>().ok());
            if season_id.is_empty() || map_id.is_empty() {
                return None;
            }
            let Some(need) = need else {
                return None;
            };
            if need <= 0 {
                return None;
            }
            if ctx.crisis_v2.is_none() {
                ctx.crisis_v2 = Some(load_crisis_v2(state));
            }
            let Some(season) = ctx.crisis_v2.as_ref().and_then(|map| map.get(season_id)) else {
                return None;
            };
            let permanent_map = ctx.defs.crisis_perm_maps.get(season_id).map(String::as_str);
            let dims = if permanent_map == Some(map_id) {
                Some(if template == "CrisisV2DimScoreTotal" {
                    &season.score_total
                } else {
                    &season.score_single
                })
            } else {
                season.temp_scores.get(map_id)
            };
            let Some(dims) = dims else {
                return None;
            };
            if dims.is_empty() {
                return None;
            }
            let reached = if template == "CrisisV2DimScoreTotal" {
                dims.iter().sum::<i64>()
            } else {
                dims.iter().copied().max().unwrap_or(0)
            };
            Some((i64::from(reached >= need), 1))
        }
        "CrisisTaskSome" => {
            // param = [赛季 id, 分号分隔的常驻任务 id 清单, 目标任务数]；
            // 领取奖励后计入完成数。
            let season_id = param.first().map(String::as_str).unwrap_or("");
            let tasks = param.get(1).map(String::as_str).unwrap_or("");
            if season_id.is_empty() || tasks.is_empty() {
                return None;
            }
            if ctx.crisis_v1.is_none() {
                ctx.crisis_v1 = Some(load_crisis_v1(state));
            }
            let Some(season) = ctx.crisis_v1.as_ref().and_then(|map| map.get(season_id)) else {
                return None;
            };
            let hits = tasks
                .split(';')
                .filter(|task| !task.is_empty())
                .filter(|task| season.tasks_done.contains(*task))
                .count() as i64;
            Some((hits, param_num(param, 2, 0)))
        }
        "CrisisTempClearSome" => {
            let season_id = param.first()?;
            let rotations = param.get(1)?;
            let completed = crate::ext::ext_get(state, &["crisis", "v1Progress", season_id, "completedRotations"])?;
            let hits = rotations.split(';').filter(|round| completed[*round].as_bool() == Some(true)).count() as i64;
            Some((hits, param_num(param, 2, 0)))
        }
        "CrisisUnlockPermRuneSome" => {
            // param = [赛季 id, 分号分隔的 3 级词条 id 清单, 目标词条数]；
            // 合约状态最低位代表已解锁。
            let season_id = param.first().map(String::as_str).unwrap_or("");
            let runes = param.get(1).map(String::as_str).unwrap_or("");
            if season_id.is_empty() || runes.is_empty() {
                return None;
            }
            if ctx.crisis_v1.is_none() {
                ctx.crisis_v1 = Some(load_crisis_v1(state));
            }
            let Some(season) = ctx.crisis_v1.as_ref().and_then(|map| map.get(season_id)) else {
                return None;
            };
            let hits = runes
                .split(';')
                .filter(|rune| !rune.is_empty())
                .filter(|rune| season.rune_levels.get(*rune).is_some_and(|mask| mask & 1 != 0))
                .count() as i64;
            Some((hits, param_num(param, 2, 0)))
        }
        "TotalSimpleTokenCount" => {
            // param = [活动 id, 战斗统计键, 目标计数, (排除关卡清单)]：累计触发次数达目标。
            counter_progress(ctx, state, template, param, param_num(param, 2, 0))
                .and_then(progress_pair)
        }
        "PassStageKilledTotal" => {
            // param = [通关门槛, 关卡清单, 敌人清单, 目标击杀数]：累计击杀清单内敌人达目标。
            counter_progress(ctx, state, template, param, param_num(param, 3, 0))
                .and_then(progress_pair)
        }
        "ActivityKilledTotal" => {
            // param = [活动, 敌人清单(;), 目标击杀数]
            counter_progress(ctx, state, template, param, param_num(param, 2, 0))
                .and_then(progress_pair)
        }
        "ActivityBattleHeal" => {
            // param = [活动, 目标治疗量]
            counter_progress(ctx, state, template, param, param_num(param, 1, 0))
                .and_then(progress_pair)
        }
        "ActivityHoldTaichi" if crate::act9d0::rewarding(pkg, param.first()?, now) => {
            counter_progress(ctx, state, template, param, param_num(param, 1, 0))
                .and_then(progress_pair)
        }
        "ActivityCutTree" | "ActivityConfinementTotal" | "Act25SideSimpleEventAtLeast" => {
            // param = [活动, 装置/统计键, 目标累计数]
            counter_progress(ctx, state, template, param, param_num(param, 2, 0))
                .and_then(progress_pair)
        }
        "ActVecBreakV2SimpleEventAtLeast" => {
            // param = [活动, 未解析参数位(1/3), 统计键, 目标累计数]
            counter_progress(ctx, state, template, param, param_num(param, 3, 0))
                .and_then(progress_pair)
        }
        "CrisisUseAssist" | "CrisisV2UseAssist" | crate::act46side::MEDAL_TEMPLATE => {
            counter_progress(ctx, state, template, param, param_num(param, 1, 0))
                .and_then(progress_pair)
        }
        crate::act38side::MEDAL_TEMPLATE => Some((
            crate::act38side::medal_progress(state, pkg, now, param.first()?)?,
            param_num(param, 1, 0),
        )),
        "CrisisStageScoreBeforeTime" => {
            // param = [赛季 id, 关卡 id, 分数门槛, 截止时间戳]：赛季历史最高单场风险等级
            // >= 门槛且当前时刻不晚于截止时间即达成（deadline <= 0 表示不限时）。
            // 不校验关卡：存档只有赛季永久点数，没有逐关记录（slice120 风险 §8）。
            let season_id = param.first().map(String::as_str).unwrap_or("");
            let threshold = param_num(param, 2, 0);
            let deadline = param
                .get(3)
                .and_then(|raw| raw.trim().parse::<i64>().ok())
                .unwrap_or(0);
            if season_id.is_empty() || threshold <= 0 {
                return None;
            }
            if ctx.crisis_points.is_none() {
                ctx.crisis_points = Some(load_crisis_points(state));
            }
            let Some((permanent, _temporary)) = ctx
                .crisis_points
                .as_ref()
                .and_then(|map| map.get(season_id).copied())
            else {
                return None;
            };
            let in_window = deadline <= 0 || now <= deadline;
            Some((i64::from(in_window && permanent >= threshold), 1))
        }
        "RecalRuneStageScoreSome" => {
            // param = [赛季 id, 关卡 id, 分数门槛]：该关历史最高分 record >= 门槛即达成。
            // 存档路径与 recal_rune.rs ensure_stage_entry 一致。
            let season_id = param.first().map(String::as_str).unwrap_or("");
            let stage_id = param.get(1).map(String::as_str).unwrap_or("");
            let threshold = param_num(param, 2, 0);
            if season_id.is_empty() || stage_id.is_empty() || threshold <= 0 {
                return None;
            }
            let record = state
                .get(&[
                    "recalRune",
                    "seasons",
                    season_id,
                    "stage",
                    stage_id,
                    "record",
                ])
                .and_then(|value| value.as_i64())
                .unwrap_or(0);
            Some((i64::from(record >= threshold), 1))
        }
        "CampaignsDiamondLimit" => {
            // param = [本周合成玉上限]：官方在剿灭扫荡结算时写 val=本周上限（绝对量）。
            // 回算收紧为「分区存在 + 有参战记录 + 上限 >= 目标」，避免新号仅 getInfo
            // 建键就发章（slice120 裁决 b）。
            let target = param_num(param, 0, 0);
            if target <= 0 {
                return None;
            }
            let Some(Value::Object(root)) = state.get(&["campaignsV2"]) else {
                return None;
            };
            let participated = root
                .get("campaignCurrentFee")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                > 0
                || root
                    .get("instances")
                    .and_then(Value::as_object)
                    .map(|instances| {
                        instances.values().any(|entry| {
                            entry.get("maxKills").and_then(Value::as_i64).unwrap_or(0) > 0
                        })
                    })
                    .unwrap_or(false);
            if !participated {
                return None;
            }
            let total_fee = match root.get("campaignTotalFee").and_then(Value::as_i64) {
                Some(value) if value > 0 => value,
                _ => 1800,
            };
            Some((total_fee, target))
        }
        "ActivityUnlockSiracusaArea" => {
            // param = [分号分隔的区域 id 清单, 目标数量]；`siracusaMap.area` 里值 > 0 的区域
            // 视为已解锁（真实档 9/9，与官服 val=[[9,9]] 零差异）。
            let wanted = split_stat_list(param.first().map(String::as_str).unwrap_or(""));
            if wanted.is_empty() {
                return None;
            }
            let target = match param_num(param, 1, 0) {
                value if value > 0 => value,
                _ => wanted.len() as i64,
            };
            let Some(Value::Object(area)) = state.get(&["siracusaMap", "area"]) else {
                return None;
            };
            let progress = wanted
                .iter()
                .filter(|id| area.get(id.as_str()).and_then(Value::as_i64).unwrap_or(0) > 0)
                .count() as i64;
            Some((progress, target))
        }
        "Act25SideFinInvestigation" => {
            let edition = crate::act25side::content::edition_at(pkg, now, true)?;
            let target = param_num(param, 0, 0);
            (target > 0).then(|| (crate::act25side::completed_areas(state, edition), target))
        }
        "ActivityLikeOperaComment" => {
            // param = [目标点赞数]；进度 = `siracusaMap.opera.like` 的键数（真实档 10/10）。
            let target = param_num(param, 0, 0);
            if target <= 0 {
                return None;
            }
            let Some(Value::Object(like)) = state.get(&["siracusaMap", "opera", "like"]) else {
                return None;
            };
            Some((like.len() as i64, target))
        }
        "ActivityTechTreeActive" => {
            crate::act17side::medal_group(pkg, now)?;
            let wanted = split_stat_list(param.first().map(String::as_str).unwrap_or(""));
            if wanted.is_empty() {
                return None;
            }
            let target = match param_num(param, 1, 0) {
                value if value > 0 => value,
                _ => wanted.len() as i64,
            };
            let Some(Value::Object(trees)) = state.get(&["deepSea", "techTrees"]) else {
                return None;
            };
            let progress = wanted
                .iter()
                .filter(|id| trees.get(id.as_str()).and_then(|tree| tree["state"].as_i64()) == Some(2))
                .count() as i64;
            Some((progress, target))
        }
        "ActivityTreasureGain" => {
            let wanted = split_stat_list(param.first().map(String::as_str).unwrap_or(""));
            if wanted.is_empty() {
                return None;
            }
            let target = match param_num(param, 1, 0) {
                value if value > 0 => value,
                _ => wanted.len() as i64,
            };
            let progress = crate::act17side::medal_treasure_count(state, pkg, now, &wanted)?;
            Some((progress, target))
        }
        "CharmUnlock" => {
            // param = [分号分隔的标志物 id 清单, 目标数量]；官服语义是**活动期内新解锁**的标志物数，
            // 不是拥有量：真实存档 `charm.charms` 恰好 48 键 = 清单全部 id（值全为 1），官服 val
            // 却是 [[1,48]] fts=-1（2026-11-12 官服存档对拍）。按拥有量回算会把这两枚一律点亮，
            // 属于确定性误达成。存档里没有「获得时间」、本仓也没有解锁标志物的事件端点 ⇒
            // 无法重算，退出回算保留存档原值（等有事件源再按活动窗口累加）。
            None
        }
        "GainCarAccessories" => None,
        "ActivityFinishCharCardTask" => {
            // param = [目标角色数]；进度 = `siracusaMap.card` 里「全部任务环 state==3」的角色数
            // （真实档 10/10，与第二枚官服 val=[[10,10]] 一致；第一枚官服 [[7,7]] 是事件时点
            // 冻结值——回算只会更高，已达成条目因 `fts>0` 冻结不受影响，记 WEAK）。
            let target = param_num(param, 0, 0);
            if target <= 0 {
                return None;
            }
            let Some(Value::Object(cards)) = state.get(&["siracusaMap", "card"]) else {
                return None;
            };
            let mut progress = 0i64;
            for card in cards.values() {
                let Some(rings) = card.get("taskRing").and_then(Value::as_object) else {
                    continue;
                };
                if rings.is_empty() {
                    continue;
                }
                let finished = rings
                    .values()
                    .all(|ring| ring.get("state").and_then(Value::as_i64).unwrap_or(0) >= 3);
                if finished {
                    progress += 1;
                }
            }
            Some((progress, target))
        }
        "ActVecBreakV2PassStageBeforeTime" => {
            // param = [活动 id, 通关门槛, 分号分隔的核心突破关卡清单, 截止时间戳]；语义是
            // 「在活动开始一周内 3★ 完成全部核心突破关」，因此目标 = 清单关数（数据没有单独的目标位）。
            // 截止时间之后的同步不再处理：既不可能再达成，也不把已有 val 改小（进度只增不减由
            // refresh 保证，这里直接返回 None 保留存档原值）。
            let gate = param_num(param, 1, 3).max(2);
            let wanted = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            if wanted.is_empty() {
                return None;
            }
            let deadline = param
                .get(3)
                .and_then(|raw| raw.trim().parse::<i64>().ok())
                .unwrap_or(0);
            if deadline > 0 && now > deadline {
                return None;
            }
            if state.get(&["dungeon", "stages"]).is_none() {
                return None;
            }
            let progress = wanted
                .iter()
                .filter(|id| {
                    state
                        .get_i64(&["dungeon", "stages", id.as_str(), "state"])
                        .unwrap_or(0)
                        >= gate
                })
                .count() as i64;
            Some((progress, wanted.len() as i64))
        }
        "ActVecBreakV2PassStageWithBuff" => {
            // param = [通关门槛, 分号分隔的核心突破关卡清单, 目标数量, 分号分隔的允许补给 rune 清单]；
            // 语义「活动期间 3★ 完成全部核心突破关，且首通时携带的战备补给都在允许集合内」。
            // 本仓在 vec_break 进攻首通时把开战瞬间的 activatedBuff 快照写进
            // dnExt.vecBreak.medalClear.<stageId>，这里只做集合判定：
            // - 缺记录（旧档 / 非 vecBreak 路径通关）= 未达成，不回算；
            // - 快照越界 = 该关永久不计（重打不是首通，官服同样不可补救）。
            let mut index = 0usize;
            while index < param.len() && param[index].trim().parse::<i64>().is_err() {
                index += 1;
            }
            let wanted = split_stat_list(param.get(index + 1).map(String::as_str).unwrap_or(""));
            let allowed = split_stat_list(param.get(index + 3).map(String::as_str).unwrap_or(""));
            if wanted.is_empty() || allowed.is_empty() {
                return None;
            }
            let target = match param_num(param, index + 2, 0) {
                value if value > 0 => value,
                _ => wanted.len() as i64,
            };
            let progress = wanted
                .iter()
                .filter(|id| {
                    crate::vec_break::stored_medal_clear(state, id)
                        .map(|snapshot| {
                            snapshot
                                .iter()
                                .all(|rune| allowed.iter().any(|known| known == rune))
                        })
                        .unwrap_or(false)
                })
                .count() as i64;
            Some((progress, target))
        }
        _ => None,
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

struct StageList {
    ids: Vec<String>,
    halfidle: bool,
    activity_owned: bool,
}

impl StageList {
    fn parse(pkg: &Package, raw: &str) -> Self {
        let ids: Vec<_> = raw.split(';')
            .filter(|id| !id.trim().is_empty())
            .map(str::to_owned)
            .collect();
        let halfidle = ids.iter().all(|id| crate::halfidle::stage_belongs(id));
        let activity_owned = !halfidle && ids.iter().any(|id| {
            stage_activity_id(id).is_some() || stage_activity(pkg, id).is_some()
        });
        Self { ids, halfidle, activity_owned }
    }
}

fn story_ids(pkg: &Package, group: &str) -> Option<HashSet<String>> {
    let review = pkg.record("story_review_table", "StoryReviews", group)?;
    let stories = review.list("InfoUnlockDatas")?;
    Some(
        (0..stories.len())
            .filter_map(|index| stories.table(index))
            .filter_map(|story| story.str("StoryId"))
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MedalActivity {
    Casimir,
    Dossoles,
    Wolumonde,
    IdealCity,
    Act19side,
    Siracusano,
    Tuning,
    Volcano,
    LoneTrail,
    Firework,
    Gunsmith,
    Ruin,
    Snow,
    Halfidle,
    AutochessObjectives,
    Other,
}

impl MedalActivity {
    fn of(medal_id: &str) -> Self {
        match medal_id {
            _ if medal_id.starts_with("medal_activity_13d5_") => Self::Casimir,
            _ if medal_id.starts_with("medal_activity_12side_") => Self::Dossoles,
            _ if medal_id.starts_with("medal_activity_11d0_") => Self::Wolumonde,
            _ if medal_id.starts_with("medal_activity_20side_") => Self::IdealCity,
            _ if medal_id.starts_with("medal_activity_19side_") => Self::Act19side,
            _ if medal_id.starts_with("medal_activity_21side_") => Self::Siracusano,
            _ if medal_id.starts_with("medal_activity_29side_") => Self::Tuning,
            _ if medal_id.starts_with("medal_activity_27side_") => Self::Volcano,
            _ if medal_id.starts_with("medal_activity_25side_") => Self::LoneTrail,
            _ if act38side::is_medal(medal_id) => Self::Firework,
            _ if medal_id.starts_with("medal_activity_42side_") => Self::Gunsmith,
            _ if act44side::is_medal(medal_id) => Self::Ruin,
            _ if act46side::is_medal(medal_id) => Self::Snow,
            _ if medal_id.starts_with("medal_activity_1vhalfidle_") => Self::Halfidle,
            _ if medal_id == "medal_activity_1vautochess_01" => Self::AutochessObjectives,
            _ => Self::Other,
        }
    }
}

struct MedalDef {
    activity: MedalActivity,
    roster_slot: Option<usize>,
    counter_key: Option<String>,
    stages: Option<Box<StageList>>,
    story_ids: Option<Box<HashSet<String>>>,
    id: String,
    template: String,
    params: Vec<String>,
    pre: Vec<String>,
    has_reward_group: bool,
}

struct MedalDefs {
    roster_count: usize,
    rows: Vec<MedalDef>,
    positions: HashMap<String, usize>,
    baseline_keys: Vec<String>,
    tower_levels: HashMap<String, (i64, i64)>,
    crisis_perm_maps: HashMap<String, String>,
}

#[derive(Clone, Copy, PartialEq)]
enum SavedMedal {
    Missing,
    Pending,
    Finished,
}

impl MedalDefs {
    fn saved_entries(&self, state: &mut PlayerState) -> Vec<SavedMedal> {
        // 重复定义会在同一轮观察先前的写入，保留逐条读取。
        if self.positions.len() != self.rows.len() {
            return Vec::new();
        }
        let mut entries = vec![SavedMedal::Missing; self.rows.len()];
        if let Some(rows) = state.object_rows(&["medal", "medals"]) {
            for (id, row) in rows {
                if let Some(&index) = self.positions.get(id.as_ref()) {
                    // 进度达标但尚无完成时间的勋章仍需结算和通知。
                    entries[index] = if row.get_i64("fts").is_some_and(|fts| fts > 0) {
                        SavedMedal::Finished
                    } else {
                        SavedMedal::Pending
                    };
                }
            }
        }
        entries
    }
}

impl std::ops::Deref for MedalDefs {
    type Target = [MedalDef];

    fn deref(&self) -> &Self::Target {
        &self.rows
    }
}

type MedalDefsKey = (bool, bool, Option<&'static str>, bool, bool, bool, bool);

type MedalCache = Mutex<Option<(MedalDefsKey, Arc<MedalDefs>)>>;

/// 同步时需遍历全部勋章，按内容包缓存解析结果。
fn medal_defs(package: &Package, now: i64) -> Arc<MedalDefs> {
    let original_casimir =
        crate::act13d5::edition_at(package, now, true) == Some(crate::act13d5::ORIGINAL);
    let original_lone_trail =
        crate::act25side::content::edition_at(package, now, true) == Some(crate::act25side::content::ORIGINAL);
    let firework_edition = crate::act38side::edition_at(package, now, true);
    let original_gunsmith = crate::act42side::content::edition_at(package, now, true)
        == Some(crate::act42side::content::ORIGINAL);
    let original_ruin =
        crate::act44side::edition_at(package, now, true) == Some(crate::act44side::ORIGINAL);
    let original_snow =
        crate::act46side::edition_at(package, now, true) == Some(crate::act46side::ORIGINAL);
    let original_taichi = crate::act9d0::rewarding(package, "act16d5", now);
    let key = (
        original_casimir,
        original_lone_trail,
        firework_edition,
        original_gunsmith,
        original_ruin,
        original_snow,
        original_taichi,
    );
    let cache = package.cached_projection(MedalCache::default);
    if let Ok(guard) = cache.lock() {
        if let Some((cached, defs)) = guard.as_ref() {
            if *cached == key {
                return Arc::clone(defs);
            }
        }
    }
    let mut defs = Vec::new();
    let mut roster_count = 0;
    if let Some(keys) = package.keys(MEDAL_TABLE, MEDAL_CONTAINER) {
        for id in keys {
            let Some(rec) = package.record(MEDAL_TABLE, MEDAL_CONTAINER, &id) else {
                continue;
            };
            let mut params = str_list(&rec, "UnlockParam");
            if original_casimir {
                crate::act13d5::original_medal_params(&id, &mut params);
            }
            if original_lone_trail {
                lone_trail_original_params(package, &id, &mut params);
            }
            if let Some(edition) = firework_edition {
                act38side::edition_params(package, edition, &id, &mut params);
            }
            if original_gunsmith {
                gunsmith_original_params(package, &id, &mut params);
            }
            if original_ruin {
                act44side::original_params(package, &id, &mut params);
            }
            if original_snow {
                act46side::original_params(package, &id, &mut params);
            }
            if original_taichi && id == "medal_activity_16d5_02" {
                params = vec!["act16d5".into(), "300".into()];
            }
            let template = rec.str("Template").unwrap_or("");
            let stages = match (template, params.get(1)) {
                ("PassStageSome", Some(raw)) => Some(Box::new(StageList::parse(package, raw))),
                _ => None,
            };
            // 仅限输入为 troop.chars 和内容包的模板，业务时间和其他分区不得参与。
            let roster_slot = match template {
                "CharNum" | "GotChars" | "GotCharsBeforeTime" | "CharEvolveCount"
                | "CharEvolvePhase" | "CharPotential" | "CharSkillCount"
                | "CharSkillSpecCount" | "CharFavorCount" => {
                    let slot = roster_count;
                    roster_count += 1;
                    Some(slot)
                }
                _ => None,
            };
            defs.push(MedalDef {
                activity: MedalActivity::of(&id),
                roster_slot,
                id,
                stages,
                story_ids: if template == "UnlockStoryGroup" {
                    params.first().and_then(|group| story_ids(package, group)).map(Box::new)
                } else {
                    None
                },
                counter_key: counter_key(template, &params),
                template: template.to_string(),
                params,
                pre: str_list(&rec, "PreMedalIdList"),
                has_reward_group: rec
                    .list("MedalRewardGroup")
                    .map(|groups| groups.len() > 0)
                    .unwrap_or(false),
            });
        }
    }
    let baseline_keys = baseline_keys(&defs, &activity_consumption::Targets::for_package(package));
    let defs = Arc::new(MedalDefs {
        roster_count,
        tower_levels: load_tower_levels(package),
        crisis_perm_maps: crisis_v2_permanent_maps(&defs),
        positions: defs.iter().enumerate().map(|(i, def)| (def.id.clone(), i)).collect(),
        rows: defs,
        baseline_keys,
    });
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((key, Arc::clone(&defs)));
    }
    defs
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

#[derive(Clone, Copy)]
enum MedalScope<'a> {
    All,
    StoryGroup(&'a str),
    RecalRuneStage { season: &'a str, stage: &'a str },
    CounterTemplate(&'a str),
    CrisisV1(&'a str),
    CrisisV2(&'a str),
    ActivityShop(&'a str),
    Ids(&'a [&'a str]),
    ArkOdc(&'a str),
    Newspaper(&'a str),
    Firework,
    Gunsmith,
    Informant,
    Act44SideMissions,
    CasimirProgress,
    Act13Side,
    Tuning,
    Wolumonde,
    Dossoles,
    DeepSea,
    Act19Side,
    Siracusano,
    LoneTrail,
    Carving,
    Act45SideCharacter,
    Volcano,
    Rl04Progress,
    Rl02Progress,
    Rl06Ending,
    SandboxV2(&'a str),
}

impl MedalScope<'_> {
    fn is_full(self) -> bool {
        matches!(self, Self::All)
    }

    fn needs_baselines(self) -> bool {
        !matches!(
            self,
            Self::StoryGroup(_)
                | Self::RecalRuneStage { .. }
                | Self::Ids(_)
                | Self::ArkOdc(_)
                | Self::Newspaper(_)
                | Self::Firework
                | Self::Informant
                | Self::Act44SideMissions
                | Self::CasimirProgress
                | Self::Act13Side
                | Self::Tuning
                | Self::Dossoles
                | Self::DeepSea
                | Self::Volcano
                | Self::Act45SideCharacter
                | Self::Rl06Ending
                | Self::Rl02Progress
        )
    }

    fn includes(
        self,
        pkg: &Package,
        def: &MedalDef,
        consumption: &activity_consumption::Targets,
    ) -> bool {
        match self {
            Self::All => true,
            Self::StoryGroup(group) => {
                def.template == "UnlockStoryGroup"
                    && def.params.first().map(String::as_str) == Some(group)
            }
            Self::RecalRuneStage { season, stage } => {
                def.template == "RecalRuneStageScoreSome"
                    && def.params.first().map(String::as_str) == Some(season)
                    && def.params.get(1).map(String::as_str) == Some(stage)
            }
            Self::Ids(ids) => ids.contains(&def.id.as_str()),
            Self::ArkOdc(topic) => {
                def.template == ARKODC_VAR_MEDAL
                    && def.params.first().is_some_and(|id| id == topic)
            }
            Self::Newspaper(activity_id) => {
                matches!(
                    def.template.as_str(),
                    crate::act55side::MEDAL_ALL | crate::act55side::MEDAL_SCORE
                ) && def.params.first().is_some_and(|id| id == activity_id)
            }
            Self::Firework => def.template == crate::act38side::MEDAL_TEMPLATE
                || matches!(def.id.as_str(), "medal_activity_38side_02" | "medal_activity_38side_05"),
            Self::Informant => def.template == crate::act44side::MEDAL_TEMPLATE
                && !def.id.starts_with("medal_activity_27side_"),
            Self::Gunsmith => def.id.starts_with("medal_activity_42side_"),
            Self::Act44SideMissions => act44side::is_mission_medal(&def.id),
            Self::CasimirProgress => matches!(
                def.id.as_str(),
                "medal_activity_13d5_07" | "medal_activity_13d5_08" | "medal_activity_13d5_09"
            ),
            Self::Act13Side => def.id.starts_with("medal_activity_13side_"),
            Self::Tuning => matches!(
                def.template.as_str(),
                crate::act29side::MEDAL_FORMS | crate::act29side::MEDAL_DAILY
            ) || matches!(def.id.as_str(), "medal_activity_29side_02" | "medal_activity_29side_05"),
            Self::Wolumonde => def.id.starts_with("medal_activity_11d0_"),
            Self::Dossoles => def.id.starts_with("medal_activity_12side_") && def.template != "ActivityCoinCost",
            Self::DeepSea => matches!(def.template.as_str(), "ActivityTechTreeActive" | "ActivityTreasureGain")
                || def.id == "medal_activity_17side_03",
            Self::Act19Side => def.id.starts_with("medal_activity_19side_"),
            Self::Siracusano => def.id.starts_with("medal_activity_21side_"),
            Self::LoneTrail => def.id.starts_with("medal_activity_25side_"),
            Self::Carving => def.template == crate::act35side::MEDAL_TEMPLATE,
            Self::Act45SideCharacter => def.id == "medal_hidden_45side_01",
            Self::Volcano => def.id.starts_with("medal_activity_27side_"),
            Self::CounterTemplate(template) => {
                def.template == template && def.counter_key.is_some()
            }
            Self::CrisisV1(season_id) => {
                matches!(def.template.as_str(), "CrisisStageScoreSome" | "CrisisStageScoreBeforeTime"
                    | "CrisisTaskSome" | "CrisisUnlockPermRuneSome" | "CrisisTempClearSome" | "CrisisUseAssist")
                    && def.params.first().is_some_and(|id| id == season_id)
            }
            Self::CrisisV2(season_id) => {
                matches!(def.template.as_str(), "CrisisV2NodeSome" | "CrisisV2DimScoreTotal"
                    | "CrisisV2DimScoreSome" | "CrisisV2UseAssist")
                    && def.params.first().is_some_and(|id| id == season_id)
            }
            Self::Rl04Progress => def.params.first().is_some_and(|theme| theme == "rogue_4"),
            Self::Rl02Progress => def.params.first().is_some_and(|theme| theme == "rogue_2"),
            Self::Rl06Ending => {
                matches!(def.template.as_str(), "Rlv2EndingCollect" | "Rlv2EndingWithModeGrade")
                    && def.params.first().is_some_and(|theme| theme == "rogue_6")
            }
            Self::SandboxV2(topic) => def.template.starts_with("Sbv2")
                && def.params.first().is_some_and(|id| id == topic),
            Self::ActivityShop(shop) => {
                def.template == "ActivityCoinCost"
                    && ((shop == "shop_act11d0" && def.id == "medal_activity_11d0_09")
                        || (def.id == "medal_activity_12side_05" && crate::act12side::is_shop(shop))
                        || (shop == "shop_act13side" && def.id == "medal_activity_13side_06")
                        || (shop == crate::act17side::ORIGINAL_SHOP && def.id == "medal_activity_17side_04")
                        || (shop == "shop_act19side" && def.id == "medal_activity_19side_04")
                        || consumption.get(def).is_some_and(|policy| policy.has_original_shop(shop))
                        || (shop == "shop_act20side" && def.id == "medal_activity_20side_03")
                        || (shop == crate::act21side::economy::ORIGINAL_SHOP && def.id == "medal_activity_21side_04")
                        || (shop == "shop_act25side" && def.id == "medal_activity_25side_03")
                        || (shop == "shop_act27side" && def.id == "medal_activity_27side_03")
                        || (shop == "shop_act29side" && def.id == "medal_activity_29side_03")
                        || def
                        .params
                        .first()
                        .and_then(|activity| activity_template_shop(pkg, activity))
                        == Some(shop))
            }
        }
    }
}

pub(crate) fn settle_sandbox_v2_medals(
    state: &mut PlayerState, pkg: &Package, now: i64, topic: &str,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::SandboxV2(topic))?;
    Ok(())
}

pub(crate) fn settle_rl04_medals(
    state: &mut PlayerState, pkg: &Package, now: i64, record: &Value,
) -> Result<(), RuleError> {
    let count = |key: &str| record[key].as_i64().unwrap_or(0);
    let passed_nodes = count("cntArrivedNode").saturating_sub(record["cntArrivedNodeType"]["NONE"].as_i64().unwrap_or(0));
    let fixed_chars = record["troopChars"].as_array().into_iter().flatten()
        .filter(|character| character["type"].as_str() == Some("MONTHLY")).count() as i64;
    let counters = [
        ("PermUpgrade", crate::rlv2::sarkaz::progress::run_count(state, "permUpgrade")),
        ("UseAlchemy", crate::rlv2::sarkaz::progress::run_count(state, "alchemy")),
        ("Rlv2Recruit", count("cntRecruitChar").saturating_sub(fixed_chars)),
        ("Rlv2PassZone", crate::rlv2::sarkaz::progress::run_count(state, "passedZone3")),
        ("Rlv2FinishBattleWithSpecChar", crate::rlv2::sarkaz::progress::run_count(state, "tinmanWins")),
        ("Rlv2PassNode", passed_nodes),
    ];
    for (template, delta) in counters {
        bump_counter(state, &format!("{template}|rogue_4"), delta);
    }
    refresh_medals_inner(state, pkg, now, MedalScope::Rl04Progress)?;
    Ok(())
}

pub(crate) fn settle_rl02_medals(
    state: &mut PlayerState, pkg: &Package, now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Rl02Progress)?;
    Ok(())
}

pub(crate) fn settle_rl06_ending_medals(
    state: &mut PlayerState, pkg: &Package, now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Rl06Ending)?;
    Ok(())
}

pub(crate) fn settle_ungrouped_activity_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
) -> Result<Vec<String>, RuleError> {
    if let Some(ids) = pkg.record("activity_table", "BasicInfo", activity_id)
        .and_then(|record| record.list("UngroupedMedalIds"))
    {
        let mut ids: Vec<_> = (0..ids.len()).filter_map(|index| ids.str(index)).collect();
        let variants: Vec<_> = ids.iter()
            .filter_map(|id| pkg.record(MEDAL_TABLE, MEDAL_CONTAINER, id)?.str("AdvancedMedal"))
            .filter(|id| !id.is_empty())
            .collect();
        ids.extend(variants);
        if !ids.is_empty() {
            let unfinished: Vec<_> = ids.iter().copied().filter(|id| !entry_done(state, id)).collect();
            refresh_medals_inner(state, pkg, now, MedalScope::Ids(&ids))?;
            return Ok(unfinished.into_iter()
                .filter(|id| entry_done(state, id))
                .map(str::to_owned)
                .collect());
        }
    }
    Ok(Vec::new())
}

pub(crate) fn settle_activity_medal_group(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    group: Option<&str>,
) -> Result<Vec<String>, RuleError> {
    let Some(mut ids) = group.and_then(|id| crate::social_ops::medal_group_medals(pkg, id, false)) else {
        return Ok(Vec::new());
    };
    let variants: Vec<_> = ids.iter()
        .filter_map(|id| pkg.record(MEDAL_TABLE, MEDAL_CONTAINER, id)?.str("AdvancedMedal"))
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    ids.extend(variants);
    let ids: Vec<_> = ids.iter().map(String::as_str).collect();
    Ok(refresh_medals_inner(state, pkg, now, MedalScope::Ids(&ids))?.finished_ids)
}

pub(crate) fn settle_multiplay_v3_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    group: Option<&str>,
) -> Result<Vec<String>, RuleError> {
    let group = group.or_else(|| {
        pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id)?
            .str("MedalGroupId")
    });
    settle_activity_medal_group(state, pkg, now, group)
}

pub(crate) fn settle_recal_rune_stage_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    season: &str,
    stage: &str,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::RecalRuneStage { season, stage })?;
    Ok(())
}
pub fn refresh_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<MedalRefresh, RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::All)
}

pub(crate) fn settle_arkodc_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    topic_id: &str,
) -> Result<MedalRefresh, RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::ArkOdc(topic_id))
}

pub(crate) fn settle_act32side_recruitment_medal(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Ids(&["medal_hidden_32side_01"]))?;
    Ok(())
}

pub(crate) fn settle_newspaper_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Newspaper(activity_id))?;
    Ok(())
}

pub(crate) fn settle_act55side_mission_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(
        state,
        pkg,
        now,
        MedalScope::Ids(&["medal_activity_55side_02", "medal_activity_55side_05"]),
    )?;
    Ok(())
}

pub(crate) fn settle_firework_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Firework)?;
    Ok(())
}

pub(crate) fn settle_casimir_progress_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::CasimirProgress)?;
    Ok(())
}

pub(crate) fn settle_informant_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Informant)?;
    Ok(())
}

pub(crate) fn settle_volcano_medals(
    state: &mut PlayerState, pkg: &Package, now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Volcano)?;
    Ok(())
}

pub(crate) fn settle_act44side_mission_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Act44SideMissions)?;
    Ok(())
}

pub(crate) fn settle_act46side_mission_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Ids(&[
        "medal_activity_46side_02",
        "medal_activity_46side_04",
    ]))?;
    Ok(())
}

pub(crate) fn settle_gunsmith_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Gunsmith)?;
    Ok(())
}

pub(crate) fn settle_act13side_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Act13Side)?;
    Ok(())
}

pub(crate) fn settle_act19side_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if crate::act19side::edition_at(pkg, now, true).is_some() && crate::act19side::entered(state) {
        refresh_medals_inner(state, pkg, now, MedalScope::Act19Side)?;
    }
    Ok(())
}

pub(crate) fn settle_tuning_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Tuning)?;
    Ok(())
}

pub(crate) fn settle_wolumonde_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Wolumonde)?;
    Ok(())
}

pub fn settle_siracusano_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if crate::act21side::edition_at(pkg, now, true).is_some() {
        refresh_medals_inner(state, pkg, now, MedalScope::Siracusano)?;
    }
    Ok(())
}

pub(crate) fn settle_lone_trail_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if crate::act25side::content::edition_at(pkg, now, true).is_some() {
        refresh_medals_inner(state, pkg, now, MedalScope::LoneTrail)?;
    }
    Ok(())
}

pub(crate) fn settle_act45side_character_medal(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Act45SideCharacter)?;
    Ok(())
}

fn lone_trail_original_params(pkg: &Package, id: &str, params: &mut Vec<String>) {
    use crate::act25side::content::ORIGINAL;

    match id {
        "medal_activity_25side_02" => {
            if let Some(end) = edition_params::reward_deadline(pkg, ORIGINAL) {
                if let Some(deadline) = params.get_mut(1) {
                    *deadline = end;
                }
            }
        }
        "medal_activity_25side_03" => {
            *params = edition_params::coin_cost(ORIGINAL, "act25side_token_fdrchips", 4_000).into();
        }
        "medal_activity_25side_05" => {
            if let Some(ids) = params.first_mut() {
                *ids = ids.replace("25sreActivity_", "25sideActivity_");
            }
        }
        "medal_activity_25side_07" => {
            if let Some(edition) = params.first_mut() {
                *edition = ORIGINAL.into();
            }
        }
        _ => {}
    }
}

fn gunsmith_original_params(pkg: &Package, id: &str, params: &mut [String]) {
    use crate::act42side::content::{ORIGINAL, RERUN, schedule};
    match (id, params) {
        ("medal_activity_42side_02", [_, deadline, ..]) => {
            if let Some(window) = schedule(pkg, ORIGINAL) {
                *deadline = window.reward_end.to_string();
            }
        }
        ("medal_activity_42side_03", [edition, coin, amount, ..]) if edition == RERUN => {
            [*edition, *coin, *amount] =
                edition_params::coin_cost(ORIGINAL, "act42side_token_pacifier", 4_000);
        }
        ("medal_activity_42side_05", [missions, ..]) => {
            *missions = missions.replace("42sreActivity_", "42sideActivity_");
        }
        ("medal_activity_42side_06" | "medal_activity_42side_10" | "medal_activity_42side_105", [edition, ..]) => {
            *edition = ORIGINAL.to_owned();
        }
        _ => {}
    }
}

fn wolumonde_original_params(def: &MedalDef) -> Option<Vec<String>> {
    match def.id.as_str() {
        "medal_activity_11d0_09" => {
            Some(edition_params::coin_cost("act11d0", "act11d0_token_currency", 4_000).into())
        }
        "medal_activity_11d0_10" | "medal_activity_11d0_11" => {
            let mut params = def.params.clone();
            let missions = params.first_mut()?;
            *missions = missions.replace("5sreActivity_", "11D0Activity_");
            Some(params)
        }
        _ => None,
    }
}

fn act19side_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    use crate::act19side::ORIGINAL;

    match def.id.as_str() {
        "medal_activity_19side_03" => {
            let end = edition_params::reward_deadline(pkg, ORIGINAL)?;
            Some(vec![def.params.first()?.clone(), end])
        }
        "medal_activity_19side_04" => {
            Some(edition_params::coin_cost(ORIGINAL, "act19side_token_reagents", 4_000).into())
        }
        "medal_activity_19side_05" => edition_params::mission_group(pkg, ORIGINAL, None),
        _ => None,
    }
}

pub(crate) fn settle_dossoles_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Dossoles)?;
    Ok(())
}

pub(crate) fn settle_deepsea_medals(
    state: &mut PlayerState, pkg: &Package, now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::DeepSea)?;
    Ok(())
}

fn ideal_city_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    let id = crate::act20side::ORIGINAL;
    match def.id.as_str() {
        "medal_activity_20side_02" => {
            let end = edition_params::reward_deadline(pkg, id)?;
            Some(vec![def.params.first()?.clone(), end])
        }
        "medal_activity_20side_03" => {
            Some(edition_params::coin_cost(id, crate::act20side::coin(id)?, 4_000).into())
        }
        "medal_activity_20side_04" => edition_params::mission_group(pkg, id, Some(50)),
        _ => None,
    }
}

fn siracusano_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    use crate::act21side::{economy::ORIGINAL_COIN, ORIGINAL};

    match def.id.as_str() {
        "medal_activity_21side_03" => {
            let mut params = def.params.clone();
            *params.get_mut(1)? = edition_params::reward_deadline(pkg, ORIGINAL)?;
            Some(params)
        }
        "medal_activity_21side_04" => {
            Some(edition_params::coin_cost(ORIGINAL, ORIGINAL_COIN, 4_000).into())
        }
        "medal_activity_21side_05" => {
            let mut params = def.params.clone();
            let missions = params.first_mut()?;
            *missions = missions.replace("21sreActivity_", "21sideActivity_");
            Some(params)
        }
        _ => None,
    }
}

fn volcano_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    let id = crate::act27side::ORIGINAL;
    match def.id.as_str() {
        "medal_activity_27side_02" => {
            let end = edition_params::reward_deadline(pkg, id)?;
            Some(vec![def.params.first()?.clone(), end])
        }
        "medal_activity_27side_04" => edition_params::mission_group(pkg, id, None),
        _ => None,
    }
}

fn tuning_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    use crate::act29side::ORIGINAL;

    match def.id.as_str() {
        "medal_activity_29side_02" => {
            let deadline = edition_params::reward_deadline(pkg, ORIGINAL)?;
            Some(vec![def.params.first()?.clone(), deadline])
        }
        "medal_activity_29side_03" => {
            Some(edition_params::coin_cost(ORIGINAL, "act29side_token_erin", 4_000).into())
        }
        "medal_activity_29side_05" => edition_params::mission_group(pkg, ORIGINAL, None),
        "medal_activity_29side_06" => Some(vec![ORIGINAL.into(), "20".into()]),
        "medal_activity_29side_10" | "medal_activity_29side_105" => {
            Some(vec![ORIGINAL.into(), def.params.get(1)?.clone()])
        }
        _ => None,
    }
}

/// 剧情解锁事件只结算该组及其集齐章，不补发其它模板或消费其它事件的 pending。
pub fn settle_story_group_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    group_id: &str,
) -> Result<MedalRefresh, RuleError> {
    if group_id.is_empty() {
        return Ok(MedalRefresh::default());
    }
    refresh_medals_inner(state, pkg, now, MedalScope::StoryGroup(group_id))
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
