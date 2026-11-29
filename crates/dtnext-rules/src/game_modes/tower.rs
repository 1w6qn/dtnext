//! 保全派驻对局状态机与内容包。`roster` 管理编队和临时增调，`rewards` 管理周期、记录和结算。

mod rewards;
mod roster;

use rewards::{advance_battle_missions, advance_recruit_mission, ensure_period};
pub use rewards::{layer_reward, refresh_period, season_mission_award, settle_game, sweep_game};
use roster::{begin_halftime, refresh_owned_cards};
pub use roster::{init_card, recruit};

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
    pub current_tmpl: Option<String>,
    pub tmpl: Option<Value>,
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
    unlock_stage: String,
    unlock_modules: usize,
    init_char_count: i64,
    subcard_stage: i64,
    record_no_reset_start: i64,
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
            unlock_stage: "main_01-05".to_string(),
            unlock_modules: 1,
            init_char_count: 20,
            subcard_stage: 4,
            record_no_reset_start: 1_776_283_200,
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
    if let Some(stage) = detail.str("UnlockLevelId") {
        out.unlock_stage = stage.to_string();
    }
    if let Some(count) = detail.i64("UnlockModuleNumRequirement") {
        out.unlock_modules = count.max(0) as usize;
    }
    if let Some(count) = detail.i64("InitCharCount") {
        out.init_char_count = count.max(1);
    }
    if let Some(stage) = detail.i64("SubcardStageSort") {
        out.subcard_stage = stage;
    }
    if let Some(ts) = detail.i64("RecordNoResetStartTime") {
        out.record_no_reset_start = ts;
    }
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

