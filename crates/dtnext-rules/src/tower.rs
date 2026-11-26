//! /tower/* —— 保全派驻（爬塔）对局状态机、结算、层首通奖励、赛季任务与扫荡（切片 68）。
//!
//! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/tower/（routes / tower-game /
//! tower-reward / tower-settle）。数据全部来自官方内容包 `climb_tower_table`（20 塔 / 207 层 /
//! 96 赛季任务 / 12 赛季）。
//!
//! 与参考实现的**有意差异**（参考实现的已知缺陷，见 docs/research/tower-spec.md §6）：
//! - 状态机守卫：参考实现对任意调用顺序都照写，会写坏档 / 产生幻影对局；这里每个对局端点都
//!   校验 `current.status.state` 与 battleStart 记录的战斗凭证，非法顺序回 400（客户端可纠正）。
//! - 战斗判定只看 `completeState`（2=胜利、3=完美；其余含 1/0 一律按未通关，不推进层数），
//!   参考实现只把 `===1` 当失败；`battleStart` 记录 `pendingBattle`，`battleFinish` 校验并消费，
//!   重复提交不会把下一层置 pass。
//! - 招募轮次用 `detailConst.charRecruitTimes`（=2）显式计数，每层两轮；参考实现 count 只增不重置，
//!   第 4 层起退化为一轮。
//! - `layerReward` 只允许「本局塔的已通关层」或「该塔历史 best 之内的层」，参考实现给任意
//!   tower+layers 就发 token。
//! - 奖励统一经 `crate::item::grant` 入账（inventory / status），扫荡扣费走 `crate::item::deduct`，
//!   不再直接写 inventory。
//!
//! 时间由调用方传入（秒）；随机（招募候选）用调用方给的显式种子，WAL 重放同种子同结果。

use aes::cipher::generic_array::GenericArray;
use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

use crate::ext::{ext_get, ext_remove, ext_set};
use crate::item::{deduct, grant, GrantedItem};
use crate::RuleError;

const TOWER_TABLE: &str = "climb_tower_table";
const TOWER_CLASS: &str = "clz_Torappu_ClimbTowerTable";
const TOWERS: &str = "Towers";
const LEVELS: &str = "Levels";
const MAIN_CARDS: &str = "MainCards";
const SUB_CARDS: &str = "SubCards";
const TACTICAL_BUFFS: &str = "TacticalBuffs";
const SEASON_INFOS: &str = "SeasonInfos";
const MISSION_DATA: &str = "MissionData";
const MISSION_GROUP: &str = "MissionGroup";
const UNIEQUIP_TABLE: &str = "uniequip_table";
const EQUIP_DICT: &str = "EquipDict";
const CHARACTER_TABLE: &str = "character_table";
const CHARS_CONTAINER: &str = "Characters";
const PROFESSION_ENUM: &str = "enum__Torappu_ProfessionCategory";
const ITEM_TYPE_ENUM: &str = crate::item::ITEM_TYPE_ENUM;

/// 战斗数据解密的固定前缀（客户端 AES-128-CBC：key = md5(prefix + loginTime)）。
const BATTLE_KEY_PREFIX: &str = "pM6Umv*^hVQuB6t&";

/// 当前对局里 `battleStart` 记录、`battleFinish` 消费的战斗凭证键
/// （落在服务端专用分区 `dnExt.tower.pending`，不下发客户端）。
const PENDING_BATTLE: &str = "pending";
const ASSIST_USED: &str = "assistUsed";
const NO_ASSIST_RECORDS: &str = "noAssistRecords";
const CURRENT_REWARD: &str = "currentReward";
const SWEEP_ITEM: &str = "EXTERMINATION_AGENT";

/// 本局已失败次数（`dnExt.tower.runFailures`）与「无失误通关」标记
/// （`dnExt.tower.noMistake.<towerId>`）。隐藏勋章要求整局没有出现过失败，
/// 这项信息只在服务端有意义，因此同样落在 dnExt，不下发客户端。
const RUN_FAILURES: &str = "runFailures";
const NO_MISTAKE: &str = "noMistake";

/// 战术配置的 8 个职业键（顺序固定，与客户端 TowerTactical 同名）。
const TACTICAL_KEYS: [&str; 8] = [
    "PIONEER", "WARRIOR", "TANK", "SNIPER", "CASTER", "SUPPORT", "MEDIC", "SPECIAL",
];

/// 默认（空）对局状态：建局/结算后 `current` 就是这个形状。
const STATE_NONE: &str = "NONE";

/// initCard 请求的槽位。
#[derive(Debug, Clone, PartialEq)]
pub struct TowerSlot {
    pub char_inst_id: i64,
    pub skill_index: Option<i64>,
    pub current_equip: Option<String>,
}

/// battleFinish 解析出的 trap 信息（响应字段 `trap`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrapInfo {
    pub id: String,
    pub alias: String,
}

impl TrapInfo {
    pub fn to_json(&self) -> Value {
        json!({ "id": self.id, "alias": self.alias })
    }
}

/// battleFinish 结果：`decrypt_failed` 时路由回失败投影（drop/isNewRecord/trap 空 + 空增量）。
#[derive(Debug, Clone, Default)]
pub struct BattleFinishOutcome {
    pub decrypt_failed: bool,
    pub passed: bool,
    /// 解密得到的 `completeState`（WAL 重放用；解密失败时为 0）。
    pub complete_state: i64,
    pub trap: Vec<TrapInfo>,
    /// 本次通关是否刷新该塔（普通/应急分开）已通关层数纪录（响应 `isNewRecord`）。
    pub is_new_record: bool,
    /// 本次通关对「任务酬劳统计」的增量（响应 `drop`，元素形状见 [`TallyDrop`]）。
    pub drop: Vec<TallyDrop>,
    /// 任务酬劳统计的前后值（响应 `reward.low/high` 的 from/to）。
    pub reward: SweepReward,
}

/// 任务酬劳统计的单条增量（响应 `drop` 元素：`ClimbTowerBattleFinishDropInfo`）。
#[derive(Debug, Clone, Default)]
pub struct TallyDrop {
    pub item_id: String,
    pub before: i64,
    pub after: i64,
    /// 该物品本周期额度是否已计入上限（客户端据此显示「已达上限」）。
    pub max: bool,
}

impl TallyDrop {
    pub fn to_json(&self) -> Value {
        json!({
            "itemId": self.item_id,
            "before": self.before,
            "after": self.after,
            "max": self.max,
        })
    }
}

/// settleGame 结果（响应只有 ts，奖励经 delta 的 inventory 变化体现）。
#[derive(Debug, Clone, Default)]
pub struct TowerSettleOutcome {
    pub cleared_layers: i64,
    pub granted: Vec<GrantedItem>,
}

/// 扫荡奖励区间（响应 `reward.low/high` 的 from/to）。
#[derive(Debug, Clone, Default)]
pub struct SweepReward {
    pub low_from: i64,
    pub low_to: i64,
    pub high_from: i64,
    pub high_to: i64,
}

impl SweepReward {
    pub fn to_json(&self) -> Value {
        json!({
            "low": { "from": self.low_from, "to": self.low_to },
            "high": { "from": self.high_from, "to": self.high_to },
        })
    }
}

/// 扫荡结果（ok=false 时路由回 `{"result":1, ...delta}`）。
#[derive(Debug, Clone, Default)]
pub struct TowerSweepOutcome {
    pub ok: bool,
    pub reward: SweepReward,
    pub tower: String,
    pub is_hard: bool,
    pub best: i64,
}

// ---------------------------------------------------------------------------
// 内容包访问（缺表一律安全降级，不 panic）
// ---------------------------------------------------------------------------

/// `climb_tower_table.DetailConst` 的归一视图（缺表时用官方常量兜底）。
#[derive(Debug, Clone)]
struct DetailConst {
    lower_item: String,
    higher_item: String,
    lower_limit: i64,
    higher_limit: i64,
    sweep_cost: i64,
    squad_mem_start: i64,
    recruit_times: i64,
    recruit_choice: i64,
    assist_limit: i64,
    sweep_start: i64,
    sweep_open_normal: i64,
    sweep_open_hard: i64,
}

impl Default for DetailConst {
    fn default() -> Self {
        Self {
            lower_item: "mod_update_token_1".to_string(),
            higher_item: "mod_update_token_2".to_string(),
            lower_limit: 60,
            higher_limit: 24,
            sweep_cost: 2,
            squad_mem_start: 0,
            recruit_times: 2,
            recruit_choice: 5,
            assist_limit: 1,
            sweep_start: 0,
            sweep_open_normal: 1,
            sweep_open_hard: 1,
        }
    }
}

fn detail_const(package: Option<&Package>) -> DetailConst {
    let mut out = DetailConst::default();
    let Some(root) = package.and_then(|pkg| pkg.root_record(TOWER_TABLE, TOWER_CLASS)) else {
        return out;
    };
    let Some(detail) = root.table("DetailConst") else {
        return out;
    };
    if let Some(value) = detail.str("LowerItemId") {
        out.lower_item = value.to_string();
    }
    if let Some(value) = detail.str("HigherItemId") {
        out.higher_item = value.to_string();
    }
    if let Some(value) = detail.i64("LowerItemLimit") {
        out.lower_limit = value;
    }
    if let Some(value) = detail.i64("HigherItemLimit") {
        out.higher_limit = value;
    }
    if let Some(value) = detail.i64("SweepCostCount") {
        out.sweep_cost = value;
    }
    if let Some(value) = detail.i64("SquadMemStartTime") {
        out.squad_mem_start = value;
    }
    if let Some(value) = detail.i64("CharRecruitTimes") {
        out.recruit_times = value.max(1);
    }
    if let Some(value) = detail.i64("CharRecruitChoiceCount") {
        out.recruit_choice = value.max(1);
    }
    if let Some(value) = detail.i64("AssistCharLimit") {
        out.assist_limit = value.max(0);
    }
    if let Some(value) = detail.i64("SweepStartTime") {
        out.sweep_start = value.max(0);
    }
    if let Some(value) = detail.i64("SweepOpenOrdinaryLayer") {
        out.sweep_open_normal = value.max(1);
    }
    if let Some(value) = detail.i64("SweepOpenDifficultLayer") {
        out.sweep_open_hard = value.max(1);
    }
    out
}

fn tower_record<'a>(package: Option<&'a Package>, tower_id: &str) -> Option<Record<'a>> {
    package?.record(TOWER_TABLE, TOWERS, tower_id)
}

fn list_strings(record: Record<'_>, field: &str) -> Vec<String> {
    let Some(list) = record.list(field) else {
        return Vec::new();
    };
    (0..list.len())
        .filter_map(|index| list.str(index).map(str::to_string))
        .collect()
}

