//! 勋章进度引擎（服务端权威）。
//!
//! 参考实现（D:/develop/DoctorateTs/app/game/modules/medal）是事件驱动的：每种 Template 订阅
//! 一个游戏事件，事件里把进度累加进 `medal.medals[id].val[0][0]`。本仓没有事件总线，改为在
//! 登录/同步与战斗结算后按存档状态**回算**进度（幂等，且 WAL 重放可复现）：
//!   - 可由存档直接回算的模板族（玩家等级/入职天数/干员数量/获取干员/精英化/潜能/专精/
//!     信赖/任务完成数/通关关卡集合/剿灭完成/干员密录/剧情组/保全派驻/限时获得/危机合约评价）
//!     每轮重算：有进度条的写
//!     `val = [[进度, 目标]]`，只有达成标记的（Flag）只点 `fts`；
//!   - 回算口径是「按状态补发」，但活动窗口骨架外的差异按官服档校准：活动关卡章与战斗
//!     统计类事件章不参与历史回算（见下），避免把活动结束后的复刻/重打补进勋章；
//!     其余回算族在真实官服档上逐枚零差异；
//!   - 无 Template 的集齐章按 `PreMedalIdList` 结算（前置章全部达成 → 点 fts），但只在该章某个
//!     前置章于本轮首次点亮时结算（事件驱动；登录/同步回算不回溯补发，官方 `stage_complete_02` 即未补发）。
//!     「本轮首次点亮」= refresh 回算点亮 ∪ 事件侧落的 `dnExt.medal.pendingFinished`：
//!     battleFinish / 公招等事件在本次结算中处理集齐章；pending 保留给其它事件与崩溃恢复
//!     兜底。延迟处理也保留最后一枚前置章的完成时间，不改成 syncData 的时间；
//!   - 活动关卡章（`PassStageSome` 且关卡清单属于 `activity_table` 里的活动）**不回算**：
//!     官服只在原活动或对应复刻活动期间按「通关事件」累加，转常驻后重打不再推进
//!     （真实官服档里 13 枚活动章 val 冻结在部分进度、fts=-1）；live 由 `record_battle_stats` 在活动窗口内推进，
//!     半程进度与达成 id 都进 WAL op210 的 vals/medalIds，崩溃重放可复现；
//!   - `JoinGameDays` 用**日历日差（1-based：苏醒当天算第 1 天）**，而不是秒数除法；
//!     官服 fts 五枚样本反推「UTC+8 日差 + 1 == 目标」，真实档 val 是导入时点冻结值，按官方语义继续推进；
//!   - `CharPotential` 的门槛就是存档 `potentialRank`（潜能满级 = rank ≥ unlockParam[1]），
//!     不做 +1 换算（旧实现把 rank4 误当满潜）；
//!   - 事件累计类模板（公开招募次数 / 制造产出次数 / 活动代币消耗）由业务路径
//!     把累计量写进服务端专用分区 `dnExt.medal.counters.<key>`，刷新时用「存档最高进度基线 +
//!     计数器」还原真实累计值（官方只在事件发生时累加，存档里没有总量字段）；
//!   - 加工站配方章计的是不同配方：`dnExt.medal.workshopRecipes` 记录已知 formulaId 集合，
//!     进度取集合下界与已有有效 val 的较大值；旧请求次数不能与新集合相加；
//!   - 家具主题数（BuildingGotFurnitureThemeCount）按「集齐的主题数」回算（拥有的该主题件数
//!     ≥ 内容包该主题件数；官服存档对拍＝4 个集齐主题，不是去重主题数 13）；
//!   - 回收站产出次数（BuildingRecycleProductCount）的计数器已就绪，但本仓尚未实现回收站
//!     （RECYCLE 房间）的生产结算，等该功能落地后由 accrual 调 `record_recycle` 接入；
//!   - 单场战斗统计类章（PassStageKilled / PassStageKilledLess / PassStageWithSimpleCountMore /
//!     PassStageWithSimpleCountLess / PassStageWithSimpleTokenCountMore / ...Less / ...Max）由战斗
//!     结算时按解密战报的 stats.enemyStats 与 stats.extraBattleInfo 即时判定（达成型）；存档没有
//!     这两路统计，所以这里不参与回算；
//!   - 累计型战斗统计章（TotalSimpleTokenCount / PassStageKilledTotal）按「存档基线 + 战斗结算
//!     累计」跨场推进：结算时把增量写进 `dnExt.medal.counters.<key>`，刷新时再与目标位比较；
//!   - 其余模板（肉鸽、沙盒、累计代币等）保持存档原值不动，避免误判。
//!
//! 限时获得类模板（`GotCharsBeforeTime` / `GotItemBeforeTime`）比对「获得时间 ≤ 参数里的截止时间」：
//! 干员取 `troop.chars[].gainTime`，物品取 `skin.skinTs` / `background.bgs[].unlock` /
//! `avatar.avatar_icon[].ts`（家具等没有时间戳的品类不回算）。
//!
//! 保全派驻（`PassTower`）的隐藏章要求「整局保全工作没有出现失误」，官方存档没有这项记录，
//! 因此由塔的结算路径把「无失误通关」写进服务端专用分区 `dnExt.tower.noMistake.<towerId>`，
//! 这里只读取该标记（普通/困难通关章则直接比 `tower.outer.towers[id].best/hardBest` 与层数）。
//!
//! 目标位（val[0][1]）优先沿用存档里已有的合法目标值（客户端按 Int32 读取，不能写
//! 哨兵/NaN），存档缺目标时按 unlockParam 推导。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

mod act38side;
mod act42d0;
mod act44side;
mod act46side;
mod autochess_season;
mod autochess_verify1;

pub(crate) use act42d0::{settle_act42d0_claim_medals, settle_act42d0_medals};
pub(crate) use autochess_season::record_autochess_season_medals;
pub(crate) use autochess_verify1::record_autochess_verify1_medals;

const MEDAL_TABLE: &str = "medal_table";
const MEDAL_CONTAINER: &str = "MedalList";
const CHARACTER_TABLE: &str = "character_table";
const CHARACTER_CONTAINER: &str = "Characters";
const FAVOR_TABLE: &str = "favor_table";
const FAVOR_CLASS: &str = "clz_Torappu_FavorTable";
const DEFAULT_MAX_FAVOR: i64 = 25570;
/// 剿灭作战满击杀数（官方各剿灭图敌人总数都是 400，PRTS「剿灭作战」）。
const CAMPAIGN_FULL_KILLS: i64 = 400;
/// 保全派驻（爬塔）静态表与容器名。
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

/// 一轮刷新结果。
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

fn str_list(rec: &dtnext_data::Record<'_>, name: &str) -> Vec<String> {
    let Some(list) = rec.list(name) else {
        return Vec::new();
    };
    (0..list.len())
        .filter_map(|i| list.str(i))
        .map(str::to_string)
        .collect()
}