fn tactical_profession(buff: Record<'_>) -> Option<&'static str> {
    // Tactical buffs use the client's bit flags, not the merged content enum's ordinals.
    match buff.i64("Profession")? {
        0x001 => Some("WARRIOR"),
        0x002 => Some("SNIPER"),
        0x004 => Some("TANK"),
        0x008 => Some("MEDIC"),
        0x010 => Some("SUPPORT"),
        0x020 => Some("CASTER"),
        0x040 => Some("SPECIAL"),
        0x200 => Some("PIONEER"),
        _ => None,
    }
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

fn is_training_tower(package: Option<&Package>, tower_id: &str) -> bool {
    // TRAINING 是 FlatBuffer 枚举的默认值，零值字段可以省略。
    tower_record(package, tower_id).is_some_and(|record| record.i64("TowerType").unwrap_or(0) == 0)
}

#[derive(Debug, Clone)]
struct SeasonInfo {
    id: String,
    start: i64,
    end: i64,
    towers: Vec<String>,
    replicated_towers: Vec<String>,
    cards: Vec<String>,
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
            cards: list_strings(record, "SeasonCards"),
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

fn empty_halftime() -> Value {
    json!({ "count": 0, "candidate": [], "canGiveUp": false })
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
        "halftime": empty_halftime(),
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

/// Capture only the client-visible unlock flags, not the active run or its rewards.
pub struct UnlockSnapshot(Value);

impl UnlockSnapshot {
    pub fn capture(state: &mut PlayerState) -> Self {
        Self(state.get(&["tower", "outer", "towers"]).unwrap_or_default())
    }

    pub fn after(self, state: &mut PlayerState) -> Vec<Value> {
        let Self(after) = Self::capture(state);
        let Some(towers) = after.as_object() else { return Vec::new() };
        let mut ids: Vec<_> = towers.keys().collect();
        ids.sort_unstable();
        let mut messages = Vec::new();
        for id in ids {
            let before = &self.0[id];
            let after = &towers[id];
            let gained = |field| !at_bool(before, field) && at_bool(after, field);
            if gained("unlockHard") {
                messages.push(json!({"path":"towerHardUnlock","payload":{"towerId":id}}));
            }
            for (field, hard) in [("canSweep", false), ("canSweepHard", true)] {
                if gained(field) {
                    messages.push(json!({"path":"towerSweepUnlock","payload":{"towerId":id,"isHard":hard}}));
                }
            }
        }
        messages
    }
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

/// 以分片序号、时间和操作区分对局随机流。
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

fn tower_unlocked(state: &mut PlayerState, package: &Package, detail: &DetailConst) -> bool {
    let cleared = detail.unlock_stage.is_empty()
        || state
            .get_i64(&["dungeon", "stages", &detail.unlock_stage, "state"])
            .unwrap_or_default()
            >= 2;
    if !cleared || detail.unlock_modules == 0 {
        return cleared;
    }
    let chars = state.get(&["troop", "chars"]).unwrap_or_default();
    let unlocked = chars
        .as_object()
        .into_iter()
        .flat_map(Map::values)
        .filter(|char| {
            let templates = char["tmpl"].as_object().into_iter().flat_map(Map::values);
            std::iter::once(*char).chain(templates).any(|form| {
                form["equip"].as_object().is_some_and(|equip| {
                    equip.iter().any(|(id, item)| {
                        (item["locked"].as_i64() == Some(0)
                            || item["locked"].as_bool() == Some(false))
                            && package
                                .record(UNIEQUIP_TABLE, EQUIP_DICT, id)
                                .and_then(|record| record.i64("Type"))
                                .is_some_and(|kind| kind > 0)
                    })
                })
            })
        });
    unlocked.take(detail.unlock_modules).count() == detail.unlock_modules
}

fn training_completed(root: &Value, tower: &str) -> bool {
    root["outer"]["training"][tower].as_i64().unwrap_or(0) > 0
        || root["outer"]["training"][tower].as_bool() == Some(true)
}

pub fn create_game(
    state: &mut PlayerState,
    package: Option<&Package>,
    tower: &str,
    is_hard: bool,
    now: i64,
) -> Result<bool, RuleError> {
    let mut root = read_tower(state);
    let Some(pkg) = package else {
        return Ok(false);
    };
    let Some(area) = tower_record(package, tower) else {
        return Ok(false);
    };
    let levels = tower_levels(package, tower, is_hard);
    if levels.is_empty() || !tower_unlocked(state, pkg, &detail_const(package)) {
        return Ok(false);
    }
    let training = is_training_tower(package, tower);
    if training {
        if area
            .str("PreTowerId")
            .filter(|id| !id.is_empty())
            .is_some_and(|id| !training_completed(&root, id))
        {
            return Ok(false);
        }
    } else if !current_season(package, now)
        .is_some_and(|season| season.towers.iter().any(|id| id == tower))
        || pkg
            .keys(TOWER_TABLE, TOWERS)
            .into_iter()
            .flatten()
            .any(|id| is_training_tower(package, &id) && !training_completed(&root, &id))
        || (is_hard && !at_bool(&root["outer"]["towers"][tower], "unlockHard"))
    {
        return Ok(false);
    }
    ensure_period(state, package, &mut root, now)?;
    if current_state(&root) != STATE_NONE {
        return Err(RuleError::bad_request("已有进行中的保全派驻对局，请先结算"));
    }
    let layer: Vec<Value> = levels
        .iter()
        .map(|level| json!({ "id": level, "try": 0, "pass": false }))
        .collect();
    let mut current = empty_current();
    {
        let status = current
            .get_mut("status")
            .and_then(Value::as_object_mut)
            .expect("status object");
        status.insert(
            "state".to_string(),
            json!(if training { "STANDBY" } else { "INIT_GOD_CARD" }),
        );
        status.insert("tower".to_string(), json!(tower));
        status.insert("start".to_string(), json!(now));
        status.insert("isHard".to_string(), json!(is_hard));
    }
    current["layer"] = Value::Array(layer);
    root["current"] = current;
    store_tower(state, root)?;
    ext_remove(state, &["tower", PENDING_BATTLE])?;
    ext_set(state, &["tower", RUN_FAILURES], json!(0))?;
    ext_remove(state, &["tower", CURRENT_REWARD])?;
    ext_set(state, &["tower", ASSIST_USED], json!(false))?;
    Ok(true)
}

pub fn init_god_card(
    state: &mut PlayerState,
    package: Option<&Package>,
    god_card_id: &str,
    now: i64,
) -> Result<(), RuleError> {
    let mut root = read_tower(state);
    ensure_period(state, package, &mut root, now)?;
    require_state(&root, "INIT_GOD_CARD")?;
    let tower = at_str(&root["current"]["status"], "tower");
    let area_card = tower_record(package, tower).and_then(|area| area.str("CardId"));
    let in_season = current_season(package, now)
        .is_some_and(|season| season.cards.iter().any(|id| id == god_card_id));
    if package
        .and_then(|pkg| pkg.record(TOWER_TABLE, MAIN_CARDS, god_card_id))
        .is_none()
        || (area_card != Some(god_card_id) && !in_season)
    {
        return Err(RuleError::bad_request(format!(
            "当前区域不可选用定向导能元件：{god_card_id}"
        )));
    }
    root["current"]["status"]["state"] = json!("INIT_BUFF");
    root["current"]["godCard"]["id"] = json!(god_card_id);
    store_tower(state, root)?;
    Ok(())
}

pub fn init_game(
    state: &mut PlayerState,
    package: Option<&Package>,
    strategy: &str,
    tactical: &Value,
    now: i64,
) -> Result<(), RuleError> {
    let mut root = read_tower(state);
    ensure_period(state, package, &mut root, now)?;
    require_state(&root, "INIT_BUFF")?;
    if !matches!(strategy, "NONE" | "OPTIMIZE") {
        return Err(RuleError::bad_request("未知干员调配策略"));
    }
    let pkg = package.ok_or_else(|| RuleError::internal("缺少保全派驻内容包"))?;
    let Some(map) = tactical.as_object() else {
        return Err(RuleError::bad_request(
            "tactical 必须是职业到战术 buff 的对象",
        ));
    };
    let can_use_b = at_i64(&root["outer"], "hasTowerPass") > 0;
    let mut normalized = empty_tactical();
    for id in pkg.keys(TOWER_TABLE, TACTICAL_BUFFS).into_iter().flatten() {
        if let Some(buff) = pkg.record(TOWER_TABLE, TACTICAL_BUFFS, &id) {
            if let Some(key) = tactical_profession(buff) {
                if buff.bool("IsDefaultActive") == Some(true) {
                    normalized[key] = json!(id);
                }
            }
        }
    }
    for (key, value) in map {
        if TACTICAL_KEYS.contains(&key.as_str()) && (value.is_null() || value.as_str() == Some(""))
        {
            continue;
        }
        let buff = value
            .as_str()
            .and_then(|id| pkg.record(TOWER_TABLE, TACTICAL_BUFFS, id));
        if !TACTICAL_KEYS.contains(&key.as_str())
            || !buff.is_some_and(|buff| {
                tactical_profession(buff) == Some(key.as_str())
                    && (can_use_b || buff.bool("IsDefaultActive") == Some(true))
            })
        {
            return Err(RuleError::bad_request(format!(
                "不可用的战术配置：{key}={value}"
            )));
        }
        normalized[key] = value.clone();
    }
    root["current"]["status"]["state"] = json!("INIT_CARD");
    root["current"]["status"]["strategy"] = json!(strategy);
    root["current"]["status"]["tactical"] = normalized.clone();
    root["outer"]["tactical"] = normalized;
    root["outer"]["strategy"] = json!(strategy);
    store_tower(state, root)?;
    Ok(())
}

pub fn battle_start(
    state: &mut PlayerState,
    package: Option<&Package>,
    stage_id: &str,
    battle_id: &str,
    now: i64,
) -> Result<(), RuleError> {
    let mut root = read_tower(state);
    ensure_period(state, package, &mut root, now)?;
    require_state(&root, "STANDBY")?;
    let current = &mut root["current"];
    let coord = at_i64(&current["status"], "coord").max(0) as usize;
    let stage = current["layer"]
        .get(coord)
        .filter(|entry| !layer_passed(entry))
        .map(|entry| at_str(entry, "id").to_owned())
        .ok_or_else(|| RuleError::bad_request("当前没有待作战的保全派驻层"))?;
    if !same_stage(package, &stage, stage_id) {
        return Err(RuleError::bad_request("只能开始当前保全派驻层"));
    }
    let tries = at_i64(&current["layer"][coord], "try");
    current["layer"][coord]["try"] = json!(tries.saturating_add(1));
    refresh_owned_cards(state, current);
    let login_time = login_time_of(state);
    if ext_get(state, &["tower", PENDING_BATTLE]).is_some() {
        mark_failed_attempt(state)?;
    }
    ext_set(
        state,
        &["tower", PENDING_BATTLE],
        json!({
            "stageId": stage, "battleId": battle_id, "loginTime": login_time,
        }),
    )?;
    store_tower(state, root)?;
    Ok(())
}

fn same_stage(package: Option<&Package>, level: &str, supplied: &str) -> bool {
    !level.is_empty()
        && (level == supplied
            || package
                .and_then(|pkg| pkg.record(TOWER_TABLE, LEVELS, level))
                .and_then(|level| level.str("LevelId"))
                == Some(supplied))
}

fn layer_passed(layer: &Value) -> bool {
    at_bool(layer, "pass") || at_i64(layer, "pass") == 1
}

fn mark_failed_attempt(state: &mut PlayerState) -> Result<(), RuleError> {
    let failures = crate::ext::ext_get_i64(state, &["tower", RUN_FAILURES]).unwrap_or(0);
    ext_set(
        state,
        &["tower", RUN_FAILURES],
        json!(failures.saturating_add(1)),
    )?;
    Ok(())
}

pub fn battle_finish(
    state: &mut PlayerState,
    package: Option<&Package>,
    login_time: i64,
    data: &str,
    seed: u64,
    now: i64,
) -> Result<BattleFinishOutcome, RuleError> {
    let pending = ext_get(state, &["tower", PENDING_BATTLE])
        .filter(|pending| !at_str(pending, "battleId").is_empty())
        .ok_or_else(|| RuleError::bad_request("缺少保全派驻战斗凭证"))?;
    let login_time = pending["loginTime"].as_i64().unwrap_or(login_time);
    let Ok(report) = decrypt_battle_data(data, login_time) else {
        return Ok(BattleFinishOutcome {
            decrypt_failed: true,
            ..Default::default()
        });
    };
    let mut root = read_tower(state);
    ensure_period(state, package, &mut root, now)?;
    require_state(&root, "STANDBY")?;
    let coord = at_i64(&root["current"]["status"], "coord").max(0) as usize;
    let layer = root["current"]["layer"]
        .as_array()
        .ok_or_else(|| RuleError::bad_request("当前没有可结算的保全派驻层"))?;
    let stage = layer
        .get(coord)
        .filter(|entry| !layer_passed(entry))
        .map(|entry| at_str(entry, "id").to_owned())
        .ok_or_else(|| RuleError::bad_request("当前没有可结算的保全派驻层"))?;
    let complete_state = report["completeState"]
        .as_i64()
        .ok_or_else(|| RuleError::bad_request("保全派驻战报缺少作战结果"))?;
    if at_str(&pending, "stageId") != stage
        || at_str(&report, "battleId") != at_str(&pending, "battleId")
        || report["stageId"]
            .as_str()
            .is_some_and(|id| !same_stage(package, &stage, id))
        || !(0..=3).contains(&complete_state)
    {
        return Err(RuleError::bad_request("保全派驻战报与当前作战不匹配"));
    }
    let passed = complete_state >= 2 && !at_bool(&report, "isCheat");
    let (low_before, high_before) = current_tally(state, &root);
    let mut outcome = BattleFinishOutcome {
        passed,
        ..Default::default()
    };
    if passed {
        let total = layer.len();
        let prev_cleared = layer[..coord]
            .iter()
            .filter(|entry| layer_passed(entry))
            .count() as i64;
        let tower = at_str(&root["current"]["status"], "tower").to_owned();
        let training = is_training_tower(package, &tower);
        let hard = at_bool(&root["current"]["status"], "isHard");
        let record = &root["outer"]["towers"][&tower];
        let best = at_i64(record, if hard { "hardBest" } else { "best" });
        outcome.is_new_record = !training && prev_cleared + 1 > best;
        if !training {
            outcome.drop = accumulate_level_drops(state, &mut root, package, &stage)?;
        }
        let next = coord + 1;
        let current = &mut root["current"];
        current["layer"][coord]["pass"] = json!(true);
        current["status"]["coord"] = json!(next);
        current["halftime"] = empty_halftime();
        if next == total {
            current["status"]["state"] = json!("END");
            if !training && crate::ext::ext_get_i64(state, &["tower", RUN_FAILURES]) == Some(0) {
                ext_set(state, &["tower", NO_MISTAKE, &tower], json!(1))?;
            }
        } else {
            let detail = detail_const(package);
            let next_id = at_str(&current["layer"][next], "id");
            if level_sort(package, next_id) == detail.subcard_stage {
                current["status"]["state"] = json!("SUB_GOD_CARD_RECRUIT");
                if now < detail.sweep_start {
                    outcome.trap = parse_trap(&report);
                    current["trap"] = json!(outcome
                        .trap
                        .iter()
                        .map(TrapInfo::to_json)
                        .collect::<Vec<_>>());
                }
            } else {
                current["status"]["state"] = json!("RECRUIT");
                begin_halftime(state, package, current, seed);
            }
        }
        if !training {
            advance_battle_missions(package, &mut root, now, prev_cleared);
        }
    } else {
        mark_failed_attempt(state)?;
    }
    let (low_after, high_after) = current_tally(state, &root);
    outcome.reward = SweepReward {
        low_from: low_before,
        low_to: low_after,
        high_from: high_before,
        high_to: high_after,
    };
    ext_remove(state, &["tower", PENDING_BATTLE])?;
    store_tower(state, root)?;
    Ok(outcome)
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

pub fn choose_sub_god_card(
    state: &mut PlayerState,
    package: Option<&Package>,
    sub_god_card_id: &str,
    now: i64,
) -> Result<(), RuleError> {
    let mut root = read_tower(state);
    ensure_period(state, package, &mut root, now)?;
    require_state(&root, "SUB_GOD_CARD_RECRUIT")?;
    let god_card = at_str(&root["current"]["godCard"], "id").to_string();
    let sub_card = package.and_then(|pkg| pkg.record(TOWER_TABLE, SUB_CARDS, sub_god_card_id));
    let main_card = package.and_then(|pkg| pkg.record(TOWER_TABLE, MAIN_CARDS, &god_card));
    if sub_card.and_then(|card| card.str("MainCardId")) != Some(god_card.as_str())
        || !main_card.is_some_and(|card| {
            list_strings(card, "SubCardIds")
                .iter()
                .any(|id| id == sub_god_card_id)
        })
    {
        return Err(RuleError::bad_request(format!(
            "本局不可选用定向导能配件：{sub_god_card_id}"
        )));
    }
    root["current"]["status"]["state"] = json!("STANDBY");
    root["current"]["godCard"]["subGodCardId"] = json!(sub_god_card_id);
    root["current"]["halftime"] = empty_halftime();
    let picked = &mut root["outer"]["pickedGodCard"][&god_card];
    if !picked.is_array() {
        *picked = json!([]);
    }
    let list = picked.as_array_mut().expect("picked card list");
    if !list
        .iter()
        .any(|value| value.as_str() == Some(sub_god_card_id))
    {
        list.push(json!(sub_god_card_id));
    }
    store_tower(state, root)?;
    Ok(())
}