/// 该塔在指定模式下的关卡 id 列表（未知塔/该模式无关卡时为空）。
fn tower_levels(package: Option<&Package>, tower_id: &str, is_hard: bool) -> Vec<String> {
    let Some(record) = tower_record(package, tower_id) else {
        return Vec::new();
    };
    let field = if is_hard { "HardLevels" } else { "Levels" };
    list_strings(record, field)
}

/// 关卡 id → 层号（`levels[levelId].layerNum`；未知返回 0）。
fn level_sort(package: Option<&Package>, level_id: &str) -> i64 {
    package
        .and_then(|pkg| pkg.record(TOWER_TABLE, LEVELS, level_id))
        .and_then(|record| record.i64("LayerNum"))
        .unwrap_or(0)
}

/// 某层首通奖励档 `(lowerItemCount, higherItemCount)`（普通/困难各 6 档）。
fn layer_reward_row(package: Option<&Package>, sort: i64, is_hard: bool) -> Option<(i64, i64)> {
    let root = package?.root_record(TOWER_TABLE, TOWER_CLASS)?;
    let field = if is_hard {
        "RewardInfoListHardMode"
    } else {
        "RewardInfoList"
    };
    let list = root.list(field)?;
    for index in 0..list.len() {
        let Some(row) = list.table(index) else {
            continue;
        };
        if row.i64("StageSort") != Some(sort) {
            continue;
        }
        return Some((
            row.i64("LowerItemCount").unwrap_or(0),
            row.i64("HigherItemCount").unwrap_or(0),
        ));
    }
    None
}

fn main_card_known(package: Option<&Package>, card_id: &str) -> bool {
    package
        .and_then(|pkg| pkg.record(TOWER_TABLE, MAIN_CARDS, card_id))
        .is_some()
}

fn sub_card_known(package: Option<&Package>, card_id: &str) -> bool {
    package
        .and_then(|pkg| pkg.record(TOWER_TABLE, SUB_CARDS, card_id))
        .is_some()
}

/// 战术配置合法：buff 已登记，且 `tacticalBuffs[buff].profession` 与请求键一致。
fn tactical_known(package: Option<&Package>, profession: &str, buff_id: &str) -> bool {
    let Some(record) = package.and_then(|pkg| pkg.record(TOWER_TABLE, TACTICAL_BUFFS, buff_id))
    else {
        return false;
    };
    let Some(value) = record.i64("Profession") else {
        return false;
    };
    let Some(pkg) = package else {
        return false;
    };
    pkg.enum_name(PROFESSION_ENUM, value) == Some(profession)
}

fn equip_known(package: Option<&Package>, equip_id: &str) -> bool {
    package
        .and_then(|pkg| pkg.record(UNIEQUIP_TABLE, EQUIP_DICT, equip_id))
        .is_some()
}

fn char_profession(package: Option<&Package>, char_id: &str) -> Option<String> {
    let record = package?.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?;
    let value = record.i64("Profession")?;
    package?
        .enum_name(PROFESSION_ENUM, value)
        .map(str::to_string)
}

/// 干员势力 id（`MainPower` 的 nationId / groupId / teamId，与参考实现同口径）。
fn char_power_ids(package: Option<&Package>, char_id: &str) -> Vec<String> {
    let Some(record) =
        package.and_then(|pkg| pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id))
    else {
        return Vec::new();
    };
    let Some(power) = record.table("MainPower") else {
        return Vec::new();
    };
    ["NationId", "GroupId", "TeamId"]
        .iter()
        .filter_map(|field| power.str(field).map(str::to_string))
        .collect()
}

/// 训练塔：`towers[towerId].towerType` 归一后为 TRAINING 或 0（excel 把枚举序列化成数字）。
fn is_training_tower(package: Option<&Package>, tower_id: &str) -> bool {
    let Some(record) = tower_record(package, tower_id) else {
        return false;
    };
    let Some(value) = record.i64("TowerType") else {
        return false;
    };
    value == 0
}

#[derive(Debug, Clone)]
struct SeasonInfo {
    id: String,
    start: i64,
    end: i64,
    towers: Vec<String>,
    replicated_towers: Vec<String>,
}

fn season_infos(package: Option<&Package>) -> Vec<SeasonInfo> {
    let Some(package) = package else {
        return Vec::new();
    };
    let Some(keys) = package.keys(TOWER_TABLE, SEASON_INFOS) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(keys.len());
    for key in keys {
        let Some(record) = package.record(TOWER_TABLE, SEASON_INFOS, &key) else {
            continue;
        };
        out.push(SeasonInfo {
            id: key,
            start: record.i64("StartTs").unwrap_or(0),
            end: record.i64("EndTs").unwrap_or(0),
            towers: list_strings(record, "Towers"),
            replicated_towers: list_strings(record, "ReplicatedTowers"),
        });
    }
    out
}

fn current_season(package: Option<&Package>, now: i64) -> Option<SeasonInfo> {
    season_infos(package)
        .into_iter()
        .find(|season| now >= season.start && now <= season.end)
}

// ---------------------------------------------------------------------------
// 奖励周期（「任务酬劳」可入库额度 + 周期清理记录）
// ---------------------------------------------------------------------------
//
// prts.wiki「保全派驻」：奖励周期每月 16 日 04:00 刷新；一个奖励周期内最多入库
// 60 个数据增补条 + 24 个数据增补仪（`DetailConst.lowerItemLimit/higherItemLimit`），
// 每清理一个阶段得到的报酬先暂存在「当次任务酬劳统计」里，任务结算（settleGame）时入库；
// 每个区域的「周期清理记录」（layerReward）不计入该额度。派驻周期 = 4 个奖励周期，
// 派驻周期刷新时周期清理记录重置（可重新挑战、重新获得首通报酬）。
// 存档形状对齐官服 `tower.season.period = {termTs, items, cur, len}`：termTs 是本期
// 结束时刻（含），items 是**本周期已入库数**（`mod_update_token_* → 累计已获得条数`，
// 缺省为 0、只在结算/扫荡入库时写；未打过保全派驻时是 `{}`，官方存档实证），
// cur/len 是奖励周期在派驻周期内的序号；`cur` 是 **0 基**下标（官服存档实证：
// season_12 第 3 个奖励周期 cur=2，season_7 第 2 个 cur=1）。

/// 一个派驻周期包含的奖励周期数。
const PERIOD_CYCLE_LEN: i64 = 4;
/// 奖励周期在每月 16 日 04:00（+8 时区）刷新。
const PERIOD_REFRESH_DAY: i64 = 16;
const PERIOD_REFRESH_HOUR: i64 = 4;
/// 存档时间一律是 UTC 秒；玩法日界按 +8 时区计算（与 mission 引擎同口径）。
const LOCAL_TZ_OFFSET: i64 = 8 * 3600;

/// 不晚于 `now` 的奖励周期起点（绝对时间戳，UTC 秒）。
fn period_start(now: i64) -> i64 {
    let local = now + LOCAL_TZ_OFFSET;
    let (mut year, mut month, _) = civil_from_days(local.div_euclid(86_400));
    let mut start =
        days_from_civil(year, month, PERIOD_REFRESH_DAY) * 86_400 + PERIOD_REFRESH_HOUR * 3600;
    if start > local {
        // 本月 16 日 04:00 还没到 → 取上一月
        if month == 1 {
            year -= 1;
            month = 12;
        } else {
            month -= 1;
        }
        start =
            days_from_civil(year, month, PERIOD_REFRESH_DAY) * 86_400 + PERIOD_REFRESH_HOUR * 3600;
    }
    start - LOCAL_TZ_OFFSET
}

/// 周期结束时刻（含）：下一个周期起点 - 1（官服 `termTs` 同口径）。
fn period_end(start: i64) -> i64 {
    // 周期最长 31 天，+32 天必然落在下一周期起点之后。
    period_start(start + 32 * 86_400) - 1
}

/// `season_start` 之后已经过去的完整奖励周期数（0 = 身处赛季第一个周期）。
fn cycles_since(season_start: i64, now: i64) -> i64 {
    let mut index = 0i64;
    let mut start = period_start(now);
    while start > season_start && index < 1_000 {
        index += 1;
        start = period_start(start - 1);
    }
    index
}

/// 1582 年后的公历日期（Howard Hinnant 的 civil_from_days）。
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    (year, month, day)
}

/// 公历日期 → 1970-01-01 起的天数。
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - if month <= 2 { 1 } else { 0 };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 同步 `season.period`：跨奖励周期清空「已入库数」；跨派驻周期清空周期清理记录。
///
/// 幂等：同一 `now` 域内重复调用不改变任何字段，WAL 重放同 `record.ts` 同结果。
fn ensure_period(package: Option<&Package>, root: &mut Value, now: i64) {
    let start = period_start(now);
    let end = period_end(start);
    let season_start = current_season(package, now).map(|info| info.start);
    // `cur` 是当前奖励周期在派驻周期内的 0 基下标。锚点是「赛季内第一个 16 日 04:00 边界」：
    // season1（2022-12-15 12:00）与 season7（2024-12-05 10:00）是中途开赛，直接用
    // season_start 会多算 1（官服两档 cur=1 / 真实档 cur=1，见 tmp/s152/tower-notes.md §4）。
    let cur = season_start
        .map(|start_ts| {
            let first = period_start(start_ts);
            let anchor = if first == start_ts {
                start_ts
            } else {
                period_start(first + 32 * 86_400)
            };
            cycles_since(anchor, now).clamp(0, PERIOD_CYCLE_LEN - 1)
        })
        .unwrap_or(0);
    let prev_term = at_i64(&root["season"]["period"], "termTs");
    let prev_cur = at_i64(&root["season"]["period"], "cur");
    // 派驻周期回绕判定：同一派驻周期内 cur 每月严格 +1（0 基：0..3）；cur 不再增大
    // （含跳过整期后从 3 直接落到 0/1）即说明已经进入下一个派驻周期，周期清理记录应重置。
    let cycle_wrapped = prev_term != 0 && prev_term != end && cur <= prev_cur;
    if prev_term != end || prev_cur != cur {
        let period = &mut root["season"]["period"];
        period["termTs"] = json!(end);
        // 官方只记「本周期已入库数」，周期刷新时清空、不预置额度（参考实现
        // DoctoratePy `tower.py:122` 用 setdefault(...,0)，结算时 `items += reward`）。
        period["items"] = json!({});
        period["cur"] = json!(cur);
        period["len"] = json!(PERIOD_CYCLE_LEN);
    }
    if cycle_wrapped {
        // 派驻周期刷新：周期清理记录重置（best/hardBest 等历史进度保留）。
        if let Some(towers) = root["outer"]["towers"].as_object_mut() {
            for record in towers.values_mut() {
                if record.get("reward").map(Value::is_array).unwrap_or(false) {
                    record["reward"] = json!([]);
                }
            }
        }
    }
}