fn param_num(param: &[String], index: usize, default: i64) -> i64 {
    param
        .get(index)
        .and_then(|raw| raw.trim().parse::<i64>().ok())
        .unwrap_or(default)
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

fn char_entries(state: &mut PlayerState) -> Vec<Value> {
    match state.get(&["troop", "chars"]) {
        Some(Value::Object(map)) => map.into_values().collect(),
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    }
}

/// 信赖点 → 显示百分比（favor_table.FavorFrames；到 MaxFavor 为 200）。
fn favor_percent(pkg: &Package, favor_point: i64) -> i64 {
    let Some(root) = pkg.root_record(FAVOR_TABLE, FAVOR_CLASS) else {
        return 0;
    };
    let max_favor = root.i64("MaxFavor").unwrap_or(DEFAULT_MAX_FAVOR);
    if favor_point >= max_favor {
        return 200;
    }
    let Some(frames) = root.list("FavorFrames") else {
        return 0;
    };
    let mut percent = 0;
    for index in 0..frames.len() {
        let Some(frame) = frames.table(index) else {
            continue;
        };
        let Some(data) = frame.table("Data") else {
            continue;
        };
        let need = data.i64("FavorPoint").unwrap_or(i64::MAX);
        if favor_point >= need {
            percent = data.i64("Percent").unwrap_or(percent);
        }
    }
    percent
}

/// 刷新一轮内共享的存档快照，避免每枚勋章都重扫干员列表与任务表。
struct Ctx {
    /// troop.chars 的条目（一次读取，供 CharNum/GotChars/… 复用）。
    chars: Vec<Value>,
    /// 已完成（state=3）的任务 id 集合。
    claimed: HashSet<String>,
    /// favorPoint → 信赖百分比缓存（同一信赖点的干员很多）。
    favor: HashMap<i64, i64>,
    /// dungeon.stages 的 stageId → state（PassStageSome 用；惰性加载）。
    stages: Option<HashMap<String, i64>>,
    /// campaignsV2.instances 的 剿灭图 id → maxKills（CampaignsComplete 用；惰性加载）。
    campaign_kills: Option<HashMap<String, i64>>,
    /// 已解锁的干员密录（"charId|storyId"；troop.addon.<char>.story.<set>.fts > 0）。
    char_stories: Option<HashSet<String>>,
    /// 剧情组 id → 已解锁剧情 id 集合（按内容表匹配时排除重复/其它组条目）。
    story_groups: Option<HashMap<String, HashSet<String>>>,
    /// 塔 id → (普通层数, 困难层数)（PassTower 用；惰性加载）。
    tower_levels: Option<HashMap<String, (i64, i64)>>,
    /// 塔 id → (best, hardBest)（tower.outer.towers；PassTower 用；惰性加载）。
    tower_best: Option<HashMap<String, (i64, i64)>>,
    /// 已完成「无失误通关」的塔 id 集合（dnExt.tower.noMistake；PassTower 隐藏章用）。
    no_mistake: Option<HashSet<String>>,
    /// 物品 id → 获得时间戳（skin.skinTs / background.bgs[].unlock / avatar.avatar_icon[].ts）。
    item_times: Option<HashMap<String, i64>>,
    /// 危机合约赛季 id → (常驻行动地点分数, 轮换行动地点分数)。
    crisis_points: Option<HashMap<String, (i64, i64)>>,
    /// 事件累计类模板的存档基线（同一模板族里存档 val 的最高进度）。
    baselines: HashMap<String, i64>,
    /// 已集齐（完整收集）的家具主题数（BuildingGotFurnitureThemeCount；惰性计算）。
    themes: Option<i64>,
    /// 危机合约 V2 赛季快照（crisisV2.seasons；CrisisV2* 勋章用；惰性加载）。
    crisis_v2: Option<HashMap<String, CrisisV2Season>>,
    /// 集成战略各主题快照（rlv2.outer；Rlv2* 静态勋章用；惰性加载）。
    rlv2: Option<HashMap<String, Rlv2Theme>>,
    /// 危机合约 V1 赛季快照（crisis.season；CrisisTaskSome/CrisisUnlockPermRuneSome 用；惰性加载）。
    crisis_v1: Option<HashMap<String, CrisisV1Season>>,
    /// V2 赛季 id → 主测试地地图 id（由勋章节点清单里的 pack_/reward_ 前缀推导）。
    crisis_perm_maps: HashMap<String, String>,
}

impl Ctx {
    /// 集成战略主题快照（惰性加载一次）。
    fn rlv2_theme(&mut self, state: &mut PlayerState, theme: &str) -> Option<Rlv2Theme> {
        if self.rlv2.is_none() {
            self.rlv2 = Some(load_rlv2(state));
        }
        self.rlv2
            .as_ref()
            .and_then(|themes| themes.get(theme))
            .cloned()
    }
}

fn load_stages(state: &mut PlayerState) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    let Some(Value::Object(map)) = state.get(&["dungeon", "stages"]) else {
        return out;
    };
    for (stage_id, entry) in map {
        out.insert(
            stage_id,
            entry.get("state").and_then(Value::as_i64).unwrap_or(0),
        );
    }
    out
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
fn load_char_stories(state: &mut PlayerState) -> HashSet<String> {
    let mut out = HashSet::new();
    let Some(char_ids) = state.object_keys(&["troop", "addon"]) else {
        return out;
    };
    for char_id in char_ids {
        let Some(story_ids) = state.object_keys(&["troop", "addon", char_id.as_str(), "story"])
        else {
            continue;
        };
        for story_id in story_ids {
            let fts = state
                .get_i64(&[
                    "troop",
                    "addon",
                    char_id.as_str(),
                    "story",
                    story_id.as_str(),
                    "fts",
                ])
                .unwrap_or(-1);
            if fts > 0 {
                out.insert(format!("{char_id}|{story_id}"));
            }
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
#[derive(Default, Clone)]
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
    let Some(Value::Object(themes)) = state.get(&["rlv2", "outer"]) else {
        return out;
    };
    for (theme, entry) in themes {
        let mut row = Rlv2Theme::default();
        if let Some(Value::Object(counts)) = entry.get("record").and_then(|v| v.get("stageCnt")) {
            for value in counts.values() {
                row.stage_sum += value.as_i64().unwrap_or(0);
            }
        }
        if let Some(Value::Object(modes)) = entry.get("record").and_then(|v| v.get("endingCnt")) {
            for mode in ["NORMAL", "MONTH_TEAM"] {
                if let Some(Value::Object(endings)) = modes.get(mode) {
                    row.ending_modes.extend(endings.keys().cloned());
                }
            }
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
        if let Some(Value::Object(relics)) = entry.get("collect").and_then(|v| v.get("relic")) {
            for item in relics.values() {
                let relic_state = item
                    .get("state")
                    .and_then(Value::as_i64)
                    .or_else(|| item.as_i64());
                if relic_state == Some(2) {
                    row.relics_owned += 1;
                }
            }
        }
        if let Some(Value::Object(rewards)) = entry.get("monthTeam").and_then(|v| v.get("reward")) {
            row.team_rewards = rewards.len() as i64;
        }
        row.bp_point = entry
            .get("bp")
            .and_then(|v| v.get("point"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        out.insert(theme.clone(), row);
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
        let Some(ids) = state.object_keys(&["mission", "missions", bucket.as_str()]) else {
            continue;
        };
        for id in ids {
            if state
                .get_i64(&["mission", "missions", bucket.as_str(), id.as_str(), "state"])
                .unwrap_or(0)
                == 3
            {
                out.insert(id);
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
        // —— 活动累计族（第一百三十四切片）：按活动（+统计键）分桶，同活动多枚勋章共享累计量。 ——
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
        // —— 危机合约助战族（第一百三十七切片）：按赛季分桶。 ——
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
fn additive_baselines(state: &mut PlayerState, defs: &[MedalDef]) -> HashMap<String, i64> {
    let mut out: HashMap<String, i64> = HashMap::new();
    for def in defs {
        let Some(mut key) = counter_key(&def.template, &def.params) else {
            continue;
        };
        let progress = state
            .get(&["medal", "medals", def.id.as_str()])
            .and_then(|value| value.get("val").cloned())
            .and_then(|val| val.as_array().and_then(|items| items.first().cloned()))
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

/// 冻结计数器基线：首次见到某个计数器键时，把当时存档里的官方累计进度写进
/// `dnExt.medal.baseline.<key>`，之后一律用该值。
///
/// 不能每轮都从存档重新推导基线：本引擎回算时会把「基线 + 计数器」写回勋章 val，
/// 重启后 WAL 重放再推导就会把这段进度当官方历史再加一次（实测活动代币 150 变 300）。
fn freeze_baselines(
    state: &mut PlayerState,
    defs: &[MedalDef],
    derived: HashMap<String, i64>,
) -> HashMap<String, i64> {
    let mut keys: Vec<String> = defs
        .iter()
        .filter_map(|def| counter_key(&def.template, &def.params))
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
    let mut out = HashMap::new();
    for key in keys {
        let stored = crate::ext::ext_get_i64(state, &["medal", "baseline", key.as_str()]);
        let value = match stored {
            Some(value) => value,
            None => {
                let value = derived.get(&key).copied().unwrap_or(0);
                let _ = crate::ext::ext_set_i64(state, &["medal", "baseline", key.as_str()], value);
                value
            }
        };
        out.insert(key, value);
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

/// 记录「事件侧点亮」的勋章 id（battleFinish / 干员密录直写等路径）。
///
/// 官服在勋章达成事件瞬间结算集齐章；本仓的 `refresh_medals` 只在 syncData 跑，
/// 事件路径（battle.rs `record_battle_stats`、`sp_char.rs`）直写 `fts` 后下一轮刷新
/// 已看到 `fts > 0`，若不落这个标记，集齐章的事件会被永久吞掉（QA4 §4 M1）。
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

/// 关卡所属原活动：复刻仍使用原关卡 id，优先读该 id 对应的活动，缺失时走区域映射。
fn stage_activity<'a>(pkg: &'a Package, stage_id: &str) -> Option<dtnext_data::Record<'a>> {
    if let Some(id) = stage_activity_id(stage_id) {
        if let Some(activity) = pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id) {
            return Some(activity);
        }
    }
    let stage = pkg.record(STAGE_TABLE, STAGE_CONTAINER, stage_id)?;
    let zone = stage.str("ZoneId")?;
    let root = pkg.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?;
    let list = root.list(ACTIVITY_ZONE_MAP)?;
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        if entry.str("Key") == Some(zone) {
            return pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, entry.str("Value")?);
        }
    }
    None
}

/// 原活动和复刻共享同一勋章套组，但不能把同名统计的其它活动误当成本活动。
fn same_medal_activity(left: dtnext_data::Record<'_>, right: dtnext_data::Record<'_>) -> bool {
    if left.str("Id").is_some_and(|id| right.str("Id") == Some(id)) {
        return true;
    }
    left.str("MedalGroupId")
        .filter(|group| !group.is_empty())
        .is_some_and(|group| right.str("MedalGroupId") == Some(group))
}

/// 勋章在原活动或共享套组的复刻开放时推进；常驻关卡重打不构成新的活动窗口。
fn medal_activity_open(pkg: &Package, activity: dtnext_data::Record<'_>, now: i64) -> bool {
    let window = |record: dtnext_data::Record<'_>| {
        in_activity_window(
            (
                record.i64("StartTime").unwrap_or(0),
                record.i64("EndTime").unwrap_or(0),
            ),
            now,
        )
    };
    if window(activity) {
        return true;
    }
    if activity
        .str("MedalGroupId")
        .filter(|group| !group.is_empty())
        .is_none()
    {
        return false;
    }
    pkg.keys(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO)
        .unwrap_or_default()
        .iter()
        .filter_map(|id| pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id))
        .any(|other| same_medal_activity(activity, other) && window(other))
}

fn stage_belongs_to_activity(pkg: &Package, stage_id: &str, activity_id: &str) -> bool {
    let Some(activity) = pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id) else {
        return false;
    };
    if let Some(owner) = stage_activity(pkg, stage_id) {
        return same_medal_activity(owner, activity);
    }
    false
}

/// 活动累计默认要求通关。逐影集趣提交的败局也计入吹散云团奖章。
fn activity_cumulative_gate(
    pkg: &Package,
    activity: &str,
    stats: &BattleMedalStats<'_>,
    now: i64,
) -> bool {
    let count_defeat = stats.complete_state == 1 && crate::act_dp::is_activity(pkg, activity);
    if activity.is_empty() || (stats.complete_state < 2 && !count_defeat) {
        return false;
    }
    if matches!(activity, crate::act44side::ORIGINAL | crate::act44side::RERUN) {
        return crate::act44side::stage_belongs(stats.stage_id)
            && crate::act44side::edition_at(pkg, now, false) == Some(activity);
    }
    if matches!(activity, crate::act46side::ORIGINAL | crate::act46side::RERUN) {
        return crate::act46side::stage_belongs(stats.stage_id)
            && crate::act46side::edition_at(pkg, now, false) == Some(activity);
    }
    if crate::act9d0::is_activity(pkg, activity) && !crate::act9d0::custom_edition(activity) {
        return crate::act9d0::edition_for_stage(pkg, stats.stage_id, now) == Some(activity);
    }
    if !stage_belongs_to_activity(pkg, stats.stage_id, activity) {
        return false;
    }
    pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity)
        .map(|record| medal_activity_open(pkg, record, now))
        .unwrap_or(false)
}

/// 「加入游戏天数」按**日历日差（1-based）**推进，不是 `(now - registerTs) / 86400` 的秒数除法。
///
/// 官方语义（D:/develop/dts-perf-base-r2/lua/server/rules/medal.lua:15-30,45-160：
/// syncData emit JoinGameDays、moment `.diff(..., "days")` 同为日历日）：
/// `val[0][0] = dayNumber(now) - dayNumber(registerTs) + 1`（「苏醒满 N 天」= 1-based 第 N 天），
/// 只推进存档已有条目、已达成（fts>0）不再改；时钟回拨按 0 处理。
///
/// 1-based 的官服硬证据（真实档 registerTs=1588414598，joingame_01..05 五枚 fts 反推，
/// 5/5 命中「UTC+8 日历日差 + 1 == 目标」）：fts 1596951850→日差 99(+1=100)、
/// 1619825660→364(+1=365)、1651365922→729(+1=730)、1682928162→1094(+1=1095)、
/// 1714464492→1459(+1=1460)；按 elapsed floor 则是 98/363/728/1093/1458，全部差 1。
/// 真实官服档 `medal_player_joingame_06` 的 `val=[[1729,1825]]` 是 2025-04 时点的冻结值
/// （存档 2025 年初从官服导入，私有服之后没再推进），不是「官方不推进」的反例。
fn calendar_day(ts: i64) -> i64 {
    // UTC+8 本地日历日序号。
    (ts.saturating_add(8 * 3600)).div_euclid(86400)
}

fn join_game_days(register_ts: i64, now: i64) -> i64 {
    // 1-based：苏醒当天算第 1 天（QA5 裁决 A，5 枚官服 fts 证据见上）。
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

/// 勋章 TotalCheckinCount：每次真实签到成功 +1（lib.rs 的 checkIn 响应与 WAL 重放调用）。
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

/// 事件侧定向结算：在事件发生的同一个响应里点亮累计型勋章（第一百三十一切片 Phase 1）。
///
/// 只处理指定 `template` 族；目标与进度复用 evaluate，不假定目标总在参数首位。
/// 累计量读冻结基线 + 计数器，不同加工配方读去重集合，先更新已有未完成章的 val；
/// 进度达标时再写 `fts=now`（目标沿用存档已有值，与 `refresh_medals` 同口径），把新达成 id 落
/// `pendingFinished`，并在同一事件内结算集齐章。
///
/// 只返回既有「带非空 MedalRewardGroup」推送范围的新达成 id，不扩大无奖励章的提示策略。
/// 重放路径确定性重算时 `fts > 0` 直接跳过，天然幂等。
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
            .get(&key)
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

static FURNI_INDEX: Mutex<Option<(usize, Arc<crate::furniture::FurnitureIndex>)>> =
    Mutex::new(None);

/// 取（或构建）家具索引：家具主题数每次同步都要用，按 package 指针缓存。
fn furniture_index(pkg: &Package) -> Arc<crate::furniture::FurnitureIndex> {
    let key = pkg as *const Package as usize;
    if let Ok(guard) = FURNI_INDEX.lock() {
        if let Some((cached, index)) = guard.as_ref() {
            if *cached == key {
                return Arc::clone(index);
            }
        }
    }
    let index = Arc::new(crate::furniture::load_furniture_index(pkg));
    if let Ok(mut guard) = FURNI_INDEX.lock() {
        *guard = Some((key, Arc::clone(&index)));
    }
    index
}

/// 已「集齐」的家具主题数（勋章 BuildingGotFurnitureThemeCount）。
///
/// 官服口径是「完整收集的主题数」而不是「拥有家具的去重主题数」：真实存档拥有 142 件家具、
/// 覆盖 13 个主题，但集齐的只有 4 个（15/15、19/19、18/18、12/12），官服
/// medal_build_furniset_02/03 的 val 恰为 [[4,5]]/[[4,10]]；旧口径按 13 会误点亮这两枚
/// （2026-11-12 官服存档对拍）。
fn furniture_theme_count(state: &mut PlayerState, pkg: &Package) -> i64 {
    let index = furniture_index(pkg);
    let Some(Value::Object(owned)) = state.get(&["building", "furniture"]) else {
        return 0;
    };
    index.complete_theme_count(owned.keys().map(String::as_str))
}

/// 单个模板的回算结果：带进度条的模板写 `val`，只有达成标记的模板（Flag）只点 `fts`。
enum Derived {
    Progress { progress: i64, target: i64 },
    Flag(bool),
}

/// 模板回算入口：先处理只有达成标记的模板，其余交给进度条回算。
fn evaluate(
    pkg: &Package,
    ctx: &mut Ctx,
    state: &mut PlayerState,
    template: &str,
    param: &[String],
    now: i64,
) -> Option<Derived> {
    match template {
        "PassStageSome" => {
            // param = [要求 state, 分号分隔的关卡列表, 目标数量]（目标缺省 = 列表长度）。
            let need = param_num(param, 0, 1);
            let raw = param.get(1).map(String::as_str).unwrap_or("");
            let wanted: Vec<&str> = raw.split(';').filter(|id| !id.trim().is_empty()).collect();
            if wanted.is_empty() {
                return None;
            }
            if wanted.iter().all(|id| crate::halfidle::stage_belongs(id)) {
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
            let activity_owned = wanted
                .iter()
                .any(|id| stage_activity_id(id).is_some() || stage_activity(pkg, id).is_some());
            let dorothy_rerun = raw.starts_with("act19side_")
                && crate::act19side::edition_at(pkg, now, true) == Some(crate::act19side::RERUN);
            // 崔林特尔梅之金和揭幕者们在复刻时继续按共享的关卡成绩评定。
            let shares_stage_progress = raw.starts_with("act29side_")
                || (raw.starts_with("act38side_")
                    && crate::act38side::edition_at(pkg, now, true).is_some())
                || (raw.starts_with("act46side_")
                    && crate::act46side::edition_at(pkg, now, true) == Some(crate::act46side::RERUN));
            if activity_owned && !dorothy_rerun && !shares_stage_progress {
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
                .filter(|id| stages.get(**id).copied().unwrap_or(0) >= need)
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
            if ctx.char_stories.is_none() {
                ctx.char_stories = Some(load_char_stories(state));
            }
            let key = format!("{char_id}|{story_id}");
            Some(Derived::Flag(
                ctx.char_stories
                    .as_ref()
                    .is_some_and(|set| set.contains(&key)),
            ))
        }
        "UnlockStoryGroup" => {
            // param 只有剧情组 id；「全部故事」是该组 InfoUnlockDatas 的指定 StoryId 列表。
            // 新档目标由内容表推导，不能依赖尚不存在的 medal.val；已有正目标仍由刷新层沿用。
            let group = param.first().map(String::as_str).unwrap_or("");
            if group.is_empty() {
                return None;
            }
            let review = pkg.record("story_review_table", "StoryReviews", group)?;
            let stories = review.list("InfoUnlockDatas")?;
            let wanted: HashSet<&str> = (0..stories.len())
                .filter_map(|index| stories.table(index))
                .filter_map(|story| story.str("StoryId"))
                .filter(|id| !id.is_empty())
                .collect();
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
            if ctx.tower_levels.is_none() {
                ctx.tower_levels = Some(load_tower_levels(pkg));
            }
            let counts = ctx
                .tower_levels
                .as_ref()
                .and_then(|map| map.get(tower_id).copied());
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
            let progress = ids.iter().filter(|&&id| {
                ctx.chars.iter().any(|entry| {
                    entry.get("charId").and_then(Value::as_str) == Some(id)
                        && entry.get("gainTime").and_then(Value::as_i64).is_some_and(|ts| ts <= deadline)
                })
            }).count() as i64;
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
            let base = ctx.baselines.get(&key).copied().unwrap_or(0);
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
                let original_base = ctx.baselines.get(&original_key).copied().unwrap_or(0);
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
/// 生息演算 V2（沙洲遗闻）主题分区：`sandboxPerm.template.SANDBOX_V2.<主题>`。
fn sandbox_v2_topic(state: &mut PlayerState, theme: &str) -> Option<Value> {
    state.get(&["sandboxPerm", "template", "SANDBOX_V2", theme])
}

/// 生息演算 V3（重启锚点）主题分区：`sandboxPerm.template.SANDBOX_V3.<主题>`。
fn sandbox_v3_topic(state: &mut PlayerState, theme: &str) -> Option<Value> {
    state.get(&["sandboxPerm", "template", "SANDBOX_V3", theme])
}

/// Sbv3 成就桥接：读 `sandboxPerm.template.SANDBOX_V3.<主题>.collect`。
///
/// - `complete.achievement` 含 `achieve` ⇒ 该成就已完成，返回内容表阈值 `complete_threshold`
///   （成就阈值是「完成时已达」，只能当下界用）；
/// - 否则读 `pending.achievement[achieve] = [cur, max]` 的 `cur`；无条目/`cur<=0` 返回 `None`
///   （不让半程为 0 的勋章占条目）。
///
fn sandbox_v3_achievement(
    state: &mut PlayerState,
    theme: &str,
    achieve: &str,
    complete_threshold: i64,
) -> Option<i64> {
    let topic = sandbox_v3_topic(state, theme)?;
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
            // param = [目标天数]；进度 = 日历日差（官方 moment diff / 内嵌 Lua 口径）。
            // 真实官服档的 val 是导入时点的冻结值，本仓按官方语义推进（见 join_game_days 注释）。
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
            let count = ctx.chars.len() as i64;
            Some((count, param_num(param, 0, 0)))
        }
        "GotChars" => {
            let raw = param.first().map(String::as_str).unwrap_or("");
            let chars = &ctx.chars;
            if raw.contains(';') {
                let wanted: Vec<&str> = raw.split(';').filter(|s| !s.is_empty()).collect();
                let hits = chars
                    .iter()
                    .filter(|entry| {
                        entry
                            .get("charId")
                            .and_then(Value::as_str)
                            .map(|id| wanted.contains(&id))
                            .unwrap_or(false)
                    })
                    .count() as i64;
                Some((hits, wanted.len() as i64))
            } else {
                let need = param_num(param, 1, 5);
                let hits = chars
                    .iter()
                    .filter(|entry| {
                        entry
                            .get("charId")
                            .and_then(Value::as_str)
                            .map(|id| char_rarity(pkg, id) >= need)
                            .unwrap_or(false)
                    })
                    .count() as i64;
                Some((hits, param_num(param, 0, 0)))
            }
        }
        "CharEvolveCount" => {
            let need = param_num(param, 1, 2);
            let hits = ctx
                .chars
                .iter()
                .filter(|entry| {
                    entry
                        .get("evolvePhase")
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
                        >= need
                })
                .count() as i64;
            Some((hits, param_num(param, 0, 0)))
        }
        "CharPotential" => {
            // param = [分号分隔的干员清单, 潜能等级]；getMethod 文案是「…并提升潜能至满级」，
            // 官服档实证门槛就是 potentialRank（`char_286_cast3` rank=4 不计入 val，
            // 官服 medal_growth_potential_03 val=[[0,2]]），因此用 rank >= param[1]，
            // 不做 +1 换算（旧实现 rank+1 会把 rank4 误计）。
            let need = param_num(param, 1, 5);
            let raw = param.first().map(String::as_str).unwrap_or("");
            let wanted: Vec<&str> = raw.split(';').filter(|s| !s.is_empty()).collect();
            if !wanted.is_empty() {
                let hits = ctx
                    .chars
                    .iter()
                    .filter(|entry| {
                        entry
                            .get("charId")
                            .and_then(Value::as_str)
                            .map(|id| wanted.contains(&id))
                            .unwrap_or(false)
                            && entry
                                .get("potentialRank")
                                .and_then(Value::as_i64)
                                .unwrap_or(0)
                                >= need
                    })
                    .count() as i64;
                Some((hits, wanted.len() as i64))
            } else {
                let hits = ctx
                    .chars
                    .iter()
                    .filter(|entry| {
                        entry
                            .get("potentialRank")
                            .and_then(Value::as_i64)
                            .unwrap_or(0)
                            >= need
                    })
                    .count() as i64;
                Some((hits, param_num(param, 0, 0)))
            }
        }
        "CharSkillSpecCount" => {
            let need = param_num(param, 1, 3);
            let hits = ctx
                .chars
                .iter()
                .filter(|entry| {
                    entry
                        .get("skills")
                        .and_then(Value::as_array)
                        .map(|skills| {
                            skills.iter().any(|skill| {
                                skill
                                    .get("specializeLevel")
                                    .and_then(Value::as_i64)
                                    .unwrap_or(0)
                                    >= need
                            })
                        })
                        .unwrap_or(false)
                })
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
                .chars
                .iter()
                .filter(|entry| {
                    entry
                        .get("mainSkillLvl")
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
                        >= need
                })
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
            let hit = ctx.chars.iter().any(|entry| {
                entry.get("charId").and_then(Value::as_str) == Some(char_id)
                    && entry
                        .get("evolvePhase")
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
                        >= need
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
            let row = ctx.rlv2_theme(state, theme)?;
            let passed = if theme == "rogue_4" {
                row.stage_sum.max(counter_progress(ctx, state, template, param, target)
                    .and_then(progress_pair).map(|(value, _)| value).unwrap_or(0))
            } else if theme == "rogue_2" {
                row.stage_sum.max(crate::rlv2::caerula::progress::progress(state, "passedNodes"))
            } else {
                row.stage_sum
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
            let topic = sandbox_v2_topic(state, theme)?;
            let level = topic
                .get("base")
                .and_then(|base| base.get("baseLv"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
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
            let topic = sandbox_v2_topic(state, theme)?;
            let done = topic
                .get("quest")
                .and_then(|quest| quest.get("complete"))
                .and_then(Value::as_array)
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
            let topic = sandbox_v2_topic(state, theme)?;
            let count = topic
                .get("cook")
                .and_then(|cook| cook.get("book"))
                .and_then(Value::as_object)
                .map(|book| book.len() as i64)
                .unwrap_or(0);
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
            let topic = sandbox_v2_topic(state, theme)?;
            let nodes = topic
                .get("main")
                .and_then(|main| main.get("stage"))
                .and_then(|stage| stage.get("node"))
                .and_then(Value::as_object);
            let placed = nodes.is_some_and(|nodes| {
                nodes.values().any(|node| {
                    node.get("building")
                        .and_then(Value::as_array)
                        .is_some_and(|list| {
                            list.iter().any(|item| {
                                let key = item.get("key").and_then(Value::as_str).unwrap_or("");
                                building_id.is_empty() || key == building_id
                            })
                        })
                })
            });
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
            let topic = sandbox_v2_topic(state, theme)?;
            let levels = topic
                .get("riftInfo")
                .and_then(|rift| rift.get("difficultyLvMax"))
                .and_then(Value::as_object);
            let done = levels.is_some_and(|map| match need {
                Some(need) => map
                    .iter()
                    .filter(|(id, _)| id.starts_with("random_dungeon_"))
                    .filter_map(|(_, level)| level.as_i64())
                    .any(|level| level >= need),
                None => map.keys().any(|id| id.starts_with("random_dungeon_")),
            });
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
            let topic = sandbox_v2_topic(state, theme)?;
            let mut caught = 0i64;
            if let Some(nodes) = topic
                .get("main")
                .and_then(|main| main.get("stage"))
                .and_then(|stage| stage.get("node"))
                .and_then(Value::as_object)
            {
                for node in nodes.values() {
                    let Some(animals) = node.get("animal").and_then(Value::as_array) else {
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
            if let Some(book) = topic
                .get("build")
                .and_then(|build| build.get("animal"))
                .and_then(Value::as_object)
            {
                for (id, count) in book {
                    if !in_wanted(id) {
                        continue;
                    }
                    caught += count.as_i64().unwrap_or(0);
                }
            }
            let recorded = crate::ext::ext_get(state, &["medal", "sandboxV2Catches", theme]);
            let recorded = recorded.as_ref().and_then(Value::as_object).into_iter().flatten()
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
            let topic = sandbox_v2_topic(state, theme)?;
            let count = topic
                .get("tech")
                .and_then(|tech| tech.get("unlock"))
                .and_then(Value::as_array)
                .map(|list| list.len() as i64)
                .unwrap_or(0);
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
            let topic = sandbox_v2_topic(state, theme)?;
            let history_best = topic
                .get("challenge")
                .and_then(|challenge| challenge.get("best"))
                .and_then(|best| best.get("day"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let running = if mode == "challenge"
                && topic
                    .get("status")
                    .and_then(|status| status.get("isChallenge"))
                    .and_then(Value::as_bool)
                    == Some(true)
            {
                topic
                    .get("main")
                    .and_then(|main| main.get("game"))
                    .and_then(|game| game.get("day"))
                    .and_then(Value::as_i64)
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
            let topic = sandbox_v2_topic(state, theme)?;
            let count = topic
                .get("base")
                .and_then(|base| base.get("bossKill"))
                .and_then(Value::as_array)
                .map(|list| list.len() as i64)
                .unwrap_or(0);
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
            let level = sandbox_v3_topic(state, theme)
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
            let topic = sandbox_v3_topic(state, theme)?;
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
            let progress = sandbox_v3_achievement(state, theme, "achieve_3_26", 50)?;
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
            let progress = sandbox_v3_achievement(state, theme, "achieve_2_3", 4000)?;
            Some((progress, target))
        }
        "Sbv3GainCookbook" => {
            // param = [主题, 食谱数]；进度 = inventory.cookbook 的长度（已解锁食谱）。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let topic = sandbox_v3_topic(state, theme)?;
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
            let topic = sandbox_v3_topic(state, theme)?;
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
            let topic = sandbox_v3_topic(state, theme)?;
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
            let topic = sandbox_v3_topic(state, theme)?;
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
            let topic = sandbox_v3_topic(state, theme)?;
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
            let mut hits = 0;
            for entry in &ctx.chars {
                let point = entry.get("favorPoint").and_then(Value::as_i64).unwrap_or(0);
                let percent = match ctx.favor.get(&point) {
                    Some(value) => *value,
                    None => {
                        let value = favor_percent(pkg, point);
                        ctx.favor.insert(point, value);
                        value
                    }
                };
                if percent >= need {
                    hits += 1;
                }
            }
            Some((hits, param_num(param, 0, 0)))
        }
        "MissionCompleteSome" => {
            // param = [分号分隔的任务列表, 需要数量]；目标取 param[1]（列表长度只是可选任务总数）。
            let raw = param.first().map(String::as_str).unwrap_or("");
            if raw.contains(';') {
                let wanted: Vec<&str> = raw.split(';').filter(|s| !s.is_empty()).collect();
                let act13side = raw.starts_with("13sreActivity_");
                let original = act13side && crate::act13side::reward_period_id(pkg, now) == Some(crate::act13side::ORIGINAL);
                let hits = wanted.iter().filter(|id| {
                    if original {
                        id.strip_prefix("13sreActivity_").is_some_and(|suffix| ctx.claimed.contains(&format!("13sideActivity_{suffix}")))
                    } else {
                        ctx.claimed.contains(**id)
                    }
                }).count() as i64;
                let target = param_num(param, 1, wanted.len() as i64);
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
            let permanent_map = ctx.crisis_perm_maps.get(season_id).map(String::as_str);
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
            let permanent_map = ctx.crisis_perm_maps.get(season_id).map(String::as_str);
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
        // —— 活动累计族（第一百三十四切片）：进度 = 存档基线 + dnExt 计数器。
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
        // —— 危机合约助战族（第一百三十七切片）：进度 = 存档基线 + dnExt 计数器。 ——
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
            let reissue = crate::act17side::medal_group(pkg, now)? == crate::act17side::REISSUE;
            let wanted = split_stat_list(param.first().map(String::as_str).unwrap_or(""));
            if wanted.is_empty() {
                return None;
            }
            let target = match param_num(param, 1, 0) {
                value if value > 0 => value,
                _ => wanted.len() as i64,
            };
            let Some(Value::Object(treasures)) = state.get(&["deepSea", "treasures"]) else {
                return None;
            };
            let progress = wanted
                .iter()
                .filter(|id| {
                    let key = if reissue { id.as_str() } else { id.strip_suffix("_rep").unwrap_or(id) };
                    treasures.get(key).and_then(Value::as_i64) == Some(1)
                })
                .count() as i64;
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

/// 登录/同步时刷新全部勋章进度；返回本轮变更统计。
/// 勋章静态定义（内容包里每条勋章参与的模板/参数/前置章）。
struct MedalDef {
    id: String,
    template: String,
    params: Vec<String>,
    pre: Vec<String>,
    /// 内容包 medal_table.MedalList[id].MedalRewardGroup 非空（本仓保守推送范围）。
    has_reward_group: bool,
}

type MedalDefsKey = (usize, bool, bool, Option<&'static str>, bool, bool, bool, bool);

static MEDAL_DEFS: Mutex<Option<(MedalDefsKey, Arc<Vec<MedalDef>>)>> = Mutex::new(None);

/// 取（或构建）勋章表快照：每次 syncData 要遍历 1679 枚勋章，缓存可省掉逐条解析。
fn medal_defs(package: &Package, now: i64) -> Arc<Vec<MedalDef>> {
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
        package as *const Package as usize,
        original_casimir,
        original_lone_trail,
        firework_edition,
        original_gunsmith,
        original_ruin,
        original_snow,
        original_taichi,
    );
    if let Ok(guard) = MEDAL_DEFS.lock() {
        if let Some((cached, defs)) = guard.as_ref() {
            if *cached == key {
                return Arc::clone(defs);
            }
        }
    }
    let mut defs = Vec::new();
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
            defs.push(MedalDef {
                id,
                template: rec.str("Template").unwrap_or("").to_string(),
                params,
                pre: str_list(&rec, "PreMedalIdList"),
                has_reward_group: rec
                    .list("MedalRewardGroup")
                    .map(|groups| groups.len() > 0)
                    .unwrap_or(false),
            });
        }
    }
    let defs = Arc::new(defs);
    if let Ok(mut guard) = MEDAL_DEFS.lock() {
        *guard = Some((key, Arc::clone(&defs)));
    }
    defs
}

/// 存档里还没有这条勋章时，按官方条目形状建一条空条目（val 空、未达成）。
fn ensure_medal_entry(state: &mut PlayerState, medal_id: &str) -> Result<(), RuleError> {
    if state.get(&["medal", "medals", medal_id]).is_some() {
        return Ok(());
    }
    state.set_value(
        &["medal", "medals", medal_id],
        json!({ "id": medal_id, "val": [], "fts": -1, "rts": -1 }),
    )?;
    Ok(())
}

/// 记录本轮新达成的勋章；只有带非空 MedalRewardGroup 的才进推送列表。
///
/// 本仓 syncData 是状态回算补发，沿用奖励组过滤；dts-perf-base-r2 是自有移植，
/// 不能作为官服只推这两枚章的证据。完整时机待官服抓包确认，本轮不扩大推送范围。
fn note_finished(out: &mut MedalRefresh, def: &MedalDef) {
    if def.has_reward_group {
        out.finished_ids.push(def.id.clone());
    }
}

/// 仅响应本次首次完成事件的集齐章结算；定点迭代支持集齐章依赖另一枚集齐章。
///
/// 不全局补发历史缺失章（例如前置早已完成、后来才入表的章）。返回本次真正写入 fts 的
/// id，供调用方把同一事件产生的副作用一并记进 WAL。保留最后前置章的完成时间，保证
/// pending 事件在较晚的 syncData 或重放中处理时仍与原完成事件同秒。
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

    fn includes(self, pkg: &Package, def: &MedalDef) -> bool {
        match self {
            Self::All => true,
            Self::StoryGroup(group) => {
                def.template == "UnlockStoryGroup"
                    && def.params.first().map(String::as_str) == Some(group)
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
            Self::Act45SideCharacter => def.id == "medal_hidden_45side_01",
            Self::Volcano => def.id.starts_with("medal_activity_27side_"),
            Self::CounterTemplate(template) => {
                def.template == template && counter_key(&def.template, &def.params).is_some()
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
) -> Result<(), RuleError> {
    let group = group.or_else(|| {
        pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id)?
            .str("MedalGroupId")
    });
    settle_activity_medal_group(state, pkg, now, group)?;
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
            if let Some(end) = pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, ORIGINAL)
                .and_then(|row| row.i64("RewardEndTime"))
            {
                if let Some(deadline) = params.get_mut(1) {
                    *deadline = end.to_string();
                }
            }
        }
        "medal_activity_25side_03" => {
            *params = vec![ORIGINAL.into(), "act25side_token_fdrchips".into(), "4000".into()];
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
            *edition = ORIGINAL.to_owned();
            *coin = "act42side_token_pacifier".to_owned();
            *amount = "4000".to_owned();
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
        "medal_activity_11d0_09" => Some(vec!["act11d0".into(), "act11d0_token_currency".into(), "4000".into()]),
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
            let end = pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, ORIGINAL)?.i64("RewardEndTime")?;
            Some(vec![def.params.first()?.clone(), end.to_string()])
        }
        "medal_activity_19side_04" => {
            Some(vec![ORIGINAL.into(), "act19side_token_reagents".into(), "4000".into()])
        }
        "medal_activity_19side_05" => {
            let group = crate::mission::activity_group(pkg, ORIGINAL)?;
            Some(vec![group.mission_ids.join(";"), group.mission_ids.len().to_string()])
        }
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
            let end = pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)?.i64("RewardEndTime")?;
            Some(vec![def.params.first()?.clone(), end.to_string()])
        }
        "medal_activity_20side_03" => Some(vec![id.into(), crate::act20side::coin(id)?.into(), "4000".into()]),
        "medal_activity_20side_04" => {
            let missions = crate::mission::activity_group(pkg, id)?.mission_ids.join(";");
            Some(vec![missions, "50".into()])
        }
        _ => None,
    }
}

fn siracusano_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    use crate::act21side::{economy::ORIGINAL_COIN, ORIGINAL};

    match def.id.as_str() {
        "medal_activity_21side_03" => {
            let mut params = def.params.clone();
            *params.get_mut(1)? = pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, ORIGINAL)?
                .i64("RewardEndTime")?.to_string();
            Some(params)
        }
        "medal_activity_21side_04" => Some(vec![ORIGINAL.into(), ORIGINAL_COIN.into(), "4000".into()]),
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
            let end = pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)?.i64("RewardEndTime")?;
            Some(vec![def.params.first()?.clone(), end.to_string()])
        }
        "medal_activity_27side_04" => {
            let missions = crate::mission::activity_group(pkg, id)?.mission_ids;
            Some(vec![missions.join(";"), missions.len().to_string()])
        }
        _ => None,
    }
}

fn tuning_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    use crate::act29side::ORIGINAL;

    match def.id.as_str() {
        "medal_activity_29side_02" => {
            let deadline = pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, ORIGINAL)?
                .i64("RewardEndTime")?;
            Some(vec![def.params.first()?.clone(), deadline.to_string()])
        }
        "medal_activity_29side_03" => Some(vec![ORIGINAL.into(), "act29side_token_erin".into(), "4000".into()]),
        "medal_activity_29side_05" => {
            let group = crate::mission::activity_group(pkg, ORIGINAL)?;
            Some(vec![group.mission_ids.join(";"), group.mission_ids.len().to_string()])
        }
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

fn refresh_medals_inner(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    scope: MedalScope<'_>,
) -> Result<MedalRefresh, RuleError> {
    let mut out = MedalRefresh::default();
    // 本轮的首次点亮集合（fts 由 <=0 变 >0）：第二轮集齐章只在这些前置章的达成事件里结算。
    // 事件路径（battleFinish / 干员密录）直写 fts 时会把 id 落进 `dnExt.medal.pendingFinished`，
    // 这里并入，保证「前置章由战斗点亮 → 集齐章永久不结算」的事件不会丢（QA4 §4 M1）。
    let mut newly_finished: HashSet<String> = if scope.is_full() {
        pending_finished(state)
    } else {
        HashSet::new()
    };
    // 遍历内容包里的全部勋章（含存档尚未写过的）：官方在进度推进/达成时才写存档条目，
    // 只遍历存档会漏掉尚未被写过的勋章（例：活动期间刚获得的限时章）。
    let defs = medal_defs(pkg, now);
    if !scope.is_full() && !defs.iter().any(|def| scope.includes(pkg, def)) {
        return Ok(out);
    }

    // 事件累计类模板的计数器基线（首次推导后冻结进 dnExt，避免回算值被重复当历史）。
    let baselines = if scope.needs_baselines() {
        let derived_baselines = additive_baselines(state, &defs);
        freeze_baselines(state, &defs, derived_baselines)
    } else {
        HashMap::new()
    };
    // 共享快照只读一次（干员列表与已完成任务集合）。
    let mut ctx = Ctx {
        chars: char_entries(state),
        claimed: claimed_missions(state),
        favor: HashMap::new(),
        stages: None,
        campaign_kills: None,
        char_stories: None,
        story_groups: None,
        tower_levels: None,
        tower_best: None,
        no_mistake: None,
        item_times: None,
        crisis_points: None,
        crisis_v2: None,
        crisis_v1: None,
        rlv2: None,
        crisis_perm_maps: crisis_v2_permanent_maps(&defs),
        baselines,
        themes: None,
    };

    // 第一轮：有模板的勋章按存档回算进度。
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
    for def in defs
        .iter()
        .filter(|def| !def.template.is_empty() && scope.includes(pkg, def))
    {
        let medal_id = &def.id;
        if !casimir_open && medal_id.starts_with("medal_activity_13d5_") {
            continue;
        }
        let template = def.template.as_str();
        let wolumonde = medal_id.starts_with("medal_activity_11d0_");
        let ideal_city = medal_id.starts_with("medal_activity_20side_");
        let act19side = medal_id.starts_with("medal_activity_19side_");
        let siracusano = medal_id.starts_with("medal_activity_21side_");
        let tuning = medal_id.starts_with("medal_activity_29side_");
        let volcano = medal_id.starts_with("medal_activity_27side_");
        let lone_trail = medal_id.starts_with("medal_activity_25side_");
        let firework = act38side::is_medal(medal_id);
        let gunsmith = medal_id.starts_with("medal_activity_42side_");
        let ruin = act44side::is_medal(medal_id);
        let snow = act46side::is_medal(medal_id);
        let halfidle = medal_id.starts_with("medal_activity_1vhalfidle_");
        let autochess_objectives = medal_id == "medal_activity_1vautochess_01";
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
        let dossoles = medal_id.starts_with("medal_activity_12side_");
        let derived = if dossoles {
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
                _ => evaluate(pkg, &mut ctx, state, template, param, now),
            }
        } else {
            evaluate(pkg, &mut ctx, state, template, param, now)
        };
        let Some(derived) = derived else {
            continue;
        };
        let current = state.get(&["medal", "medals", medal_id.as_str()]);
        let fts = current
            .as_ref()
            .and_then(|value| value.get("fts"))
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        // 已达成的勋章不再改写 val（官方达成后冻结该值，例如 66/30），只补 fts。
        if fts > 0 {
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
                let existing_target = current
                    .as_ref()
                    .and_then(|value| value.get("val"))
                    .and_then(Value::as_array)
                    .and_then(|val| val.first())
                    .and_then(Value::as_array)
                    .and_then(|first| first.get(1))
                    .and_then(Value::as_i64);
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
                let current_progress = current
                    .as_ref()
                    .and_then(|value| value.get("val"))
                    .and_then(Value::as_array)
                    .and_then(|val| val.first())
                    .and_then(Value::as_array)
                    .and_then(|first| first.first())
                    .and_then(Value::as_i64);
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
                // 存档里还没有这条勋章时，只在达成（进度到目标）才建条目：不认识的「半程进度」
                // 交给官方事件写入，避免首次同步凭空给真实存档补出几十个 0 进度条目。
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
                if fts <= 0 && progress >= target {
                    state.set_i64(&["medal", "medals", medal_id.as_str(), "fts"], now)?;
                    newly_finished.insert(medal_id.clone());
                    out.updated += 1;
                    out.finished += 1;
                    note_finished(&mut out, def);
                }
            }
        }
    }

    // 第二轮：无模板的集齐章（PreMedalIdList 全部达成，且本轮有前置章首次点亮 → 点亮）。
    //
    // 「本轮首次点亮」= refresh 第一轮回算点亮 + 事件路径（battleFinish/干员密录）落的
    // pendingFinished；不去读「前置章早已达成」的历史状态，因此登录/同步回算不回溯补发
    // （官服 stage_complete_02 至今 fts=-1，见 docs/research/activity-medal-spec.md §2.3/§5）。
    // 集齐章的前置本身也可能是集齐章（当前内容包 0 例）：结算到不动点，新点亮的集齐章
    // 也进 newly_finished（QA4 §5-2，避免嵌套前置一轮不结算）。
    let mut event_finished: Vec<String> = if !scope.is_full() {
        newly_finished.iter().cloned().collect()
    } else {
        Vec::new()
    };
    for id in settle_collection_defs(state, &defs, now, newly_finished)? {
        if !scope.is_full() {
            event_finished.push(id.clone());
        }
        out.updated += 1;
        out.finished += 1;
        if let Some(def) = defs.iter().find(|def| def.id == id) {
            note_finished(&mut out, def);
        }
    }
    // 本轮事件已在集齐章结算里消费完毕：清空 pending（刷新中途失败时保留，下轮重试）。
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

// ---------------------------------------------------------------------------
// 单场战斗统计类勋章（PassStage 统计族）
// ---------------------------------------------------------------------------

/// 单场战斗统计模板：条件在本场满足即点亮（达成型，不累计场次）。
const BATTLE_MEDAL_TEMPLATES: &[&str] = &[
    "PassStageKilled",
    "PassStageKilledLess",
    "PassStageWithSimpleCountMore",
    "PassStageWithSimpleCountLess",
    "PassStageWithSimpleTokenCountMore",
    "PassStageWithSimpleTokenCountLess",
    "PassStageWithSimpleTokenCountMax",
    // 单场战斗统计族（pass-stats，第 120 切片扩展）：11 个达成型模板。
    "PassStageWithBossRush",
    "PassStageWithTrapSurvived",
    "PassStageWithTrapSurvivedLess",
    "PassStageWithCutTree",
    "PassStageWithActiveLess",
    "PassStageWithAtLeast",
    "PassStageWithTechTree",
    "PassStageWithTower",
    "PassStageWithDetailDiffCountMore",
    "PassStageWithLessDeploy",
    "PassStageWithEnemyActiveLess",
    "PassStageWithKillSurvive",
    "PassStageWithDeadInLess",
    "PassStageWithoutBossShield",
    "PassStageWithReedResidue",
    // 单场战报统计（非 PassStage 前缀）：通关任一活动关卡时该统计累计 >= N（getMethod
    // 「通关任一活动关卡时总计改变变奏至少3次」；官服档 medal_activity_29side_07 val=[]）。
    "SimpleTokenCountMoreInManyStages",
    // 活动单场统计（第九十三/一百三十四切片）：活动期间单场达成即点亮。
    "ActivityPassStageWithSimpleTokenCountMore",
    // 矢量突破 V2 单场（活动关池）：通关指定关并按单场统计/敌人计数判定。
    "ActVecBreakV2LevelSimpleEventAtLeast",
    "ActVecBreakV2PassStageWithEnemyKilled",
    "ActVecBreakV2PassStageWithSkillUsed",
];

/// 累计型战斗统计模板：进度 = 存档基线 + 战斗结算累计（跨场累加，不按单场判定）。
///
/// 目标位来自 unlockParam：TotalSimpleTokenCount 取 param[2]，PassStageKilledTotal 取 param[3]。
const CUMULATIVE_BATTLE_TEMPLATES: &[&str] = &[
    "TotalSimpleTokenCount",
    "PassStageKilledTotal",
    "PassStageWithActiveTotal",
    // 活动期间累计族（第一百三十四切片）：按 stage 所属活动窗口记进 dnExt 计数器。
    "ActivityKilledTotal",
    "ActivityBattleHeal",
    "ActivityHoldTaichi",
    "ActivityCutTree",
    "ActivityConfinementTotal",
    "Act25SideSimpleEventAtLeast",
    "ActVecBreakV2SimpleEventAtLeast",
];

/// 一场战斗的统计载荷（解密战报 battleData.stats 的两路计数）。
pub struct BattleMedalStats<'a> {
    /// 本场关卡 id（战报结算的关卡）。
    pub stage_id: &'a str,
    /// 战报 completeState（3 = 三星通关）。
    pub complete_state: i64,
    /// stats.enemyStats：行形如 {"Key":{"enemyId":..,"counterType":..},"Value":N}。
    pub enemy_stats: &'a Value,
    /// stats.charStats：尚未激活的动力装甲由单位死亡计数记录。
    pub char_stats: &'a Value,
    /// stats.extraBattleInfo：统计名到计数的对象 map。
    pub extra_info: &'a Value,
    /// stats.totalHeal：本场总治疗量（ActivityBattleHeal 累计用）。
    pub total_heal: i64,
    pub deepsea_tech: Option<&'a [String]>,
}

/// 分号分隔的 id/统计名清单（去空白、丢空项）。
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

/// JSON 数值读数（数字/数字字符串；布尔 true 记 1；其它记 0）。
pub(crate) fn stat_number(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Number(number)) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|value| value as i64))
            .unwrap_or(0),
        Some(Value::String(text)) => text.trim().parse::<i64>().unwrap_or(0),
        Some(Value::Bool(true)) => 1,
        _ => 0,
    }
}

fn exact_battle_stat(stats: &Value, event: &str) -> i64 {
    stats.as_object().into_iter().flat_map(|rows| rows.iter())
        .filter(|(key, _)| key.split(',').any(|field| field == event))
        .map(|(_, value)| stat_number(Some(value)).max(0))
        .fold(0, i64::saturating_add)
}

/// enemyStats 里指定敌人（可分号多个，空 = 全部）与计数器类型的计数之和。
fn enemy_stat_value(enemy_stats: &Value, enemy_ids: &[String], counter_type: &str) -> i64 {
    let Some(rows) = enemy_stats.as_array() else {
        return 0;
    };
    let mut sum = 0;
    for row in rows {
        let key = row.get("Key");
        let enemy_id = key
            .and_then(|key| key.get("enemyId"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !enemy_ids.is_empty() && !enemy_ids.iter().any(|want| want == enemy_id) {
            continue;
        }
        if !counter_type.is_empty() {
            let counter = key
                .and_then(|key| key.get("counterType"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if counter != counter_type {
                continue;
            }
        }
        sum += stat_number(row.get("Value")).max(0);
    }
    sum
}

/// extraBattleInfo 里指定统计名（可分号多个）的计数之和；兼容裸键与战报复合键。
fn token_stat_value(extra_info: &Value, stat_names: &[String]) -> i64 {
    let Some(map) = extra_info.as_object() else {
        return 0;
    };
    let mut sum = 0i64;
    for (name, value) in map {
        // 同一战报行即使命中多个参数也只计一次，避免重叠统计名导致双计。
        if !stat_names
            .iter()
            .any(|stat| !stat.is_empty() && name.contains(stat))
        {
            continue;
        }
        let count = match value {
            Value::Null | Value::Bool(false) => 0,
            Value::Number(number) => number
                .as_i64()
                .or_else(|| number.as_f64().map(|value| value as i64))
                .unwrap_or(0)
                .max(0),
            Value::String(text) => text
                .trim()
                .parse::<i64>()
                .map(|value| value.max(0))
                .unwrap_or(1),
            _ => 1,
        };
        sum = sum.saturating_add(count);
    }
    sum
}

/// extraBattleInfo 里键名包含指定片段的计数之和（战报键是复合键，参数给的是裸 id）。
///
/// 【读码/实测样本】客户端战报 `battleData.stats.extraBattleInfo` 的键是「统计类型,参数」
/// 复合键（实测样本 `KILL_COUNT,char_4123_ela`，见 D:/develop/DoctorateTs/data/battledata.json:169），
/// 而勋章 UnlockParam 里给的是裸装置/统计 id（如 `trap_025_prison`、`dsshell_overlapped`）。
/// 参考实现 DoctoratePy 对同一字段用「参数是键的子串」聚合（server/mission.py:380-399 的 `args in k`），
/// 本引擎沿用该口径：命中所有键名包含 needle 的条目并求和（缺键 = 0）。
fn battle_info_stat(extra_info: &Value, needle: &str) -> i64 {
    let Some(map) = extra_info.as_object() else {
        return 0;
    };
    let needle = needle.trim();
    if needle.is_empty() {
        return 0;
    }
    map.iter()
        .filter(|(name, _)| name.contains(needle))
        .map(|(_, value)| stat_number(Some(value)).max(0))
        .sum()
}

/// enemyStats 里 (敌人 id, 计数类型) 都命中的第一行计数值；缺行 = 0。
fn enemy_stat_row(enemy_stats: &Value, enemy_id: &str, counter_type: &str) -> i64 {
    let Some(rows) = enemy_stats.as_array() else {
        return 0;
    };
    for row in rows {
        let key = row.get("Key");
        let id = key
            .and_then(|key| key.get("enemyId"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let counter = key
            .and_then(|key| key.get("counterType"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if id == enemy_id && counter == counter_type {
            return stat_number(row.get("Value")).max(0);
        }
    }
    0
}

/// enemyStats 里是否出现过指定敌人 id（忽略计数类型；KillSurvive 用）。
fn enemy_stat_hit(enemy_stats: &Value, enemy_id: &str) -> bool {
    let Some(rows) = enemy_stats.as_array() else {
        return false;
    };
    rows.iter().any(|row| {
        row.get("Key")
            .and_then(|key| key.get("enemyId"))
            .and_then(Value::as_str)
            == Some(enemy_id)
    })
}

/// 达成型模板是否要补写 `val=[[1,1]]`。
///
/// 【实测】官服真实存档里本族 26 枚已达成样本：21 枚 `val=[[1,1]]`，5 枚 `val=[]`
/// （LessDeploy ×3、DetailDiffCountMore ×1、WithoutBossShield ×1）；旧 7 个模板在存档里全部是 `[]`。
/// 因此只对观测到 `[[1,1]]` 的模板补写目标位，LessDeploy/DetailDiffCountMore 保持空 val。
fn battle_template_writes_val(template: &str) -> bool {
    matches!(
        template,
        "PassStageWithBossRush"
            | "PassStageWithTrapSurvived"
            | "PassStageWithTrapSurvivedLess"
            | "PassStageWithCutTree"
            | "PassStageWithActiveLess"
            | "PassStageWithAtLeast"
            | "PassStageWithTechTree"
            | "PassStageWithTower"
            | "PassStageWithEnemyActiveLess"
            | "PassStageWithKillSurvive"
            // 活动单场族（第一百三十四切片）：实测样本 35side_06/35side_07 达标后 val=[[1,1]]。
            | "ActivityPassStageWithSimpleTokenCountMore"
            | "ActVecBreakV2LevelSimpleEventAtLeast"
            | "ActVecBreakV2PassStageWithEnemyKilled"
            | "ActVecBreakV2PassStageWithSkillUsed"
    )
}

/// 参数里的关卡清单（分号分隔）是否包含本场关卡；清单为空视为不限关卡。
fn stage_in_spec(spec: &str, stage_id: &str) -> bool {
    let list = split_stat_list(spec);
    list.is_empty() || list.iter().any(|want| want == stage_id)
}

/// 活动单场族（4 个模板）的判定：参数位与通用单场族不同，param[0] 是活动 id。
///
/// 【参数布局】（medal_table.medalList[].unlockParam，第一百三十四切片实测）
/// - ActivityPassStageWithSimpleTokenCountMore：[活动, 通关门槛, 关卡, 统计键, 至少数]
/// - ActVecBreakV2LevelSimpleEventAtLeast：[活动, 通关门槛, 关卡, 统计键, 至少数]
/// - ActVecBreakV2PassStageWithEnemyKilled：[关卡, 敌人 id, 计数类型, 至少数]
/// - ActVecBreakV2PassStageWithSkillUsed：[关卡, 统计键, 至少数]
///
/// 通关门槛统一叠加 completeState >= 2 下限；所属活动与开放窗口由 record_battle_stats 门控。
fn activity_flag_done(template: &str, param: &[String], stats: &BattleMedalStats<'_>) -> bool {
    match template {
        "ActivityPassStageWithSimpleTokenCountMore" | "ActVecBreakV2LevelSimpleEventAtLeast" => {
            let gate = param_num(param, 1, 3).max(2);
            if stats.complete_state < gate {
                return false;
            }
            if !stage_in_spec(
                param.get(2).map(String::as_str).unwrap_or(""),
                stats.stage_id,
            ) {
                return false;
            }
            let key = param.get(3).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 4, 1).max(1)
        }
        "ActVecBreakV2PassStageWithEnemyKilled" => {
            if stats.complete_state < 2 {
                return false;
            }
            if !stage_in_spec(
                param.first().map(String::as_str).unwrap_or(""),
                stats.stage_id,
            ) {
                return false;
            }
            let enemy = param.get(1).map(String::as_str).unwrap_or("");
            let counter = param.get(2).map(String::as_str).unwrap_or("");
            enemy_stat_row(stats.enemy_stats, enemy, counter) >= param_num(param, 3, 1).max(1)
        }
        "ActVecBreakV2PassStageWithSkillUsed" => {
            if stats.complete_state < 2 {
                return false;
            }
            if !stage_in_spec(
                param.first().map(String::as_str).unwrap_or(""),
                stats.stage_id,
            ) {
                return false;
            }
            let key = param.get(1).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 2, 1).max(1)
        }
        _ => false,
    }
}

/// 单个模板的判定：通关门槛（param[0]）+ 关卡（param[1]）+ 本场统计条件。
fn battle_template_done(def: &MedalDef, stats: &BattleMedalStats<'_>) -> bool {
    let template = def.template.as_str();
    let param = &def.params;
    // 缺失统计与真实的「零次」不同：否则不完整战报会免费满足 <=0 / 零部署等条件，
    // 连带错误点亮镀层。空数组/空对象仍表示本场已上报、且没有对应事件。
    let volcano_bottle = stats.stage_id == "act27side_mo01"
        && template == "PassStageWithSimpleCountMore"
        && param.get(2).is_some_and(|enemy| enemy == "trap_123_stmbot")
        && param.get(3).is_some_and(|counter| counter == "be_killed");
    let firework_show = def.id == act38side::FIREWORK_SHOW;
    let needs_enemy_stats = !volcano_bottle && !firework_show && matches!(
        template,
        "PassStageKilled"
            | "PassStageKilledLess"
            | "PassStageWithSimpleCountMore"
            | "PassStageWithSimpleCountLess"
            | "PassStageWithEnemyActiveLess"
            | "PassStageWithKillSurvive"
            | "ActVecBreakV2PassStageWithEnemyKilled"
    );
    if needs_enemy_stats {
        if !stats.enemy_stats.is_array() {
            return false;
        }
    } else if template != "PassStageWithBossRush" && !stats.extra_info.is_object() {
        return false;
    }
    // 活动单场族参数位不同（param[0] 是活动 id 而不是通关门槛），先分流。
    if matches!(
        template,
        "ActivityPassStageWithSimpleTokenCountMore"
            | "ActVecBreakV2LevelSimpleEventAtLeast"
            | "ActVecBreakV2PassStageWithEnemyKilled"
            | "ActVecBreakV2PassStageWithSkillUsed"
    ) {
        return activity_flag_done(template, param, stats);
    }
    let gate = param_num(param, 0, 2);
    if stats.complete_state < gate.max(2) {
        return false;
    }
    let stage = param.get(1).map(String::as_str).unwrap_or("");
    if !stage_in_spec(stage, stats.stage_id) {
        return false;
    }
    match template {
        "PassStageWithReedResidue" => {
            let expected = match stats.stage_id {
                "act22side_06" => 29i64,
                "act22side_ex08" => 33,
                _ => return false,
            };
            // LogExtraBattleInfoForTile 按终场模式计数。ReedTile 的燃烧模式为 1。
            let extinguished = stat_number(stats.extra_info.get("SIMPLE,tile_reed_mode,0"));
            let burning = stat_number(stats.extra_info.get("SIMPLE,tile_reed_mode,1"));
            let cooldown = stat_number(stats.extra_info.get("SIMPLE,tile_reed_mode,2"));
            let safe = extinguished.saturating_add(cooldown);
            [extinguished, burning, cooldown].iter().all(|n| (0..=expected).contains(n))
                && safe.saturating_add(burning) == expected
                && safe >= param_num(param, 2, expected)
        }
        "PassStageWithDeadInLess" => {
            stats.enemy_stats.as_array().is_some_and(|rows| !rows.is_empty())
                && exact_battle_stat(stats.extra_info, "empgrd_instant_kill") <= param_num(param, 2, -1)
        }
        "PassStageWithoutBossShield" => {
            stats.enemy_stats.as_array().is_some_and(|rows| !rows.is_empty())
                && exact_battle_stat(stats.extra_info, "shield_broken") == 0
        }
        "PassStageKilled" | "PassStageKilledLess" => {
            let enemies = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            // ENCOUNTER 是出场、不是击败；同一敌人有多种统计行，混加会误授章。
            let value = enemy_stat_value(stats.enemy_stats, &enemies, "HP_ZERO");
            if template.ends_with("Less") {
                value <= param_num(param, 3, 0).max(0)
            } else {
                value >= param_num(param, 3, 1).max(1)
            }
        }
        "PassStageWithSimpleCountMore" | "PassStageWithSimpleCountLess" => {
            let enemies = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            let counter = param.get(3).map(|text| text.trim()).unwrap_or("");
            let value = if firework_show {
                let animal = param.get(2).map(String::as_str).unwrap_or("");
                // Act38SideBattleManager.LOG_CARNIVAL 上报 SIMPLE,<装药 id>,carnival。
                crate::mission::activity_battle_event_count(
                    stats.extra_info, stats.enemy_stats, animal, counter,
                )
            } else if volcano_bottle {
                crate::mission::activity_battle_event_count(
                    stats.extra_info, stats.enemy_stats, "trap_123_stmbot", "be_killed",
                )
            } else {
                enemy_stat_value(stats.enemy_stats, &enemies, counter)
            };
            if template.ends_with("Less") {
                value <= param_num(param, 4, 0).max(0)
            } else {
                value >= param_num(param, 4, 1).max(1)
            }
        }
        "PassStageWithSimpleTokenCountMore" | "PassStageWithSimpleTokenCountLess" => {
            let names = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            let value = token_stat_value(stats.extra_info, &names);
            if template.ends_with("Less") {
                value <= param_num(param, 3, 0).max(0)
            } else {
                value >= param_num(param, 3, 1).max(1)
            }
        }
        "PassStageWithSimpleTokenCountMax" => {
            let names = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            token_stat_value(stats.extra_info, &names) >= param_num(param, 3, 1).max(1)
        }
        // —— 单场战斗统计族（pass-stats）：全部已在前置校验里过了「3★ + 目标关卡」。 ——
        "PassStageWithBossRush" => {
            // param = [通关门槛(2), 首领关, 目标数]；门槛与关卡已校验，目标数恒 1。
            true
        }
        "PassStageWithTrapSurvived" => {
            // param = [门槛, 关卡, 装置键, 至少存活数]。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 3, 1).max(1)
        }
        "PassStageWithTrapSurvivedLess" => {
            // param = [门槛, 关卡, 装置键, 存活上限]（缺键记 0）。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) <= param_num(param, 3, 0).max(0)
        }
        "PassStageWithCutTree" => {
            // param = [门槛, 关卡, 装置键, 方向(1=至少/0=至多), 阈值]。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            let value = battle_info_stat(stats.extra_info, key);
            let limit = param_num(param, 4, 0);
            if param.get(3).map(|text| text.trim()).unwrap_or("1") == "1" {
                value >= limit
            } else {
                value <= limit
            }
        }
        "PassStageWithActiveLess" => {
            // param = [门槛, 关卡, 装置键, 计数上限]。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) <= param_num(param, 3, 0).max(0)
        }
        "PassStageWithAtLeast" => {
            // 注意参数位与同族相反：param = [门槛, 关卡, 至少数, 装置/统计键]。
            let key = param.get(3).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 2, 1).max(1)
        }
        "PassStageWithTechTree" => {
            let keys = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            stats.deepsea_tech.is_some_and(|tech| {
                let equipped = keys.iter().filter(|key| tech.contains(key)).count() as i64;
                equipped <= param_num(param, 3, -1)
            })
        }
        "PassStageWithTower" => {
            // param = [门槛, 关卡, 装置键, 至少数]。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            let need = param_num(param, 3, 1).max(1);
            if crate::act11d0::stage_belongs(stats.stage_id) {
                crate::act11d0::tower_captures(stats.extra_info, key).is_some_and(|towers| {
                    towers.values().filter(|capture| capture.held_by_ally()).count() as i64 >= need
                })
            } else {
                battle_info_stat(stats.extra_info, key) >= need
            }
        }
        "PassStageWithDetailDiffCountMore" => {
            // param = [门槛, 关卡, 装置键, 统计键, 至少数]。
            let key = param.get(3).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 4, 1).max(1)
        }
        "PassStageWithLessDeploy" => {
            // param = [门槛, 关卡, 装置键, 部署上限]；语义为严格小于（实测官服样本 limit=8/4/1）。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) < param_num(param, 3, 0)
        }
        "PassStageWithEnemyActiveLess" => {
            // param = [门槛, 关卡, 敌人 id, 计数类型, 上限]；同一 (敌人,计数类型) 行的值 <= 上限（缺行 = 0）。
            let enemy = param.get(2).map(String::as_str).unwrap_or("");
            let counter = param.get(3).map(String::as_str).unwrap_or("");
            enemy_stat_row(stats.enemy_stats, enemy, counter) <= param_num(param, 4, 0).max(0)
        }
        "PassStageWithKillSurvive" => {
            // param = [门槛, 关卡, 敌人 id, (参考忽略的计数类型)]；enemyStats 出现过该敌人即达成。
            enemy_stat_hit(
                stats.enemy_stats,
                param.get(2).map(String::as_str).unwrap_or(""),
            )
        }
        "SimpleTokenCountMoreInManyStages" => {
            // param = [通关门槛, 关卡清单, 战报统计键, 至少次数]；单场战报里该统计累计 >= 阈值。
            // 战报键是复合键（如 `audio_type_changed,...`），按「键名含统计名」聚合（同 battle_info_stat）。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 3, 1).max(1)
        }
        _ => false,
    }
}

fn act19side_battle_medal_done(def: &MedalDef, stats: &BattleMedalStats<'_>) -> bool {
    let param = &def.params;
    if stats.complete_state < param_num(param, 0, 3)
        || !param.get(1).is_some_and(|stage| stage == stats.stage_id)
    {
        return false;
    }
    let event_count = |unit: &str, event: &str| {
        crate::mission::activity_battle_event_count(stats.extra_info, stats.enemy_stats, unit, event)
    };
    match def.template.as_str() {
        "PassStageKilled" => {
            let Some(ids) = param.get(2).and_then(|units| units.split_once(';')) else {
                return false;
            };
            let count = crate::act19side::hidden::armor_defeated(
                stats.enemy_stats,
                stats.extra_info,
                stats.char_stats,
                ids,
            );
            count >= param_num(param, 3, 1).max(1)
        }
        "PassStageKilledLess" => {
            param.get(2).is_some_and(|unit| {
                crate::act19side::hidden::enemy_encountered(stats.enemy_stats, unit)
                    && event_count(unit, "killed") <= param_num(param, 3, 0).max(0)
            })
        }
        "PassStageWithSimpleCountMore" => {
            let Some((unit, event)) = param.get(2).zip(param.get(3)) else {
                return false;
            };
            event_count(unit, event) >= param_num(param, 4, 1).max(1)
        }
        "PassStageWithSimpleTokenCountLess" => {
            let Some((events, token)) = stats.extra_info.as_object().zip(param.get(2)) else {
                return false;
            };
            let count = events
                .iter()
                .filter(|(key, _)| key.rsplit(',').next() == Some(token.as_str()))
                .map(|(_, value)| stat_number(Some(value)).max(0))
                .fold(0, i64::saturating_add);
            count <= param_num(param, 3, 0).max(0)
        }
        _ => false,
    }
}

/// 一场战斗的勋章结算结果：新达成的勋章 id + 累计计数增量。
///
/// 两者都要写进 WAL：重放时用 id 补 fts，用计数器增量复现累计进度。
#[derive(Debug, Default)]
pub struct BattleMedalOutcome {
    /// 本场新达成的勋章 id（单场达成型 + 累计型跨过目标）。
    pub achieved: Vec<String>,
    /// 累计计数增量：(counter_key, delta)，同一计数器键只记一次。
    pub counters: Vec<(String, i64)>,
    /// 累计型勋章达成时的 (medal_id, progress, target)：重放恢复被冻结的 val（崩溃丢失帧）。
    pub vals: Vec<(String, i64, i64)>,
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

/// 累计型模板的目标位（内容包口径；仅在存档没有冻结目标时使用）。
fn cumulative_target(template: &str, param: &[String]) -> Option<i64> {
    let target = match template {
        // [活动 id, 战斗统计键, 目标计数, (排除关卡清单)]
        "TotalSimpleTokenCount" => param_num(param, 2, 0),
        // [通关门槛, 关卡清单, 敌人清单, 目标击杀数]
        "PassStageKilledTotal" => param_num(param, 3, 0),
        // [通关门槛(2), 关卡清单, 装置键, 目标累计数]
        "PassStageWithActiveTotal" => param_num(param, 3, 0),
        // —— 活动累计族（第一百三十四切片）：目标位在参数尾部。 ——
        // [活动, 敌人清单, 目标击杀数]
        "ActivityKilledTotal" => param_num(param, 2, 0),
        // [活动, 目标治疗量]
        "ActivityBattleHeal" | "ActivityHoldTaichi" => param_num(param, 1, 0),
        // [活动, 装置/统计键, 目标累计数]
        "ActivityCutTree" | "ActivityConfinementTotal" | "Act25SideSimpleEventAtLeast" => {
            param_num(param, 2, 0)
        }
        // [活动, 未解析参数位(1/3), 统计键, 目标累计数]
        "ActVecBreakV2SimpleEventAtLeast" => param_num(param, 3, 0),
        _ => 0,
    };
    (target > 0).then_some(target)
}

/// 累计型模板本场的计数增量：返回 (计数器键, 增量)；本场不适用时 None。
///
/// 语义依据内容包 `MedalPerData.GetMethod` 官方文案：TotalSimpleTokenCount 是「活动期间累计
/// 触发某战场统计 N 次」（param[3] 是**排除**的关卡清单，如「不包含教学关」）；PassStageKilledTotal
/// 是「累计击杀清单内敌人 N 个」（param[1] 为计入关卡清单，param[0] 为通关门槛）。
fn cumulative_battle_delta(
    pkg: &Package,
    def: &MedalDef,
    stats: &BattleMedalStats<'_>,
    now: i64,
) -> Option<(String, i64)> {
    let template = def.template.as_str();
    let param = &def.params;
    let key = counter_key(template, param)?;
    match template {
        "TotalSimpleTokenCount" => {
            let activity = param.first().map(String::as_str).unwrap_or("");
            if !activity_cumulative_gate(pkg, activity, stats, now) {
                return None;
            }
            let excluded = split_stat_list(param.get(3).map(String::as_str).unwrap_or(""));
            if excluded.iter().any(|id| id == stats.stage_id) {
                return None;
            }
            let stat = param.get(1).map(String::as_str).unwrap_or("");
            if stat.is_empty() {
                return None;
            }
            let delta = if act44side::is_battle_stat(activity, stat) {
                act44side::battle_stat(stats.extra_info, stat)
            } else {
                token_stat_value(stats.extra_info, &[stat.to_string()])
            };
            (delta > 0).then_some((key, delta))
        }
        "PassStageKilledTotal" => {
            if stats.complete_state < param_num(param, 0, 2).max(2) {
                return None;
            }
            if !stage_in_spec(
                param.get(1).map(String::as_str).unwrap_or(""),
                stats.stage_id,
            ) {
                return None;
            }
            let enemies = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            let delta = if def.id == act38side::BALLOONS {
                act38side::balloon_kills(stats.enemy_stats, &enemies)
            } else {
                enemy_stat_value(stats.enemy_stats, &enemies, "HP_ZERO")
            };
            (delta > 0).then_some((key, delta))
        }
        "PassStageWithActiveTotal" => {
            // param = [通关门槛, 关卡清单, 装置键, 目标累计数]；清单外关卡不计，清单内累加该装置计数。
            if stats.complete_state < param_num(param, 0, 2) {
                return None;
            }
            let list = split_stat_list(param.get(1).map(String::as_str).unwrap_or(""));
            if !list.iter().any(|id| id == stats.stage_id) {
                return None;
            }
            let stat = param.get(2).map(String::as_str).unwrap_or("");
            let delta = battle_info_stat(stats.extra_info, stat);
            (delta > 0).then_some((key, delta))
        }
        // —— 活动累计族（第一百三十四切片）：统一要求 3★、本场关属于该活动、且在活动窗口内。 ——
        "ActivityKilledTotal" => {
            // param = [活动, 敌人清单(;), 目标击杀数]；只计 HP_ZERO（击杀计数类型，见参考实现
            // DoctoratePy/server/mission.py:877 的同一口径），不计 ENCOUNTER 等出场计数。
            let activity = param.first().map(String::as_str).unwrap_or("");
            if !activity_cumulative_gate(pkg, activity, stats, now) {
                return None;
            }
            let enemies = split_stat_list(param.get(1).map(String::as_str).unwrap_or(""));
            let delta = enemy_stat_value(stats.enemy_stats, &enemies, "HP_ZERO");
            (delta > 0).then_some((key, delta))
        }
        "ActivityBattleHeal" => {
            // param = [活动, 目标治疗量]；战报 stats.totalHeal 是整场总治疗量。
            let activity = param.first().map(String::as_str).unwrap_or("");
            if !activity_cumulative_gate(pkg, activity, stats, now) {
                return None;
            }
            (stats.total_heal > 0).then_some((key, stats.total_heal))
        }
        "ActivityHoldTaichi" => {
            if !activity_cumulative_gate(pkg, param.first()?, stats, now) {
                return None;
            }
            let delta = exact_battle_stat(stats.extra_info, "locate_on_tile_yinyang");
            (delta > 0).then_some((key, delta))
        }
        "Act25SideSimpleEventAtLeast" => {
            let activity = param.first().map(String::as_str)?;
            if !crate::act25side::content::stage_belongs(stats.stage_id)
                || crate::act25side::content::edition_at(pkg, now, false) != Some(activity)
            {
                return None;
            }
            let delta = battle_info_stat(stats.extra_info, param.get(1)?);
            (delta > 0).then_some((key, delta))
        }
        "ActivityCutTree" | "ActivityConfinementTotal" => {
            // param = [活动, 装置/统计键, 目标累计数]；键按复合键子串聚合（同 battle_info_stat）。
            let activity = param.first().map(String::as_str).unwrap_or("");
            if !activity_cumulative_gate(pkg, activity, stats, now) {
                return None;
            }
            let stat = param.get(1).map(String::as_str).unwrap_or("");
            let delta = battle_info_stat(stats.extra_info, stat);
            (delta > 0).then_some((key, delta))
        }
        "ActVecBreakV2SimpleEventAtLeast" => {
            // param = [活动, 未解析参数位(1/3), 统计键, 目标累计数]；param[1] 含义未明（记 WEAK），
            // 只用活动 + 统计键门控。
            let activity = param.first().map(String::as_str).unwrap_or("");
            if !activity_cumulative_gate(pkg, activity, stats, now) {
                return None;
            }
            let stat = param.get(2).map(String::as_str).unwrap_or("");
            let delta = battle_info_stat(stats.extra_info, stat);
            (delta > 0).then_some((key, delta))
        }
        _ => None,
    }
}

/// 战斗结算后按战报统计结算勋章，返回本场新达成的 id 与累计计数增量。
///
/// 单场统计族（达成型）在本场满足条件即点亮；累计族（TotalSimpleTokenCount /
/// PassStageKilledTotal）先把本场增量记账进 `dnExt.medal.counters.<key>`，再按「存档基线 +
/// 计数器」判是否跨过目标（目标位优先沿用存档冻结值）。已达成的章直接跳过，因此重复结算/
/// 旧存档不会回退。调用方负责把返回值写进 WAL（重放补 fts 与计数器）。
pub fn record_battle_stats(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    started_at: i64,
    stats: &BattleMedalStats<'_>,
) -> Result<BattleMedalOutcome, RuleError> {
    let mut out = BattleMedalOutcome::default();
    let act_dp = crate::act_dp::stage_belongs(pkg, stats.stage_id);
    if stats.complete_state < 2 && !(act_dp && stats.complete_state == 1) {
        return Ok(out);
    }
    let lone_trail = crate::act25side::content::stage_belongs(stats.stage_id);
    let tuning = crate::act29side::stage_belongs(stats.stage_id);
    let terra = crate::act36side::is_stage(stats.stage_id);
    let firework = crate::act38side::stage_belongs(stats.stage_id);
    let gunsmith = crate::act42side::stage_belongs(stats.stage_id);
    let act54side = crate::act54side::stage_belongs(stats.stage_id);
    let act55side = crate::act55side::stage_belongs(stats.stage_id);
    let act19side = crate::act19side::stage_belongs(stats.stage_id);
    let act53side = crate::arkodc::standard_stage(stats.stage_id);
    let ruin = crate::act44side::stage_belongs(stats.stage_id);
    let snow = crate::act46side::stage_belongs(stats.stage_id);
    let collab_sequel = stage_activity_id(stats.stage_id) == Some(crate::act24side::COLLAB_SEQUEL);
    let vec_break = crate::vec_break::stage_belongs(pkg, stats.stage_id);
    let boss_rush = crate::boss_rush::stage_belongs(pkg, stats.stage_id);
    let football = crate::football::stage_belongs(pkg, stats.stage_id);
    let act9d0 = crate::act9d0::uses_shared_stages(pkg, stats.stage_id);
    let battle_time = if act9d0 || act19side || lone_trail || tuning || terra || firework || gunsmith || ruin || snow || collab_sequel || act53side || act54side || act55side || vec_break || boss_rush || act_dp || football {
        started_at
    } else {
        now
    };
    let activity_open = if act9d0 {
        Some(crate::act9d0::edition_for_stage(pkg, stats.stage_id, battle_time).is_some())
    } else if lone_trail {
        Some(crate::act25side::content::edition_at(pkg, battle_time, false).is_some())
    } else if act19side {
        Some(crate::act19side::edition_at(pkg, battle_time, false).is_some())
    } else if gunsmith {
        Some(crate::act42side::content::edition_at(pkg, battle_time, false).is_some())
    } else if firework {
        Some(crate::act38side::edition_at(pkg, battle_time, false).is_some())
    } else if ruin {
        Some(crate::act44side::edition_at(pkg, battle_time, false).is_some())
    } else if snow {
        Some(crate::act46side::edition_at(pkg, battle_time, false).is_some())
    } else if act54side {
        Some(crate::act54side::stage_open(pkg, stats.stage_id, battle_time))
    } else if act53side {
        Some(crate::arkodc::stage_open(pkg, stats.stage_id, battle_time))
    } else if act55side {
        Some(crate::act55side::stage_open(pkg, stats.stage_id, battle_time))
    } else if crate::act24side::is_stage(stats.stage_id) {
        crate::act24side::stage_open(pkg, stats.stage_id, battle_time)
    } else if crate::act12side::is_stage(stats.stage_id) {
        Some(crate::act12side::active_id(pkg, now).is_some())
    } else if tuning {
        Some(crate::act29side::active_id(pkg, battle_time).is_some())
    } else {
        stage_activity(pkg, stats.stage_id).map(|activity| medal_activity_open(pkg, activity, battle_time))
    };
    if activity_open == Some(false) {
        return Ok(out);
    }
    let defs = medal_defs(pkg, battle_time);
    for def in defs.iter() {
        if stats.complete_state < 2 || !BATTLE_MEDAL_TEMPLATES.contains(&def.template.as_str()) {
            continue;
        }
        if entry_done(state, &def.id) {
            continue;
        }
        if def.id == "medal_activity_12side_105" && !stats.extra_info.is_object() {
            continue;
        }
        if matches!(
            def.template.as_str(),
            "ActivityPassStageWithSimpleTokenCountMore" | "ActVecBreakV2LevelSimpleEventAtLeast"
        ) && !activity_cumulative_gate(
            pkg,
            def.params.first().map(String::as_str).unwrap_or(""),
            stats,
            if act9d0 { battle_time } else { now },
        ) {
            continue;
        }
        let done = if def.id.starts_with("medal_activity_19side_") {
            act19side_battle_medal_done(def, stats)
        } else {
            battle_template_done(def, stats)
        };
        if !done {
            continue;
        }
        ensure_medal_entry(state, &def.id)?;
        // 官服样本里多数模板达成时冻结 `val=[[1,1]]`（见 battle_template_writes_val）。
        if battle_template_writes_val(&def.template) || def.id == "medal_activity_19side_08" {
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
        let mut stages: Option<HashMap<String, i64>> = None;
        for def in stage_medals {
            if entry_done(state, &def.id) {
                continue;
            }
            let need = param_num(&def.params, 0, 1);
            if stats.complete_state < need {
                continue;
            }
            let spec = def.params.get(1).map(String::as_str).unwrap_or("");
            if !stage_in_spec(spec, stats.stage_id) {
                continue;
            }
            if activity_open != Some(true) {
                continue;
            }
            let wanted = split_stat_list(spec);
            let target = match param_num(&def.params, 2, 0) {
                value if value > 0 => value,
                _ => wanted.len() as i64,
            };
            if target <= 0 {
                continue;
            }
            let stages = stages.get_or_insert_with(|| load_stages(state));
            let progress = wanted
                .iter()
                .filter(|id| stages.get(id.as_str()).copied().unwrap_or(0) >= need)
                .count() as i64;
            if progress <= saved_progress(state, &def.id) {
                continue;
            }
            let exists = state.get(&["medal", "medals", def.id.as_str()]).is_some();
            if !exists
                && progress < target
                && !act19side
                && !act53side
                && !act55side
                && !vec_break
                && !act38side::is_medal(&def.id)
                && !act44side::is_medal(&def.id)
                && !act46side::is_medal(&def.id)
            {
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
    let derived = additive_baselines(state, &defs);
    let baselines = freeze_baselines(state, &defs, derived);
    let mut seen: HashSet<String> = HashSet::new();
    for def in defs.iter() {
        if !CUMULATIVE_BATTLE_TEMPLATES.contains(&def.template.as_str()) {
            continue;
        }
        if stats.complete_state < 2 && def.template != "TotalSimpleTokenCount" {
            continue;
        }
        let Some((key, delta)) = cumulative_battle_delta(pkg, def, stats, battle_time) else {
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
            let saved_target = saved_target(state, &def.id);
            let defined_target = cumulative_target(&def.template, &def.params);
            let balloons = def.id == act38side::BALLOONS;
            let ruin = act44side::is_medal(&def.id);
            let snow = act46side::is_medal(&def.id);
            let taichi = def.template == "ActivityHoldTaichi";
            let use_defined_target = def.id == "medal_activity_13d5_02" || balloons || ruin || taichi;
            let target = if use_defined_target {
                defined_target
            } else {
                saved_target.or(defined_target)
            };
            let Some(target) = target else {
                continue;
            };
            let base = baselines.get(&key).copied().unwrap_or(0);
            let progress = base
                .saturating_add(counter_value(state, &key))
                .max(saved_progress(state, &def.id));
            let exists = state.get(&["medal", "medals", &def.id]).is_some();
            if progress < target && !exists && !balloons && !ruin && !vec_break && !act53side && !snow && !act_dp && !taichi {
                continue;
            }
            ensure_medal_entry(state, &def.id)?;
            if progress > saved_progress(state, &def.id)
                || (use_defined_target && saved_target != Some(target))
            {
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
    // 集齐章属于最后一枚前置章完成的同一事件，连同原章一起返回给 WAL 记录。
    let collections = settle_collection_medals(state, pkg, now, &out.achieved)?;
    out.achieved.extend(collections);
    mark_pending_finished(state, &out.achieved);
    Ok(out)
}

/// WAL 重放前冻结累计基线。
///
/// 在恢复第一条战斗累计记录之前调用：先冻结原存档基线，再回填累计计数/val。
/// 若先恢复 val 再推导基线，恢复值会被当成新的历史进度，与计数器重复相加。
pub fn prepare_battle_medal_replay(state: &mut PlayerState, pkg: &Package, now: i64) {
    let defs = medal_defs(pkg, now);
    let derived = additive_baselines(state, &defs);
    freeze_baselines(state, &defs, derived);
}

/// 每条 WAL 只能记账一次；调用方以快照/WAL 序列边界保证这一点。
pub fn apply_battle_counters(state: &mut PlayerState, counters: &[(String, i64)]) {
    for (key, delta) in counters {
        bump_counter(state, key, *delta);
    }
}

/// WAL 重放：恢复战斗结算写入的 `val`（累计族达成时的冻结值 + 活动关卡章的部分进度）。
///
/// 只前移不后退：重放重试/快照已包含更高进度时保持原值。活动关卡章（PassStageSome）
/// 的进度可能尚未达成（progress < target），因此不能再要求 progress >= target；
/// 但「存档里本来没有这条」时只允许达成态创建，避免重放凭空补出半程进度条目。
pub fn apply_battle_medal_vals(
    state: &mut PlayerState,
    vals: &[(String, i64, i64)],
) -> Result<(), RuleError> {
    for (medal_id, progress, target) in vals {
        if *target <= 0 || *progress <= 0 {
            continue;
        }
        let exists = state.get(&["medal", "medals", medal_id.as_str()]).is_some();
        if !exists && *progress < *target {
            continue;
        }
        ensure_medal_entry(state, medal_id)?;
        if *progress > saved_progress(state, medal_id) {
            state.set_value(
                &["medal", "medals", medal_id.as_str(), "val"],
                json!([[progress, target]]),
            )?;
        }
    }
    Ok(())
}

/// WAL 重放：按战斗结算记下的勋章 id 补写 fts（已是达成态则跳过，幂等）。
///
/// 返回本次真正补写 fts 的 id。重放没有稳定的响应边界（发生在物化/首个请求之前，
/// 且崩溃重试可能重复执行），调用方只应记录日志，不要据此下发 push。
pub fn apply_battle_medals(
    state: &mut PlayerState,
    medal_ids: &[String],
    now: i64,
) -> Result<Vec<String>, RuleError> {
    let mut applied = Vec::new();
    for medal_id in medal_ids {
        if entry_done(state, medal_id) {
            continue;
        }
        ensure_medal_entry(state, medal_id)?;
        state.set_i64(&["medal", "medals", medal_id.as_str(), "fts"], now)?;
        applied.push(medal_id.clone());
    }
    // 重放补写 fts 同样是一次「达成事件」：落 pending，崩溃恢复后的下一轮 refresh
    // 仍能结算集齐章（QA4 §4 M1 的 WAL 重放臂）。
    if !applied.is_empty() {
        mark_pending_finished(state, &applied);
    }
    Ok(applied)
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