/// 一个关卡（`levels[levelId]`）的作战报酬展示条目。
#[derive(Debug, Clone)]
struct LevelDrop {
    item_id: String,
    min: i64,
    max: i64,
}

/// 读 `levels[levelId].DropInfo.DisplayDropInfo`（字典 entry 的 Key/Value 两列）。
fn level_drops(package: Option<&Package>, level_id: &str) -> Vec<LevelDrop> {
    let Some(package) = package else {
        return Vec::new();
    };
    let Some(level) = package.record(TOWER_TABLE, LEVELS, level_id) else {
        return Vec::new();
    };
    let Some(drop_info) = level.table("DropInfo") else {
        return Vec::new();
    };
    let Some(list) = drop_info.list("DisplayDropInfo") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let item_id = value
            .str("ItemId")
            .or_else(|| entry.str("Key"))
            .unwrap_or_default()
            .to_string();
        if item_id.is_empty() {
            continue;
        }
        let min = value.i64("MinCount").unwrap_or(0).max(0);
        let max = value.i64("MaxCount").unwrap_or(min).max(min);
        out.push(LevelDrop { item_id, min, max });
    }
    out
}

/// 任务酬劳统计保存在 dnExt，旧的客户端分区值只用于一次性迁入。
fn current_tally(state: &mut PlayerState, root: &Value) -> (i64, i64) {
    let tally = ext_get(state, &["tower", CURRENT_REWARD])
        .unwrap_or_else(|| root["current"]["reward"].clone());
    (at_i64(&tally, "low").max(0), at_i64(&tally, "high").max(0))
}

/// 把一层的作战报酬并入任务酬劳统计，返回本层的 drop 明细（受本周期额度上限截断）。
///
/// 官方数据里每层 `MinCount == MaxCount`（逐层值与 `RewardInfoList` 完全一致），
/// 因此取 `MinCount` 即可；区间非空时按 `MinCount` 取保守下界（见 docs/research/tower-spec.md）。
fn accumulate_level_drops(
    state: &mut PlayerState,
    root: &mut Value,
    package: Option<&Package>,
    level_id: &str,
) -> Result<Vec<TallyDrop>, RuleError> {
    let detail = detail_const(package);
    // 额度上限按「已入库数」扣减，超出部分不入本次任务统计。
    let used_low = at_i64(&root["season"]["period"]["items"], &detail.lower_item).max(0);
    let used_high = at_i64(&root["season"]["period"]["items"], &detail.higher_item).max(0);
    let room_low = (detail.lower_limit - used_low).max(0);
    let room_high = (detail.higher_limit - used_high).max(0);
    let (mut low, mut high) = current_tally(state, root);
    let mut out = Vec::new();
    for entry in level_drops(package, level_id) {
        let mut drop = TallyDrop {
            item_id: entry.item_id.clone(),
            ..Default::default()
        };
        // 官方数据 `MinCount == MaxCount`（逐层值与 `RewardInfoList` 完全一致），取 MinCount；
        // 若将来出现区间，保守取下界（不臆造概率），MinCount 缺失时才退回 MaxCount。
        let gain = if entry.min > 0 { entry.min } else { entry.max };
        if entry.item_id == detail.lower_item {
            drop.before = low;
            low = (low + gain).min(room_low);
            drop.after = low;
            drop.max = low >= room_low;
        } else if entry.item_id == detail.higher_item {
            drop.before = high;
            high = (high + gain).min(room_high);
            drop.after = high;
            drop.max = high >= room_high;
        } else {
            // 数据里目前只有两种数据增补物品；其它物品（未来新增）不计入任务酬劳统计。
            drop.before = 0;
            drop.after = 0;
            continue;
        }
        out.push(drop);
    }
    ext_set(
        state,
        &["tower", CURRENT_REWARD],
        json!({ "low": low, "high": high }),
    )?;
    Ok(out)
}

/// 结算任务酬劳统计：按本周期「剩余可入库数」（limit - 已入库）发放，超出部分作废，
/// 清空统计，返回实发物品。
fn settle_tally(
    state: &mut PlayerState,
    package: Option<&Package>,
    root: &mut Value,
    now: i64,
) -> Result<Vec<GrantedItem>, RuleError> {
    let detail = detail_const(package);
    let (low, high) = current_tally(state, root);
    if let Some(current) = root["current"].as_object_mut() {
        current.remove("reward");
    }
    if low == 0 && high == 0 {
        let _ = ext_remove(state, &["tower", CURRENT_REWARD]);
        return Ok(Vec::new());
    }
    let used_low = at_i64(&root["season"]["period"]["items"], &detail.lower_item).max(0);
    let used_high = at_i64(&root["season"]["period"]["items"], &detail.higher_item).max(0);
    let take_low = low.min((detail.lower_limit - used_low).max(0));
    let take_high = high.min((detail.higher_limit - used_high).max(0));
    root["season"]["period"]["items"][&detail.lower_item] = json!(used_low + take_low);
    root["season"]["period"]["items"][&detail.higher_item] = json!(used_high + take_high);
    let mut granted = Vec::new();
    if take_low > 0 {
        grant(state, now, &detail.lower_item, "MATERIAL", take_low)?;
        granted.push(GrantedItem {
            id: detail.lower_item.clone(),
            count: take_low,
            ty: "MATERIAL".to_string(),
        });
    }
    if take_high > 0 {
        grant(state, now, &detail.higher_item, "MATERIAL", take_high)?;
        granted.push(GrantedItem {
            id: detail.higher_item.clone(),
            count: take_high,
            ty: "MATERIAL".to_string(),
        });
    }
    let _ = ext_remove(state, &["tower", CURRENT_REWARD]);
    Ok(granted)
}
/// 扫荡（常态事务代理卡）跳过整塔作战时的作战报酬：逐层按 `MinCount` 累加，按当期额度入库。
///
/// 语义依据 prts.wiki：代理卡「跳过作战并立即结算相应报酬」，因此不再进任务酬劳统计，
/// 而是直接受本周期「可入库额度」约束后入账；每层的取值口径与正常作战一致（下界）。
///
/// 只计算并返回实发条目（不直接入库）：调用方与周期清理记录一起 grant，避免重复发放。
fn sweep_tally(
    package: Option<&Package>,
    root: &mut Value,
    tower_id: &str,
    is_hard: bool,
    cleared_layers: i64,
) -> Vec<GrantedItem> {
    let detail = detail_const(package);
    let mut low = 0i64;
    let mut high = 0i64;
    for level_id in tower_levels(package, tower_id, is_hard)
        .into_iter()
        .take(cleared_layers.max(0) as usize)
    {
        for entry in level_drops(package, &level_id) {
            let gain = if entry.min > 0 { entry.min } else { entry.max };
            if entry.item_id == detail.lower_item {
                low += gain;
            } else if entry.item_id == detail.higher_item {
                high += gain;
            }
        }
    }
    let used_low = at_i64(&root["season"]["period"]["items"], &detail.lower_item).max(0);
    let used_high = at_i64(&root["season"]["period"]["items"], &detail.higher_item).max(0);
    let take_low = low.min((detail.lower_limit - used_low).max(0));
    let take_high = high.min((detail.higher_limit - used_high).max(0));
    root["season"]["period"]["items"][&detail.lower_item] = json!(used_low + take_low);
    root["season"]["period"]["items"][&detail.higher_item] = json!(used_high + take_high);
    let mut granted = Vec::new();
    if take_low > 0 {
        granted.push(GrantedItem {
            id: detail.lower_item.clone(),
            count: take_low,
            ty: "MATERIAL".to_string(),
        });
    }
    if take_high > 0 {
        granted.push(GrantedItem {
            id: detail.higher_item.clone(),
            count: take_high,
            ty: "MATERIAL".to_string(),
        });
    }
    granted
}
fn mission_ids_of_group(package: Option<&Package>, season_id: &str) -> Vec<String> {
    let Some(record) = package.and_then(|pkg| pkg.record(TOWER_TABLE, MISSION_GROUP, season_id))
    else {
        return Vec::new();
    };
    list_strings(record, "MissionIds")
}

#[derive(Debug, Clone)]
struct MissionDef {
    template: String,
    param: Vec<String>,
    rewards: Vec<GrantedItem>,
}

fn mission_def(package: Option<&Package>, mission_id: &str) -> Option<MissionDef> {
    let package = package?;
    let record = package.record(TOWER_TABLE, MISSION_DATA, mission_id)?;
    let mut param = Vec::new();
    if let Some(list) = record.list("Param") {
        for index in 0..list.len() {
            if let Some(value) = list.str(index) {
                param.push(value.to_string());
            }
        }
    }
    let mut rewards = Vec::new();
    if let Some(list) = record.list("Rewards") {
        for index in 0..list.len() {
            let Some(bundle) = list.table(index) else {
                continue;
            };
            let Some(id) = bundle.str("Id") else {
                continue;
            };
            let count = bundle.i64("Count").unwrap_or(0);
            if count <= 0 {
                continue;
            }
            let ty = package
                .enum_name(ITEM_TYPE_ENUM, bundle.i64("Type").unwrap_or(0))
                .unwrap_or("MATERIAL")
                .to_string();
            rewards.push(GrantedItem {
                id: id.to_string(),
                count,
                ty,
            });
        }
    }
    Some(MissionDef {
        template: record.str("Template").unwrap_or("").to_string(),
        param,
        rewards,
    })
}

/// 任务目标值（参考实现口径：TowerRecruit 取 param[1]、TowerSettleLayer 取 param[3]，其余 1）。
fn mission_target(mission: &MissionDef) -> i64 {
    let pick = |index: usize| -> i64 {
        mission
            .param
            .get(index)
            .and_then(|raw| raw.parse::<i64>().ok())
            .unwrap_or(1)
            .max(1)
    };
    match mission.template.as_str() {
        "TowerRecruit" => pick(1),
        "TowerSettleLayer" => pick(3),
        _ => 1,
    }
}

// ---------------------------------------------------------------------------
// 存档 tower 分区读写（整分区读改写，缺字段按官服形状补齐）
// ---------------------------------------------------------------------------

fn empty_tactical() -> Value {
    let mut map = Map::new();
    for key in TACTICAL_KEYS {
        map.insert(key.to_string(), Value::String(String::new()));
    }
    Value::Object(map)
}

fn empty_current() -> Value {
    json!({
        "status": {
            "state": STATE_NONE,
            "tower": "",
            "coord": 0,
            "tactical": empty_tactical(),
            "strategy": "OPTIMIZE",
            "start": 0,
            "isHard": false,
        },
        "layer": [],
        "cards": {},
        "godCard": { "id": "", "subGodCardId": "" },
        "halftime": { "count": 0, "candidate": [], "canGiveUp": false },
        "trap": [],
    })
}

/// 补齐 tower 分区的全部必需字段（不写档，返回归一后的值）。
fn ensure_tower_value(mut root: Value) -> Value {
    if !root.is_object() {
        root = json!({});
    }
    let object = root.as_object_mut().expect("root object");
    if !object.get("current").map(Value::is_object).unwrap_or(false) {
        object.insert("current".to_string(), empty_current());
    }
    if !object.get("outer").map(Value::is_object).unwrap_or(false) {
        object.insert("outer".to_string(), json!({}));
    }
    if !object.get("season").map(Value::is_object).unwrap_or(false) {
        object.insert("season".to_string(), json!({}));
    }
    let outer = object
        .get_mut("outer")
        .and_then(Value::as_object_mut)
        .expect("outer object");
    outer.entry("training").or_insert_with(|| json!({}));
    outer.entry("towers").or_insert_with(|| json!({}));
    outer.entry("hasTowerPass").or_insert_with(|| json!(0));
    outer.entry("pickedGodCard").or_insert_with(|| json!({}));
    outer.entry("tactical").or_insert_with(empty_tactical);
    outer.entry("strategy").or_insert_with(|| json!("NONE"));
    let season = object
        .get_mut("season")
        .and_then(Value::as_object_mut)
        .expect("season object");
    season.entry("id").or_insert_with(|| json!(""));
    season.entry("finishTs").or_insert_with(|| json!(0));
    season.entry("missions").or_insert_with(|| json!({}));
    season.entry("passWithGodCard").or_insert_with(|| json!({}));
    season.entry("slots").or_insert_with(|| json!({}));
    season
        .entry("period")
        .or_insert_with(|| json!({ "termTs": 0, "items": {}, "cur": 0, "len": 0 }));
    root
}

fn read_tower(state: &mut PlayerState) -> Value {
    let root = state.get(&["tower"]).unwrap_or_else(|| json!({}));
    ensure_tower_value(root)
}

fn store_tower(state: &mut PlayerState, root: Value) -> Result<bool, RuleError> {
    let mut root = root;
    let legacy_reward = root["current"].get("reward").cloned();
    if let Some(reward) = legacy_reward {
        if ext_get(state, &["tower", CURRENT_REWARD]).is_none() {
            ext_set(state, &["tower", CURRENT_REWARD], reward)?;
        }
        if let Some(current) = root["current"].as_object_mut() {
            current.remove("reward");
        }
    }
    Ok(state.set_value(&["tower"], root)?)
}

/// syncData 周期刷新：跨奖励周期重置可入库额度、跨派驻周期清空周期清理记录。
///
/// 与 `refresh_monthly_shop` / `credit_shop_refresh_daily` 同属「读档后按时间补齐」，
/// 在 syncData 的 live 与 WAL 重放两条路径上都要调用（否则离线跨期后额度不刷新）。
pub fn refresh_period(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> Result<bool, RuleError> {
    let mut root = read_tower(state);
    ensure_period(package, &mut root, now);
    let tower_history = root["outer"]["towers"].clone();
    ensure_season_missions(package, &mut root["season"], &tower_history, now);
    store_tower(state, root)
}

fn at_i64(value: &Value, key: &str) -> i64 {
    value.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn at_bool(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn at_str<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn current_state(root: &Value) -> &str {
    root.get("current")
        .and_then(|current| current.get("status"))
        .map(|status| at_str(status, "state"))
        .unwrap_or(STATE_NONE)
}

fn require_state(root: &Value, expected: &str) -> Result<(), RuleError> {
    let state = current_state(root);
    if state == expected {
        return Ok(());
    }
    Err(RuleError::bad_request(format!(
        "保全派驻状态非法：当前 {state}，期望 {expected}"
    )))
}

/// 招募候选随机种子：(uid, WAL seq, now, tag) 的 FNV-1a 64；重放同参数 -> 同候选。
pub fn tower_seed(uid: &str, seq: u64, now: i64, tag: &str) -> u64 {
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    let mut add = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
        }
    };
    add(uid.as_bytes());
    add(&seq.to_le_bytes());
    add(&now.to_le_bytes());
    add(tag.as_bytes());
    hash
}

/// splitmix64：[0, n) 均匀取值。
struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self {
            state: seed ^ 0x9E37_79B9_7F4A_7C15,
        }
    }

    fn below(&mut self, n: usize) -> usize {
        if n <= 1 {
            return 0;
        }
        (crate::random::next_u64(&mut self.state) % n as u64) as usize
    }
}

// ---------------------------------------------------------------------------
// 建局 / 初始化 / 战斗 / 招募（对局状态机）
// ---------------------------------------------------------------------------

/// /tower/createGame —— 按塔表建层列表，`current` 置 INIT_GOD_CARD。
///
/// 返回 `Ok(false)` 表示「未知塔 / 该模式无关卡」→ 路由回 200 result:1；
/// 已有进行中的对局返回 400（参考实现会直接覆盖旧对局，见 spec R1）。
pub fn create_game(
    state: &mut PlayerState,
    package: Option<&Package>,
    tower: &str,
    is_hard: bool,
    now: i64,
) -> Result<bool, RuleError> {
    let mut root = read_tower(state);
    ensure_period(package, &mut root, now);
    if current_state(&root) != STATE_NONE {
        return Err(RuleError::bad_request("已有进行中的保全派驻对局，请先结算"));
    }
    let levels = tower_levels(package, tower, is_hard);
    if levels.is_empty() {
        return Ok(false);
    }
    let layer: Vec<Value> = levels
        .iter()
        .map(|level| json!({ "id": level, "try": 0, "pass": 0 }))
        .collect();
    let mut current = empty_current();
    {
        let status = current
            .get_mut("status")
            .and_then(Value::as_object_mut)
            .expect("status object");
        status.insert("state".to_string(), json!("INIT_GOD_CARD"));
        status.insert("tower".to_string(), json!(tower));
        status.insert("start".to_string(), json!(now));
        status.insert("isHard".to_string(), json!(is_hard));
    }
    current["layer"] = Value::Array(layer);
    root["current"] = current;
    store_tower(state, root)?;
    ext_set(state, &["tower", RUN_FAILURES], json!(0))?;
    let _ = ext_remove(state, &["tower", CURRENT_REWARD]);
    ext_set(state, &["tower", ASSIST_USED], json!(false))?;
    Ok(true)
}

/// /tower/initGodCard —— 校验主神卡登记，写 godCard.id 与 INIT_BUFF。
pub fn init_god_card(
    state: &mut PlayerState,
    package: Option<&Package>,
    god_card_id: &str,
) -> Result<(), RuleError> {
    let mut root = read_tower(state);
    require_state(&root, "INIT_GOD_CARD")?;
    if !main_card_known(package, god_card_id) {
        return Err(RuleError::bad_request(format!("未知神卡：{god_card_id}")));
    }
    root["current"]["status"]["state"] = json!("INIT_BUFF");
    root["current"]["godCard"]["id"] = json!(god_card_id);
    store_tower(state, root)?;
    Ok(())
}

/// /tower/initGame —— 校验战术配置，写 strategy/tactical 与 INIT_CARD。
pub fn init_game(
    state: &mut PlayerState,
    package: Option<&Package>,
    strategy: &str,
    tactical: &Value,
) -> Result<(), RuleError> {
    let mut root = read_tower(state);
    require_state(&root, "INIT_BUFF")?;
    let Some(map) = tactical.as_object() else {
        return Err(RuleError::bad_request(
            "tactical 必须是职业到战术 buff 的对象",
        ));
    };
    let mut normalized = empty_tactical();
    for key in TACTICAL_KEYS {
        let buff = map.get(key).and_then(Value::as_str).unwrap_or("");
        if !buff.is_empty() {
            if !tactical_known(package, key, buff) {
                return Err(RuleError::bad_request(format!(
                    "未知战术配置：{key}={buff}"
                )));
            }
        }
        normalized[key] = json!(buff);
    }
    root["current"]["status"]["state"] = json!("INIT_CARD");
    root["current"]["status"]["strategy"] = json!(strategy);
    root["current"]["status"]["tactical"] = normalized.clone();
    root["outer"]["tactical"] = normalized;
    root["outer"]["strategy"] = json!(strategy);
    store_tower(state, root)?;
    Ok(())
}

/// /tower/initCard —— 写本局卡组与编队记忆，置 STANDBY。空 slots 返回 Ok(false)（200 result:1）。
pub fn init_card(
    state: &mut PlayerState,
    package: Option<&Package>,
    slots: &[TowerSlot],
    assist: &Value,
) -> Result<bool, RuleError> {
    let mut root = read_tower(state);
    require_state(&root, "INIT_CARD")?;
    if slots.is_empty() {
        return Ok(false);
    }
    if !assist.is_null() && !assist.is_array() {
        return Err(RuleError::bad_request("assist 必须是数组"));
    }
    let assist_list = assist.as_array().cloned().unwrap_or_default();
    if assist_list.len() as i64 > detail_const(package).assist_limit {
        return Err(RuleError::bad_request("助战干员数量超过保全派驻限制"));
    }
    for entry in &assist_list {
        let uid = entry.get("uid").and_then(Value::as_str).unwrap_or("");
        let char_id = entry.get("charId").and_then(Value::as_str).unwrap_or("");
        let template_id = entry.get("templateId");
        if uid.is_empty()
            || char_id.is_empty()
            || template_id.is_some_and(|value| !value.is_null() && !value.is_string())
            || package
                .and_then(|pkg| pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id))
                .is_none()
        {
            return Err(RuleError::bad_request("保全派驻助战数据无效"));
        }
    }
    let chars = state.get(&["troop", "chars"]).unwrap_or_else(|| json!({}));
    let chars = chars.as_object().cloned().unwrap_or_default();
    let mut squad = Vec::with_capacity(slots.len());
    let mut cards = Map::new();
    for (index, slot) in slots.iter().enumerate() {
        let key = slot.char_inst_id.to_string();
        let Some(char) = chars.get(&key) else {
            return Err(RuleError::bad_request(format!(
                "未知干员实例：{}",
                slot.char_inst_id
            )));
        };
        if let Some(equip) = slot.current_equip.as_deref() {
            if !equip.is_empty() && !equip_known(package, equip) {
                return Err(RuleError::bad_request(format!("未知装备：{equip}")));
            }
        }
        squad.push(json!({
            "charInstId": slot.char_inst_id,
            "skillIndex": slot.skill_index.unwrap_or(0),
            "currentEquip": slot.current_equip.clone(),
        }));
        let card = char_card_from(char, &key, slot.skill_index, slot.current_equip.as_deref());
        cards.insert((index + 1).to_string(), Value::Object(card));
    }
    root["current"]["status"]["state"] = json!("STANDBY");
    root["outer"]["squad"] = Value::Array(squad);
    root["current"]["cards"] = Value::Object(cards);
    ext_set(
        state,
        &["tower", ASSIST_USED],
        json!(!assist_list.is_empty()),
    )?;
    store_tower(state, root)?;
    Ok(true)
}

/// 干员实例（`troop.chars[instId]`） → 爬塔卡组卡牌（字段对齐参考实现 tower-game.ts:250-292）。
fn char_card_from(
    char: &Value,
    inst_id: &str,
    skill_index: Option<i64>,
    current_equip: Option<&str>,
) -> Map<String, Value> {
    let mut card = Map::new();
    card.insert(
        "charId".to_string(),
        char.get("charId").cloned().unwrap_or(json!("")),
    );
    card.insert("type".to_string(), json!("CHAR"));
    card.insert("instId".to_string(), json!(inst_id));
    card.insert("relation".to_string(), json!(inst_id));
    card.insert(
        "defaultSkillIndex".to_string(),
        json!(skill_index
            .or_else(|| char.get("defaultSkillIndex").and_then(Value::as_i64))
            .unwrap_or(0)),
    );
    let equip = current_equip
        .filter(|value| !value.is_empty())
        .map(|value| json!(value))
        .or_else(|| char.get("currentEquip").cloned())
        .unwrap_or(Value::Null);
    card.insert("currentEquip".to_string(), equip);
    for key in [
        "evolvePhase",
        "level",
        "favorPoint",
        "potentialRank",
        "mainSkillLvl",
        "equip",
        "skin",
        "skills",
    ] {
        card.insert(
            key.to_string(),
            char.get(key).cloned().unwrap_or(Value::Null),
        );
    }
    card
}
/// /tower/battleStart —— 记录坐标与尝试次数，并登记本场战斗凭证。
pub fn battle_start(
    state: &mut PlayerState,
    stage_id: &str,
    battle_id: &str,
) -> Result<(), RuleError> {
    let mut root = read_tower(state);
    require_state(&root, "STANDBY")?;
    let layer = root["current"]["layer"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let coord = layer
        .iter()
        .position(|entry| at_str(entry, "id") == stage_id)
        .ok_or_else(|| RuleError::bad_request(format!("未知保全派驻关卡：{stage_id}")))?;
    root["current"]["status"]["coord"] = json!(coord);
    root["current"]["layer"][coord]["try"] = json!(at_i64(&layer[coord], "try") + 1);
    ext_set(
        state,
        &["tower", PENDING_BATTLE],
        json!({ "stageId": stage_id, "battleId": battle_id }),
    )?;
    store_tower(state, root)?;
    Ok(())
}

/// /tower/battleFinish —— 解密战斗数据（或重放给定结论）并推进层/状态。
pub fn battle_finish(
    state: &mut PlayerState,
    package: Option<&Package>,
    login_time: i64,
    data: &str,
    seed: u64,
) -> Result<BattleFinishOutcome, RuleError> {
    let outcome = match decrypt_battle_data(data, login_time) {
        Ok(value) => value,
        Err(_) => {
            // 参考实现：坏载荷按失败投影处理（200 + 空增量），不写档。
            return Ok(BattleFinishOutcome {
                decrypt_failed: true,
                ..Default::default()
            });
        }
    };
    let complete_state = at_i64(&outcome, "completeState");
    let trap = parse_trap(&outcome);
    apply_battle_result(state, package, complete_state, trap, seed)
}

/// 重放路径：WAL 里记录了解密结论（completeState + trap + seed），不再解密原始 data。
pub fn battle_finish_replay(
    state: &mut PlayerState,
    package: Option<&Package>,
    complete_state: i64,
    trap: &[(String, String)],
    seed: u64,
) -> Result<BattleFinishOutcome, RuleError> {
    let trap = trap
        .iter()
        .map(|(id, alias)| TrapInfo {
            id: id.clone(),
            alias: alias.clone(),
        })
        .collect();
    apply_battle_result(state, package, complete_state, trap, seed)
}

/// 战斗结论落档：2/3 视为通关；其余（失败/中断）不推进，但消费战斗凭证。
fn apply_battle_result(
    state: &mut PlayerState,
    package: Option<&Package>,
    complete_state: i64,
    trap: Vec<TrapInfo>,
    seed: u64,
) -> Result<BattleFinishOutcome, RuleError> {
    let mut root = read_tower(state);
    require_state(&root, "STANDBY")?;
    let coord = at_i64(&root["current"]["status"], "coord").max(0) as usize;
    let layer = root["current"]["layer"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let Some(entry) = layer.get(coord) else {
        return Err(RuleError::bad_request("当前没有可结算的保全派驻层"));
    };
    let stage_id = at_str(entry, "id").to_string();
    let pending = ext_get(state, &["tower", PENDING_BATTLE])
        .map(|value| at_str(&value, "stageId").to_string())
        .unwrap_or_default();
    if pending != stage_id {
        return Err(RuleError::bad_request(
            "战斗凭证缺失或与当前层不匹配（请先 battleStart）",
        ));
    }
    let passed = complete_state == 2 || complete_state == 3;
    let mut out = BattleFinishOutcome {
        passed,
        complete_state,
        ..Default::default()
    };
    let tower_id = at_str(&root["current"]["status"], "tower").to_string();
    let is_hard = at_bool(&root["current"]["status"], "isHard");
    let (tally_low_before, tally_high_before) = current_tally(state, &root);
    let mut finished_tower = false;
    if passed {
        let layer_count = layer.len();
        // 层作战报酬先记入「任务酬劳统计」（settleGame 时按周期剩余可入库数发放）。
        out.drop = accumulate_level_drops(state, &mut root, package, &stage_id)?;
        let (tally_low_after, tally_high_after) = current_tally(state, &root);
        out.reward = SweepReward {
            low_from: tally_low_before,
            low_to: tally_low_after,
            high_from: tally_high_before,
            high_to: tally_high_after,
        };
        // 新纪录：本局已通关层数（坐标递增）超过该塔历史 best/hardBest。
        let best_field = if is_hard { "hardBest" } else { "best" };
        let best_before = at_i64(&root["outer"]["towers"][&tower_id], best_field);
        out.is_new_record = (coord as i64 + 1) > best_before;
        root["current"]["layer"][coord]["pass"] = json!(1);
        if layer_count >= 3 && coord == 2 {
            root["current"]["status"]["state"] = json!("SUB_GOD_CARD_RECRUIT");
            root["current"]["trap"] = Value::Array(trap.iter().map(TrapInfo::to_json).collect());
        } else if coord + 1 == layer_count {
            root["current"]["status"]["state"] = json!("END");
            finished_tower = true;
        } else {
            root["current"]["status"]["state"] = json!("RECRUIT");
        }
        root["current"]["status"]["coord"] = json!(coord + 1);
        let rounds = detail_const(package).recruit_times;
        root["current"]["halftime"]["count"] = json!(rounds);
        let candidate = build_recruit_candidate(state, package, &root["current"]["cards"], seed);
        root["current"]["halftime"]["candidate"] = candidate;
    }
    if !passed {
        // 未通关：统计不变，reward 的 from/to 相同（客户端据此显示 0 增量）。
        out.reward = SweepReward {
            low_from: tally_low_before,
            low_to: tally_low_before,
            high_from: tally_high_before,
            high_to: tally_high_before,
        };
    }
    let failures = ext_get(state, &["tower", RUN_FAILURES])
        .and_then(|value| value.as_i64())
        .unwrap_or(0);
    if !passed {
        ext_set(state, &["tower", RUN_FAILURES], json!(failures + 1))?;
    } else if finished_tower {
        // 整局没有失败过才算「保全工作没有出现失误」——隐藏勋章的条件。
        if failures == 0 && !tower_id.is_empty() {
            ext_set(state, &["tower", NO_MISTAKE, tower_id.as_str()], json!(1))?;
        }
        let _ = ext_remove(state, &["tower", RUN_FAILURES]);
    }
    let _ = ext_remove(state, &["tower", PENDING_BATTLE]);
    out.trap = trap;
    store_tower(state, root)?;
    Ok(out)
}

/// 从解密后的战斗数据解析 trap（`extraBattleInfo` 里 `DETAILED,<id>,<alias>,legion_gain_reward_trap`）。
fn parse_trap(value: &Value) -> Vec<TrapInfo> {
    let Some(info) = value
        .get("battleData")
        .and_then(|battle| battle.get("stats"))
        .and_then(|stats| stats.get("extraBattleInfo"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for key in info.keys() {
        if !key.starts_with("DETAILED") || !key.ends_with("legion_gain_reward_trap") {
            continue;
        }
        let parts: Vec<&str> = key.split(',').collect();
        if parts.len() >= 3 {
            out.push(TrapInfo {
                id: parts[1].to_string(),
                alias: parts[2].to_string(),
            });
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 战斗数据解密（AES-128-CBC + PKCS7，key = md5(prefix + loginTime)）
// ---------------------------------------------------------------------------

/// 客户端 `loginTime` 取存档 `pushFlags.status`（syncData 刷新）；取不到时退化为 0（解密必失败）。
pub fn login_time_of(state: &mut PlayerState) -> i64 {
    state.get_i64(&["pushFlags", "status"]).unwrap_or(0)
}

/// 解密客户端战斗数据：hex → 末 16 字节 IV，其余 AES-128-CBC 密文 → JSON。
pub(crate) fn decrypt_battle_data(data: &str, login_time: i64) -> Result<Value, ()> {
    let bytes = hex::decode(data).map_err(|_| ())?;
    if bytes.len() < 32 || bytes.len() % 16 != 0 {
        return Err(());
    }
    let split = bytes.len() - 16;
    let (cipher_text, iv) = bytes.split_at(split);
    let digest = md5_bytes(format!("{BATTLE_KEY_PREFIX}{login_time}").as_bytes());
    let key = GenericArray::from_slice(&digest);
    let iv = GenericArray::from_slice(iv);
    let mut buffer = cipher_text.to_vec();
    let plain = cbc::Decryptor::<aes::Aes128>::new(key, iv)
        .decrypt_padded_mut::<Pkcs7>(&mut buffer)
        .map_err(|_| ())?;
    serde_json::from_slice(plain).map_err(|_| ())
}

/// MD5（RFC 1321）——只用于推导战斗数据的 AES key，不用于安全用途。
fn md5_bytes(input: &[u8]) -> [u8; 16] {
    const SHIFTS: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    // MD5 常量表（RFC 1321 的 floor(2^32 * |sin(i+1)|)，直接写死避免浮点差异）。
    let table: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    let mut state: [u32; 4] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476];
    let mut message = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_le_bytes());
    for chunk in message.chunks_exact(64) {
        let mut words = [0u32; 16];
        for (index, word) in words.iter_mut().enumerate() {
            let start = index * 4;
            *word = u32::from_le_bytes([
                chunk[start],
                chunk[start + 1],
                chunk[start + 2],
                chunk[start + 3],
            ]);
        }
        let [mut a, mut b, mut c, mut d] = state;
        for index in 0..64 {
            let (f, g) = match index / 16 {
                0 => ((b & c) | (!b & d), index),
                1 => ((d & b) | (!d & c), (5 * index + 1) % 16),
                2 => (b ^ c ^ d, (3 * index + 5) % 16),
                _ => (c ^ (b | !d), (7 * index) % 16),
            };
            let rotated = a
                .wrapping_add(f)
                .wrapping_add(table[index])
                .wrapping_add(words[g])
                .rotate_left(SHIFTS[index])
                .wrapping_add(b);
            a = d;
            d = c;
            c = b;
            b = rotated;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (index, word) in state.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    out
}

// ---------------------------------------------------------------------------
// 招募 / 副神卡 / 结算 / 领奖 / 扫荡
// ---------------------------------------------------------------------------

/// /tower/recruit —— 第二轮（或 giveUp）结束招募回到 STANDBY；每轮都刷新候选。
///
/// 轮次计数用 `detailConst.charRecruitTimes`（battleFinish 成功后置为 2 并递减）。
pub fn recruit(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_id: &str,
    give_up: bool,
    now: i64,
    seed: u64,
) -> Result<(), RuleError> {
    let mut root = read_tower(state);
    require_state(&root, "RECRUIT")?;
    let rounds = at_i64(&root["current"]["halftime"], "count");
    if rounds > 1 {
        root["current"]["halftime"]["count"] = json!(rounds - 1);
    } else {
        root["current"]["halftime"]["count"] = json!(0);
        root["current"]["status"]["state"] = json!("STANDBY");
    }
    let mut recruited_profession: Option<String> = None;
    if !give_up {
        let chars = state.get(&["troop", "chars"]).unwrap_or_else(|| json!({}));
        let found = chars.as_object().and_then(|map| {
            map.iter()
                .find(|(_, value)| value.get("charId").and_then(Value::as_str) == Some(char_id))
                .map(|(inst, value)| (inst.clone(), value.clone()))
        });
        if let Some((inst, char)) = found {
            let slot = root["current"]["cards"]
                .as_object()
                .map(|cards| cards.len() + 2)
                .unwrap_or(2);
            let card = char_card_from(&char, &inst, None, None);
            if let Some(cards) = root["current"]["cards"].as_object_mut() {
                cards.insert(slot.to_string(), Value::Object(card));
            }
            recruited_profession = char_profession(package, char_id);
        }
    }
    let candidate = build_recruit_candidate(state, package, &root["current"]["cards"], seed);
    root["current"]["halftime"]["candidate"] = candidate;
    let tower_history = root["outer"]["towers"].clone();
    ensure_season_missions(package, &mut root["season"], &tower_history, now);
    if let Some(profession) = recruited_profession.as_deref() {
        advance_recruit_mission(package, &mut root["season"], profession);
    }
    store_tower(state, root)?;
    Ok(())
}

/// /tower/chooseSubGodCard —— 写副神卡、回到 STANDBY，并记录神卡-副卡组合。
pub fn choose_sub_god_card(
    state: &mut PlayerState,
    package: Option<&Package>,
    sub_god_card_id: &str,
) -> Result<(), RuleError> {
    let mut root = read_tower(state);
    require_state(&root, "SUB_GOD_CARD_RECRUIT")?;
    if !sub_card_known(package, sub_god_card_id) {
        return Err(RuleError::bad_request(format!(
            "未知副神卡：{sub_god_card_id}"
        )));
    }
    let god_card = at_str(&root["current"]["godCard"], "id").to_string();
    root["current"]["status"]["state"] = json!("STANDBY");
    root["current"]["godCard"]["subGodCardId"] = json!(sub_god_card_id);
    root["current"]["halftime"]["count"] = json!(0);
    if !god_card.is_empty() {
        let picked = &mut root["outer"]["pickedGodCard"];
        if let Some(map) = picked.as_object_mut() {
            let entry = map.entry(god_card).or_insert_with(|| json!([]));
            let already = entry
                .as_array()
                .map(|list| {
                    list.iter()
                        .any(|value| value.as_str() == Some(sub_god_card_id))
                })
                .unwrap_or(false);
            if !already {
                let mut list = entry.as_array().cloned().unwrap_or_default();
                list.push(json!(sub_god_card_id));
                *entry = Value::Array(list);
            }
        }
    }
    store_tower(state, root)?;
    Ok(())
}

/// /tower/settleGame —— 按已通关层发首通奖，写进度/赛季，随后清空对局。
pub fn settle_game(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> Result<TowerSettleOutcome, RuleError> {
    let mut root = read_tower(state);
    ensure_period(package, &mut root, now);
    let tower = at_str(&root["current"]["status"], "tower").to_string();
    let is_hard = at_bool(&root["current"]["status"], "isHard");
    let god_card = at_str(&root["current"]["godCard"], "id").to_string();
    let layer = root["current"]["layer"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let total_layers = layer.len() as i64;
    let mut passed_layers = Vec::new();
    for (index, entry) in layer.iter().enumerate() {
        if at_i64(entry, "pass") != 1 {
            continue;
        }
        let level_id = at_str(entry, "id");
        let sort = level_sort(package, level_id);
        passed_layers.push(if sort >= 1 { sort } else { index as i64 + 1 });
    }
    passed_layers.sort_unstable();
    passed_layers.dedup();
    let cleared = passed_layers.len() as i64;
    let mut outcome = TowerSettleOutcome {
        cleared_layers: cleared,
        granted: Vec::new(),
    };
    let assisted = ext_get(state, &["tower", ASSIST_USED])
        .and_then(|value| value.as_bool())
        .unwrap_or(true);
    if !tower.is_empty() && cleared > 0 {
        // 周期清理记录（8 档 token，不计入奖励周期可入库额度）
        let mut rec = outer_tower_record(&mut root, &tower);
        let granted = claim_layer_rewards(package, &mut rec, &passed_layers, is_hard);
        // 普通/应急进度分开记：应急模式通关不抬高普通 best（与官服一致）。
        if is_hard {
            rec["hardBest"] = json!(at_i64(&rec, "hardBest").max(cleared));
        } else {
            rec["best"] = json!(at_i64(&rec, "best").max(cleared));
        }
        let full_clear = total_layers > 0 && cleared >= total_layers;
        if full_clear && !is_hard {
            rec["unlockHard"] = json!(true);
        }
        if let Some(slot) = outer_towers_mut(&mut root).get_mut(&tower) {
            *slot = rec;
        }
        if !assisted {
            let detail = detail_const(package);
            let mode = if is_hard { "hardBest" } else { "best" };
            let path = ["tower", NO_ASSIST_RECORDS, tower.as_str(), mode];
            let previous = ext_get(state, &path)
                .and_then(|value| value.as_i64())
                .unwrap_or(0);
            let no_assist_best = previous.max(cleared);
            ext_set(state, &path, json!(no_assist_best))?;
            let open_layer = if is_hard {
                detail.sweep_open_hard
            } else {
                detail.sweep_open_normal
            };
            if now >= detail.sweep_start && no_assist_best >= open_layer {
                let field = if is_hard { "canSweepHard" } else { "canSweep" };
                root["outer"]["towers"][&tower][field] = json!(true);
            }
        }
        if full_clear && is_training_tower(package, &tower) {
            root["outer"]["training"][&tower] = json!(1);
        }
        let season = current_season(package, now);
        if full_clear {
            root["outer"]["hasTowerPass"] = json!(1);
            if let Some(info) = season.as_ref() {
                let tower_history = root["outer"]["towers"].clone();
                ensure_season_missions(package, &mut root["season"], &tower_history, now);
                if !god_card.is_empty() && at_str(&root["season"], "id") == info.id {
                    push_unique(
                        &mut root["season"]["passWithGodCard"][&god_card],
                        tower.as_str(),
                    );
                }
            }
        }
        // 编队记忆（赛季开始后，按神卡覆盖/追加）
        let squad = root["outer"]["squad"].clone();
        if !god_card.is_empty()
            && squad
                .as_array()
                .map(|list| !list.is_empty())
                .unwrap_or(false)
            && now >= detail_const(package).squad_mem_start
        {
            if let Some(info) = season.as_ref() {
                let tower_history = root["outer"]["towers"].clone();
                ensure_season_missions(package, &mut root["season"], &tower_history, now);
                if at_str(&root["season"], "id") == info.id {
                    let slots = &mut root["season"]["slots"];
                    if let Some(map) = slots.as_object_mut() {
                        let entry = map.entry(tower.clone()).or_insert_with(|| json!([]));
                        let mut list = entry.as_array().cloned().unwrap_or_default();
                        list.retain(|slot| at_str(slot, "godCardId") != god_card);
                        list.push(json!({ "godCardId": god_card, "squad": squad }));
                        *entry = Value::Array(list);
                    }
                }
            }
        }
        // 赛季任务推进（结算类模板）
        let tower_history = root["outer"]["towers"].clone();
        ensure_season_missions(package, &mut root["season"], &tower_history, now);
        let profiles = squad_profiles(state, package, &root["outer"]["squad"]);
        let context = SettleContext {
            god_card: god_card.clone(),
            tower: tower.clone(),
            cleared,
            total: total_layers,
            profiles,
        };
        advance_settle_missions(package, &mut root["season"], &context);
        for item in &granted {
            grant(state, now, &item.id, &item.ty, item.count)?;
        }
        outcome.granted = granted;
    }
    // 任务酬劳统计入库（受当期奖励周期剩余可入库数限制，超出部分作废；prts.wiki 保全派驻）。
    let mut tally_granted = settle_tally(state, package, &mut root, now)?;
    outcome.granted.append(&mut tally_granted);
    let _ = ext_remove(state, &["tower", ASSIST_USED]);
    // 无论成败都清空对局（参考实现语义：layer/cards/godCard/halftime/trap 全空）。
    root["current"] = empty_current();
    store_tower(state, root)?;
    Ok(outcome)
}

/// /tower/layerReward —— 显式领取层首通奖（只允许已通关层或历史 best 之内的层）。
pub fn layer_reward(
    state: &mut PlayerState,
    package: Option<&Package>,
    tower: Option<&str>,
    layers: Option<&Value>,
    now: i64,
) -> Result<Vec<GrantedItem>, RuleError> {
    let mut root = read_tower(state);
    ensure_period(package, &mut root, now);
    let run_tower = at_str(&root["current"]["status"], "tower").to_string();
    let tower_id = tower
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(run_tower.as_str())
        .to_string();
    if tower_id.is_empty() {
        return Ok(Vec::new());
    }
    let is_hard = run_tower == tower_id && at_bool(&root["current"]["status"], "isHard");
    let mut wanted = normalize_layers(package, layers);
    if wanted.is_empty() {
        let run_layer = root["current"]["layer"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for (index, entry) in run_layer.iter().enumerate() {
            if at_i64(entry, "pass") != 1 {
                continue;
            }
            let sort = level_sort(package, at_str(entry, "id"));
            wanted.push(if sort >= 1 { sort } else { index as i64 + 1 });
        }
        wanted.sort_unstable();
        wanted.dedup();
    }
    if wanted.is_empty()
        && current_season(package, now)
            .is_some_and(|season| season.replicated_towers.iter().any(|id| id == &tower_id))
    {
        let historical_best = at_i64(&root["outer"]["towers"][&tower_id], "best");
        wanted.extend(1..=historical_best.max(0));
    }
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    // 只允许「本局已 pass 层」或「历史 best 之内的层」，避免参考实现 R2（任意塔任意层白领）。
    let mut allowed: Vec<i64> = wanted.clone();
    let best = at_i64(&root["outer"]["towers"][&tower_id], "best");
    allowed.retain(|sort| *sort <= best);
    if run_tower == tower_id {
        let run_layer = root["current"]["layer"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for (index, entry) in run_layer.iter().enumerate() {
            if at_i64(entry, "pass") != 1 {
                continue;
            }
            let sort = level_sort(package, at_str(entry, "id"));
            let sort = if sort >= 1 { sort } else { index as i64 + 1 };
            if wanted.contains(&sort) && !allowed.contains(&sort) {
                allowed.push(sort);
            }
        }
    }
    if allowed.is_empty() {
        return Ok(Vec::new());
    }
    allowed.sort_unstable();
    allowed.dedup();
    let mut rec = outer_tower_record(&mut root, &tower_id);
    let granted = claim_layer_rewards(package, &mut rec, &allowed, is_hard);
    if let Some(slot) = outer_towers_mut(&mut root).get_mut(&tower_id) {
        *slot = rec;
    }
    for item in &granted {
        grant(state, now, &item.id, &item.ty, item.count)?;
    }
    store_tower(state, root)?;
    Ok(granted)
}

/// /tower/seasonMissonsAward —— 领取已达标的赛季任务奖励（客户端拼写是 Missons）。
pub fn season_mission_award(
    state: &mut PlayerState,
    package: Option<&Package>,
    mission_ids: Option<&[String]>,
    now: i64,
) -> Result<Vec<GrantedItem>, RuleError> {
    let mut root = read_tower(state);
    ensure_period(package, &mut root, now);
    let tower_history = root["outer"]["towers"].clone();
    ensure_season_missions(package, &mut root["season"], &tower_history, now);
    let wanted: Vec<String> = match mission_ids {
        Some(ids) if !ids.is_empty() => ids.to_vec(),
        _ => missions_of(&root["season"]),
    };
    let mut granted = Vec::new();
    for mission_id in wanted {
        let entry = &root["season"]["missions"][&mission_id];
        if !entry.is_object() || at_bool(entry, "hasRecv") {
            continue;
        }
        let value = at_i64(entry, "value");
        let target = at_i64(entry, "target").max(1);
        if value < target {
            continue;
        }
        let Some(def) = mission_def(package, &mission_id) else {
            continue;
        };
        root["season"]["missions"][&mission_id]["hasRecv"] = json!(true);
        granted.extend(def.rewards.iter().cloned());
    }
    for item in &granted {
        grant(state, now, &item.id, &item.ty, item.count)?;
    }
    store_tower(state, root)?;
    Ok(granted)
}

/// /tower/sweepGame —— 按无助战纪录跳过对应层数并立即结算。
pub fn sweep_game(
    state: &mut PlayerState,
    package: Option<&Package>,
    tower: Option<&str>,
    is_hard: Option<bool>,
    item_id: Option<&str>,
    inst_ids: &[i64],
    now: i64,
) -> Result<TowerSweepOutcome, RuleError> {
    let mut root = read_tower(state);
    ensure_period(package, &mut root, now);
    let run_tower = at_str(&root["current"]["status"], "tower").to_string();
    let tower_id = tower
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(run_tower.as_str())
        .to_string();
    let hard = is_hard.unwrap_or(false);
    if tower_id.is_empty() {
        return Ok(TowerSweepOutcome::default());
    }
    let Some(season) = current_season(package, now) else {
        return Ok(TowerSweepOutcome::default());
    };
    if !season.towers.iter().any(|id| id == &tower_id) {
        return Ok(TowerSweepOutcome::default());
    }
    let rec = root["outer"]["towers"][&tower_id].clone();
    if !rec.is_object() {
        return Ok(TowerSweepOutcome::default());
    }
    let unlocked = if hard {
        at_bool(&rec, "canSweepHard")
    } else {
        at_bool(&rec, "canSweep")
    };
    if !unlocked {
        return Ok(TowerSweepOutcome::default());
    }
    let detail = detail_const(package);
    if now < detail.sweep_start {
        return Ok(TowerSweepOutcome::default());
    }
    let best_field = if hard { "hardBest" } else { "best" };
    let best = at_i64(&rec, best_field).max(0);
    let open_layer = if hard {
        detail.sweep_open_hard
    } else {
        detail.sweep_open_normal
    };
    let no_assist_best = ext_get(
        state,
        &["tower", NO_ASSIST_RECORDS, tower_id.as_str(), best_field],
    )
    .and_then(|value| value.as_i64())
    .unwrap_or_else(|| if unlocked { best } else { 0 });
    if best < open_layer || no_assist_best < open_layer {
        return Ok(TowerSweepOutcome::default());
    }
    let cost = detail.sweep_cost.max(0);
    if item_id.map(str::trim) != Some(SWEEP_ITEM) || inst_ids.len() != cost as usize {
        return Ok(TowerSweepOutcome::default());
    }
    let item_type = package
        .and_then(|pkg| crate::item::item_type_name(pkg, SWEEP_ITEM))
        .unwrap_or_else(|| "EXTERMINATION_AGENT".to_string());
    if item_type != "EXTERMINATION_AGENT" || inst_ids.iter().any(|inst| *inst <= 0) {
        return Ok(TowerSweepOutcome::default());
    }
    let mut instance_costs = BTreeMap::new();
    for inst_id in inst_ids {
        *instance_costs.entry(*inst_id).or_insert(0i64) += 1;
    }
    let item_name = package
        .and_then(|pkg| pkg.record("item_table", "Items", SWEEP_ITEM))
        .and_then(|record| record.str("Name"))
        .unwrap_or("常态事务代理卡");
    for (inst_id, count) in &instance_costs {
        let inst = inst_id.to_string();
        let held = state
            .get_i64(&["consumable", SWEEP_ITEM, inst.as_str(), "count"])
            .unwrap_or(0);
        let expires = state
            .get_i64(&["consumable", SWEEP_ITEM, inst.as_str(), "ts"])
            .unwrap_or(-1);
        if held < *count || (expires > 0 && expires <= now) {
            return Ok(TowerSweepOutcome::default());
        }
    }
    for (inst_id, count) in instance_costs {
        let inst = inst_id.to_string();
        deduct(state, &item_type, item_name, SWEEP_ITEM, Some(&inst), count)?;
    }
    let low_before = state.inventory_count(&detail.lower_item);
    let high_before = state.inventory_count(&detail.higher_item);
    // 代理卡（常态事务）：跳过作战并立即结算相应报酬，受当期可入库额度限制。
    let skipped = sweep_tally(package, &mut root, &tower_id, hard, best);
    let level_count = tower_levels(package, &tower_id, hard).len() as i64;
    let layers: Vec<i64> = (1..=best.min(level_count)).collect();
    let mut rec = outer_tower_record(&mut root, &tower_id);
    let granted = claim_layer_rewards(package, &mut rec, &layers, hard);
    if let Some(slot) = outer_towers_mut(&mut root).get_mut(&tower_id) {
        *slot = rec;
    }
    for item in granted.iter().chain(skipped.iter()) {
        grant(state, now, &item.id, &item.ty, item.count)?;
    }
    store_tower(state, root)?;
    let low_after = state.inventory_count(&detail.lower_item);
    let high_after = state.inventory_count(&detail.higher_item);
    Ok(TowerSweepOutcome {
        ok: true,
        reward: SweepReward {
            low_from: low_before,
            low_to: low_after,
            high_from: high_before,
            high_to: high_after,
        },
        tower: tower_id,
        is_hard: hard,
        best,
    })
}

// ---------------------------------------------------------------------------
// 内部：层奖励 / 赛季任务 / 招募候选
// ---------------------------------------------------------------------------

/// 领取给定层号的「周期清理记录」奖励：写 `outer.towers[tower].reward[]` 幂等标记，返回实发物品。
///
/// 与参考实现的差异（切片 106）：参考实现按库存 60/24 封顶，但 prts.wiki 明确
/// 「周期清理记录奖励……不计入当前周期奖励报酬计数」，因此这里不再封顶；
/// 幂等标记在派驻周期刷新时由 [`ensure_period`] 清空，可重新挑战并重新获得。
fn claim_layer_rewards(
    package: Option<&Package>,
    rec: &mut Value,
    layers: &[i64],
    is_hard: bool,
) -> Vec<GrantedItem> {
    let detail = detail_const(package);
    let mut claimed: Vec<i64> = rec
        .get("reward")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let mut low = 0i64;
    let mut high = 0i64;
    for sort in layers {
        if *sort <= 0 || claimed.contains(sort) {
            continue;
        }
        let Some((row_low, row_high)) = layer_reward_row(package, *sort, is_hard) else {
            continue;
        };
        claimed.push(*sort);
        low += row_low;
        high += row_high;
    }
    claimed.sort_unstable();
    claimed.dedup();
    rec["reward"] = json!(claimed);
    let mut granted = Vec::new();
    if low > 0 {
        granted.push(GrantedItem {
            id: detail.lower_item.clone(),
            count: low,
            ty: "MATERIAL".to_string(),
        });
    }
    if high > 0 {
        granted.push(GrantedItem {
            id: detail.higher_item.clone(),
            count: high,
            ty: "MATERIAL".to_string(),
        });
    }
    granted
}

/// `outer.towers[towerId]` 的记录（不存在则建，字段对齐官服形状）。
fn outer_tower_record(root: &mut Value, tower: &str) -> Value {
    let store = outer_towers_mut(root);
    let entry = store
        .entry(tower.to_string())
        .or_insert_with(|| json!({ "best": 0, "reward": [] }));
    if !entry.get("reward").map(Value::is_array).unwrap_or(false) {
        entry["reward"] = json!([]);
    }
    entry.clone()
}

fn outer_towers_mut(root: &mut Value) -> &mut Map<String, Value> {
    if !root["outer"]["towers"].is_object() {
        root["outer"]["towers"] = json!({});
    }
    root["outer"]["towers"]
        .as_object_mut()
        .expect("outer.towers object")
}

/// `layers` 归一化：数字直接用；字符串先按关卡表查层号，退化为可解析数字；>=1 去重升序。
fn normalize_layers(package: Option<&Package>, layers: Option<&Value>) -> Vec<i64> {
    let Some(list) = layers.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for value in list {
        let sort = match value {
            Value::Number(number) => number.as_i64().unwrap_or(0),
            Value::String(text) => {
                let by_level = level_sort(package, text);
                if by_level >= 1 {
                    by_level
                } else {
                    text.trim().parse::<i64>().unwrap_or(0)
                }
            }
            _ => 0,
        };
        if sort >= 1 {
            out.push(sort);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// 按当前派驻周期重建任务，并把复刻区域的历史通关投影进对应任务。
fn ensure_season_missions(
    package: Option<&Package>,
    season: &mut Value,
    tower_history: &Value,
    now: i64,
) {
    if let Some(info) = current_season(package, now) {
        if at_str(season, "id") != info.id {
            season["id"] = json!(info.id);
            season["finishTs"] = json!(info.end);
            season["missions"] = json!({});
            season["passWithGodCard"] = json!({});
            season["slots"] = json!({});
        }
    }
    let season_id = at_str(season, "id").to_string();
    if season_id.is_empty() {
        return;
    }
    if !season["missions"].is_object() {
        season["missions"] = json!({});
    }
    let ids = mission_ids_of_group(package, &season_id);
    for mission_id in ids {
        let Some(def) = mission_def(package, &mission_id) else {
            continue;
        };
        let target = mission_target(&def);
        let entry = &mut season["missions"][&mission_id];
        if !entry.is_object() {
            *entry = json!({ "value": 0, "target": target, "hasRecv": false });
        } else {
            if at_i64(entry, "target") <= 0 {
                entry["target"] = json!(target);
            }
            if !entry.get("value").map(Value::is_number).unwrap_or(false) {
                entry["value"] = json!(0);
            }
            if !entry.get("hasRecv").map(Value::is_boolean).unwrap_or(false) {
                entry["hasRecv"] = json!(false);
            }
        }
    }
    if let Some(info) = current_season(package, now) {
        for mission_id in mission_ids_of_group(package, &season_id) {
            let Some(def) = mission_def(package, &mission_id) else {
                continue;
            };
            if def.template != "TowerSettlePass" {
                continue;
            }
            let tower_id = def.param.get(1).map(String::as_str).unwrap_or("");
            if !info.replicated_towers.iter().any(|tower| tower == tower_id) {
                continue;
            }
            let total = tower_levels(package, tower_id, false).len() as i64;
            let best = at_i64(&tower_history[tower_id], "best");
            if total > 0 && best >= total {
                season["missions"][&mission_id]["value"] =
                    json!(at_i64(&season["missions"][&mission_id], "target").max(1));
            }
        }
    }
}

fn missions_of(season: &Value) -> Vec<String> {
    season
        .get("missions")
        .and_then(Value::as_object)
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default()
}

fn push_unique(target: &mut Value, value: &str) {
    if !target.is_array() {
        *target = json!([]);
    }
    let already = target
        .as_array()
        .map(|list| list.iter().any(|entry| entry.as_str() == Some(value)))
        .unwrap_or(false);
    if !already {
        if let Some(list) = target.as_array_mut() {
            list.push(json!(value));
        }
    }
}

/// 结算上下文：神卡 / 塔 / 层数 / 编队画像（职业 + 势力 id）。
struct SettleContext {
    god_card: String,
    tower: String,
    cleared: i64,
    total: i64,
    profiles: Vec<(String, Vec<String>)>,
}

/// 结算类任务模板推进（recruit 只管 TowerRecruit，见 [`advance_recruit_mission`]）。
fn advance_settle_missions(package: Option<&Package>, season: &mut Value, context: &SettleContext) {
    let full_clear = context.total > 0 && context.cleared >= context.total;
    for mission_id in missions_of(season) {
        let Some(def) = mission_def(package, &mission_id) else {
            continue;
        };
        let param = |index: usize| def.param.get(index).map(String::as_str).unwrap_or("");
        let current = at_i64(&season["missions"][&mission_id], "value");
        let target = at_i64(&season["missions"][&mission_id], "target").max(1);
        let next = match def.template.as_str() {
            "TowerCardPassLayer" => {
                if !context.god_card.is_empty() && param(1) == context.god_card {
                    let threshold = param(2).parse::<i64>().unwrap_or(i64::MAX);
                    Some(if context.cleared >= threshold { 1 } else { 0 })
                } else {
                    None
                }
            }
            "TowerCardChallenge" => {
                if full_clear
                    && !context.god_card.is_empty()
                    && param(1) == context.god_card
                    && param(2) == context.tower
                {
                    Some(1)
                } else {
                    None
                }
            }
            "TowerCardSquad" => {
                if full_clear && !context.god_card.is_empty() && param(1) == context.god_card {
                    let need = param(2).parse::<i64>().unwrap_or(1).max(1);
                    let power = param(3);
                    let hits = context
                        .profiles
                        .iter()
                        .filter(|(_, powers)| powers.iter().any(|id| id == power))
                        .count() as i64;
                    Some(if hits >= need { 1 } else { 0 })
                } else {
                    None
                }
            }
            "TowerCardSquadWithProfession" => {
                if full_clear && !context.god_card.is_empty() && param(1) == context.god_card {
                    let need = param(2).parse::<i64>().unwrap_or(1).max(1);
                    let wanted: Vec<&str> = param(3).split('^').collect();
                    let hits = context
                        .profiles
                        .iter()
                        .filter(|(profession, _)| wanted.contains(&profession.as_str()))
                        .count() as i64;
                    Some(if hits >= need { 1 } else { 0 })
                } else {
                    None
                }
            }
            "TowerSettlePass" => {
                if full_clear && param(1) == context.tower {
                    Some(1)
                } else {
                    None
                }
            }
            "TowerSettleLayer" => {
                let threshold = param(2).parse::<i64>().unwrap_or(1).max(1);
                if context.cleared >= threshold {
                    Some((current + 1).min(target))
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(next) = next {
            if next != current {
                season["missions"][&mission_id]["value"] = json!(next);
            }
        }
    }
}

/// 招募类任务推进：TowerRecruit 按职业 +1（封顶 target）。
fn advance_recruit_mission(package: Option<&Package>, season: &mut Value, profession: &str) {
    for mission_id in missions_of(season) {
        let Some(def) = mission_def(package, &mission_id) else {
            continue;
        };
        if def.template != "TowerRecruit" {
            continue;
        }
        let wanted = def.param.get(2).map(String::as_str).unwrap_or("");
        if wanted != profession {
            continue;
        }
        let current = at_i64(&season["missions"][&mission_id], "value");
        let target = at_i64(&season["missions"][&mission_id], "target").max(1);
        if current >= target {
            continue;
        }
        season["missions"][&mission_id]["value"] = json!((current + 1).min(target));
    }
}

/// 招募候选：未上阵干员里按 instId 升序后取 `charRecruitChoiceCount`（默认 5）个。
fn build_recruit_candidate(
    state: &mut PlayerState,
    package: Option<&Package>,
    cards: &Value,
    seed: u64,
) -> Value {
    let mut used: Vec<String> = cards
        .as_object()
        .map(|map| {
            map.values()
                .filter_map(|card| card.get("charId").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    used.sort();
    used.dedup();
    let chars = state.get(&["troop", "chars"]).unwrap_or_else(|| json!({}));
    let mut pool: Vec<(i64, String, Value)> = Vec::new();
    if let Some(map) = chars.as_object() {
        for (inst, char) in map {
            let Some(inst_id) = inst.parse::<i64>().ok() else {
                continue;
            };
            let Some(char_id) = char.get("charId").and_then(Value::as_str) else {
                continue;
            };
            if used.iter().any(|id| id == char_id) {
                continue;
            }
            let card = char_card_from(char, inst, None, None);
            pool.push((inst_id, char_id.to_string(), Value::Object(card)));
        }
    }
    pool.sort_by_key(|entry| entry.0);
    // 同一 charId 只留一个实例（参考实现的 available 列表是干员维度）。
    let mut seen = Vec::new();
    pool.retain(|(_, char_id, _)| {
        if seen.iter().any(|id| id == char_id) {
            false
        } else {
            seen.push(char_id.clone());
            true
        }
    });
    let choice = detail_const(package).recruit_choice.max(1) as usize;
    let take = choice.min(pool.len());
    let mut rng = Rng::new(seed);
    let mut picked: Vec<usize> = Vec::with_capacity(take);
    while picked.len() < take {
        let index = rng.below(pool.len());
        if !picked.contains(&index) {
            picked.push(index);
        }
    }
    Value::Array(
        picked
            .into_iter()
            .map(|index| pool[index].2.clone())
            .collect(),
    )
}

/// 编队画像：每名干员的（职业, 势力 id 列表），用于 TowerCardSquad* 任务判定。
fn squad_profiles(
    state: &mut PlayerState,
    package: Option<&Package>,
    squad: &Value,
) -> Vec<(String, Vec<String>)> {
    let chars = state.get(&["troop", "chars"]).unwrap_or_else(|| json!({}));
    let mut out = Vec::new();
    let Some(list) = squad.as_array() else {
        return out;
    };
    for entry in list {
        let inst = at_i64(entry, "charInstId").to_string();
        let Some(char_id) = chars
            .get(&inst)
            .and_then(|char| char.get("charId"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        out.push((
            char_profession(package, char_id).unwrap_or_default(),
            char_power_ids(package, char_id),
        ));
    }
    out
}
