mod rewards;
mod roster;

use dtnext_rules_core::str_list;
use rewards::{advance_battle_missions, advance_recruit_mission, ensure_period};
pub use rewards::{layer_reward, refresh_period, season_mission_award, settle_game, sweep_game};
use roster::{begin_halftime, refresh_owned_cards};
pub use roster::{init_card, recruit};

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::calendar::{civil_from_days, days_from_civil};
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::reward::{merge_item, RewardDecodeError};
use dtnext_rules_core::tables::{TOWER_TABLE, UNIEQUIP_TABLE};
use dtnext_rules_core::item::{grant, Resource};
use std::collections::BTreeMap;
use std::sync::Arc;
use dtnext_rules_core::report::{decrypt_battle_data, login_time_of};
use crate::ext::{ext_get, ext_remove, ext_set};

const TOWERS: &str = "Towers";
const LEVELS: &str = "Levels";
const MAIN_CARDS: &str = "MainCards";
const SUB_CARDS: &str = "SubCards";
const TACTICAL_BUFFS: &str = "TacticalBuffs";
const SEASON_INFOS: &str = "SeasonInfos";
const MISSION_DATA: &str = "MissionData";
const MISSION_GROUP: &str = "MissionGroup";
const EQUIP_DICT: &str = "EquipDict";

const PENDING_BATTLE: &str = "pending";
const ASSIST_USED: &str = "assistUsed";
const NO_ASSIST_RECORDS: &str = "noAssistRecords";
const CURRENT_REWARD: &str = "currentReward";
const SWEEP_ITEM: &str = "EXTERMINATION_AGENT";

/// 隐藏勋章要求整局无失败，按局统计失败次数，按塔保存无失误记录。
const RUN_FAILURES: &str = "runFailures";
const NO_MISTAKE: &str = "noMistake";

/// 战术配置的 8 个职业键（顺序固定，与客户端 TowerTactical 同名）。
const TACTICAL_KEYS: [&str; 8] = [
    "PIONEER", "WARRIOR", "TANK", "SNIPER", "CASTER", "SUPPORT", "MEDIC", "SPECIAL",
];

const STATE_NONE: &str = "NONE";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TrapInfo {
    pub id: String,
    pub alias: String,
}

#[derive(Debug, Clone, Default)]
pub struct BattleFinishOutcome {
    pub decrypt_failed: bool,
    pub passed: bool,
    pub trap: Vec<TrapInfo>,
    pub is_new_record: bool,
    pub drop: Vec<TallyDrop>,
    pub reward: SweepReward,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TallyDrop {
    pub item_id: String,
    pub before: i64,
    pub after: i64,
    /// 该物品本周期额度是否已计入上限（客户端据此显示「已达上限」）。
    pub max: bool,
}

/// settleGame 结果（响应只有 ts，奖励经 delta 的 inventory 变化体现）。
#[derive(Debug, Clone, Default)]
pub struct TowerSettleOutcome {
    pub cleared_layers: i64,
    pub granted: Vec<GrantedItem>,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
struct RewardChange {
    from: i64,
    to: i64,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct SweepReward {
    low: RewardChange,
    high: RewardChange,
}

impl SweepReward {
    fn between((low, high): (i64, i64), (next_low, next_high): (i64, i64)) -> Self {
        Self {
            low: RewardChange { from: low, to: next_low },
            high: RewardChange { from: high, to: next_high },
        }
    }
}

#[derive(Debug, Clone)]
pub struct TowerSweepOutcome {
    pub reward: SweepReward,
    pub tower: String,
    pub is_hard: bool,
    pub best: i64,
}

#[derive(Clone, Copy)]
struct DetailConst<'a>(Option<Record<'a>>);

fn detail_const(package: Option<&Package>) -> DetailConst<'_> {
    DetailConst(package.and_then(|pkg| pkg.root(TOWER_TABLE))
        .and_then(|root| root.table("DetailConst")))
}

impl<'a> DetailConst<'a> {
    fn number(self, field: &str) -> Option<i64> {
        self.0?.i64(field)
    }

    fn positive(self, field: &str) -> Option<i64> {
        self.number(field).filter(|&n| n > 0)
    }

    fn natural(self, field: &str) -> RuleResult<usize> {
        self.number(field).and_then(|n| n.try_into().ok())
            .ok_or_else(|| RuleError::internal(format!("保全派驻 DetailConst.{field} 缺失或无效")))
    }

    fn count(self, field: &str) -> RuleResult<usize> {
        self.positive(field).and_then(|n| n.try_into().ok())
            .ok_or_else(|| RuleError::internal(format!("保全派驻 DetailConst.{field} 缺少正数")))
    }

    fn text(self, field: &str) -> RuleResult<&'a str> {
        self.0.and_then(|row| row.str(field))
            .ok_or_else(|| RuleError::internal(format!("保全派驻 DetailConst.{field} 缺失")))
    }

    fn sweep_available(self, hard: bool, best: i64, now: i64) -> bool {
        self.positive("SweepStartTime").is_some_and(|ts| now >= ts)
            && self.positive("SweepCostCount").is_some()
            && self.positive(if hard { "SweepOpenDifficultLayer" } else { "SweepOpenOrdinaryLayer" })
                .is_some_and(|minimum| best >= minimum)
    }
}

fn tower_record<'a>(package: Option<&'a Package>, tower_id: &str) -> Option<Record<'a>> {
    package?.record(TOWER_TABLE, TOWERS, tower_id)
}

fn tower_levels(package: Option<&Package>, tower_id: &str, is_hard: bool) -> Vec<String> {
    let record = some_or!(tower_record(package, tower_id), return Vec::new());
    let field = if is_hard { "HardLevels" } else { "Levels" };
    str_list(&record, field)
}

fn level_sort(package: Option<&Package>, level_id: &str) -> RuleResult<i64> {
    package
        .and_then(|pkg| pkg.record(TOWER_TABLE, LEVELS, level_id))
        .and_then(|record| record.i64("LayerNum"))
        .or_internal("保全派驻关卡层数无效")
}

fn tactical_profession<'a>(package: &'a Package, buff: Record<'_>) -> Option<&'a str> {
    dtnext_rules_core::character::profession_from_mask(package, buff.i64("Profession")?)
        .filter(|key| TACTICAL_KEYS.contains(key))
}

fn char_power_ids(package: Option<&Package>, char_id: &str) -> Vec<String> {
    let power = package
        .and_then(|pkg| pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id))
        .and_then(|record| record.table("MainPower"));
    let power = some_or!(power, return Vec::new());
    ["NationId", "GroupId", "TeamId"]
        .iter()
        .filter_map(|field| power.str(field).map(str::to_string))
        .collect()
}

fn is_training_tower(package: Option<&Package>, tower_id: &str) -> bool {
    // TRAINING 是 FlatBuffer 枚举的默认值，零值字段可以省略。
    tower_record(package, tower_id).is_some_and(|record| record.enum_name("TowerType", "enum__Torappu_ClimbTowerTowerType") == Some("TRAINING"))
}

#[derive(Debug, Clone)]
struct SeasonInfo {
    id: String,
    start: i64,
    end: i64,
    towers: Vec<String>,
    replicated_towers: Vec<String>,
    cards: Vec<String>,
    missions: Vec<(String, MissionDef)>,
}

struct TowerSeasons(Vec<Arc<SeasonInfo>>);

fn season_infos(package: &Package) -> TowerSeasons {
    let keys = some_or!(package.keys(TOWER_TABLE, SEASON_INFOS), return TowerSeasons(Vec::new()));
    let mut out = Vec::with_capacity(keys.len());
    for key in keys {
        let record = some_or!(package.record(TOWER_TABLE, SEASON_INFOS, &key), continue);
        let missions = package.record(TOWER_TABLE, MISSION_GROUP, &key)
            .and_then(|group| group.list("MissionIds"));
        let missions = dtnext_data::record::strings(missions)
            .filter_map(|id| {
                let record = package.record(TOWER_TABLE, MISSION_DATA, id)?;
                let def = MissionDef {
                    template: record.str("Template")?.to_owned(),
                    param: str_list(&record, "Param"),
                    rewards: tower_rewards(package, record),
                };
                Some((id.to_owned(), def))
            })
            .collect();
        let Some((start, end)) = record.i64("StartTs").zip(record.i64("EndTs")) else { continue };
        out.push(Arc::new(SeasonInfo {
            id: key,
            start,
            end,
            towers: str_list(&record, "Towers"),
            replicated_towers: str_list(&record, "ReplicatedTowers"),
            cards: str_list(&record, "SeasonCards"),
            missions,
        }));
    }
    TowerSeasons(out)
}

fn current_season(package: Option<&Package>, now: i64) -> Option<Arc<SeasonInfo>> {
    let package = package?;
    let seasons = package.cached_projection(|| season_infos(package));
    seasons.0.iter()
        .find(|season| now >= season.start && now <= season.end)
        .cloned()
}

/// 对局内的临时增调修复还依赖干员等外部分区，只复用未开局时的周期检查。
pub(crate) fn next_idle_check(state: &mut PlayerState, package: &Package, now: i64) -> Option<i64> {
    if state.get_str(&["tower", "current", "status", "state"]).as_deref() != Some(STATE_NONE) {
        return None;
    }
    let seasons = package.cached_projection(|| season_infos(package));
    let detail = detail_const(Some(package));
    let next_period = period_end(period_start(now)).saturating_add(1);
    seasons.0.iter()
        .flat_map(|season| [season.start, season.end.saturating_add(1)])
        .chain([next_period]).chain(detail.positive("SweepStartTime")).chain(detail.positive("RecordNoResetStartTime"))
        .filter(|&ts| ts > now)
        .min()
}

// PRTS「保全派驻」每月 16 日 04:00 刷新额度，四期重置清理记录。layerReward 不占额度，cur 从 0 起算。

const PERIOD_CYCLE_LEN: i64 = 4;
const PERIOD_REFRESH_DAY: i64 = 16;
const PERIOD_REFRESH_HOUR: i64 = 4;
const LOCAL_TZ_OFFSET: i64 = 8 * 3600;

fn period_start(now: i64) -> i64 {
    let local = now + LOCAL_TZ_OFFSET;
    let (mut year, mut month, _) = civil_from_days(local.div_euclid(86_400));
    let mut start =
        days_from_civil(year, month, PERIOD_REFRESH_DAY) * 86_400 + PERIOD_REFRESH_HOUR * 3600;
    if start > local {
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

fn cycles_since(season_start: i64, now: i64) -> i64 {
    let mut index = 0i64;
    let mut start = period_start(now);
    while start > season_start && index < 1_000 {
        index += 1;
        start = period_start(start - 1);
    }
    index
}

struct LevelDrop {
    item_id: String,
    count: i64,
}

fn level_drops(package: Option<&Package>, level_id: &str) -> RuleResult<Vec<LevelDrop>> {
    let package = some_or!(package, return Ok(Vec::new()));
    let level = some_or!(package.record(TOWER_TABLE, LEVELS, level_id), return Ok(Vec::new()));
    let drop_info = some_or!(level.table("DropInfo"), return Ok(Vec::new()));
    let list = some_or!(drop_info.list("DisplayDropInfo"), return Ok(Vec::new()));
    let mut out = Vec::new();
    for index in 0..list.len() {
        let entry = list.table(index).or_internal("保全掉落条目无效")?;
        let value = entry.table("Value").or_internal("保全掉落内容缺失")?;
        let item_id = value.nonempty_str("ItemId").or_internal("保全掉落物品编号无效")?.to_owned();
        let count = value.require_i64("MinCount")?;
        RuleError::internal_if(count<0 || Some(count)!=value.i64("MaxCount"),
            "保全奖励只列数量区间，不能由上下限推断分布")?;
        out.push(LevelDrop { item_id, count });
    }
    Ok(out)
}

/// 任务酬劳统计保存在 dnExt，旧的客户端分区值只用于一次性迁入。
fn current_tally(state: &mut PlayerState, root: &Value) -> (i64, i64) {
    if let Some(tally) = state.object_row(&["dnExt", "tower", CURRENT_REWARD]) {
        return (tally.get_i64_or_zero("low").max(0), tally.get_i64_or_zero("high").max(0));
    }
    let tally = &root["current"]["reward"];
    (at_i64(tally, "low").max(0), at_i64(tally, "high").max(0))
}

struct RewardQuota<'a> {
    id: &'a str,
    used: i64,
    room: i64,
    pending: i64,
}

struct PeriodTally<'a> {
    low: RewardQuota<'a>,
    high: RewardQuota<'a>,
}

impl<'a> PeriodTally<'a> {
    fn new(detail: DetailConst<'a>, root: &Value, (low, high): (i64, i64)) -> RuleResult<Self> {
        let items = &root["season"]["period"]["items"];
        let quota = |id: &'a str, limit: i64, pending| {
            let used = at_i64(items, id).max(0);
            RewardQuota {
                id,
                used,
                room: limit.saturating_sub(used).max(0),
                pending,
            }
        };
        let configured = |id_key, limit_key, pending| -> RuleResult<RewardQuota<'a>> {
            let id = detail.text(id_key)?;
            let limit = detail.number(limit_key).filter(|&n| n >= 0)
                .ok_or_else(|| RuleError::internal(format!("保全派驻 DetailConst.{limit_key} 缺失或无效")))?;
            RuleError::internal_if(id.is_empty(), "保全派驻酬劳物品配置为空")?;
            Ok(quota(id, limit, pending))
        };
        let low = configured("LowerItemId", "LowerItemLimit", low)?;
        let high = configured("HigherItemId", "HigherItemLimit", high)?;
        RuleError::internal_if(low.id == high.id, "保全派驻两档酬劳物品相同")?;
        Ok(Self { low, high })
    }

    fn add_drop(&mut self, entry: LevelDrop) -> Option<TallyDrop> {
        let quota = if entry.item_id == self.low.id {
            &mut self.low
        } else if entry.item_id == self.high.id {
            &mut self.high
        } else {
            return None;
        };
        let before = quota.pending;
        quota.pending = before.saturating_add(entry.count).min(quota.room);
        Some(TallyDrop {
            item_id: entry.item_id,
            before,
            after: quota.pending,
            max: quota.pending >= quota.room,
        })
    }

    fn deposit(self, root: &mut Value) -> Vec<GrantedItem> {
        let items = &mut root["season"]["period"]["items"];
        let mut granted = Vec::new();
        for quota in [self.low, self.high] {
            let count = quota.pending.min(quota.room);
            items[quota.id] = json!(quota.used + count);
            if count > 0 {
                granted.push(GrantedItem {
                    id: quota.id.to_owned(),
                    count,
                    ty: "MATERIAL".to_owned(),
                });
            }
        }
        granted
    }
}

fn accumulate_level_drops(
    state: &mut PlayerState,
    root: &Value,
    package: Option<&Package>,
    level_id: &str,
    before: (i64, i64),
) -> RuleResult<(Vec<TallyDrop>, SweepReward)> {
    let detail = detail_const(package);
    let mut tally = PeriodTally::new(detail, root, before)?;
    let out = level_drops(package, level_id)?
        .into_iter()
        .filter_map(|entry| tally.add_drop(entry))
        .collect();
    ext_set(
        state,
        &["tower", CURRENT_REWARD],
        json!({ "low": tally.low.pending, "high": tally.high.pending }),
    )?;
    let after = (tally.low.pending, tally.high.pending);
    Ok((out, SweepReward::between(before, after)))
}

fn settle_tally(
    state: &mut PlayerState,
    package: Option<&Package>,
    root: &mut Value,
    now: i64,
) -> RuleResult<Vec<GrantedItem>> {
    let detail = detail_const(package);
    let (low, high) = current_tally(state, root);
    if low == 0 && high == 0 {
        return Ok(Vec::new());
    }
    let granted = PeriodTally::new(detail, root, (low, high))?.deposit(root);
    rewards::grant_rewards(state, package, now, &granted)?;
    Ok(granted)
}

fn sweep_tally(
    package: Option<&Package>,
    detail: DetailConst<'_>,
    root: &mut Value,
    levels: &[String],
) -> RuleResult<Vec<GrantedItem>> {
    let mut tally = PeriodTally::new(detail, root, (0, 0))?;
    for level_id in levels {
        for entry in level_drops(package, level_id)? {
            let _ = tally.add_drop(entry);
        }
    }
    if tally.low.pending == 0 && tally.high.pending == 0 {
        return Ok(Vec::new());
    }
    Ok(tally.deposit(root))
}

#[derive(Debug, Clone)]
struct MissionDef {
    template: String,
    param: Vec<String>,
    rewards: Result<Vec<GrantedItem>, RewardDecodeError>,
}

fn tower_rewards(package: &Package, row: Record<'_>) -> Result<Vec<GrantedItem>, RewardDecodeError> {
    let rewards = row.list("Rewards").ok_or(RewardDecodeError::InvalidRecord)?;
    Ok(RewardBundle::try_from_list(package, rewards)?
        .into_iter()
        .map(|reward| GrantedItem { id: reward.id, count: reward.count, ty: reward.item_type })
        .collect())
}

fn empty_tactical() -> Value {
    TACTICAL_KEYS.into_iter().map(|key| (key.to_owned(), json!(""))).collect()
}

fn empty_halftime() -> Value {
    json!({ "count": 0, "candidate": [], "canGiveUp": false })
}

fn empty_current() -> Value {
    current_run(STATE_NONE, "", 0, false, &[])
}

fn current_run(state: &str, tower: &str, start: i64, hard: bool, levels: &[String]) -> Value {
    let layer: Vec<_> = levels.iter()
        .map(|level| json!({ "id": level, "try": 0, "pass": false }))
        .collect();
    json!({
        "status": {
            "state": state,
            "tower": tower,
            "coord": 0,
            "tactical": empty_tactical(),
            "strategy": "OPTIMIZE",
            "start": start,
            "isHard": hard,
        },
        "layer": layer,
        "cards": {},
        "godCard": { "id": "", "subGodCardId": "" },
        "halftime": empty_halftime(),
        "trap": [],
    })
}

fn ensure_tower_value(mut root: Value) -> Value {
    if !root.is_object() {
        root = json!({});
    }
    if !root["current"].is_object() {
        root["current"] = empty_current();
    }
    for key in ["outer", "season"] {
        if !root[key].is_object() {
            root[key] = json!({});
        }
    }
    let outer = root["outer"].as_object_mut().expect("outer object");
    outer.entry("training").or_insert_with(|| json!({}));
    outer.entry("towers").or_insert_with(|| json!({}));
    outer.entry("hasTowerPass").or_insert_with(|| json!(0));
    outer.entry("pickedGodCard").or_insert_with(|| json!({}));
    outer.entry("tactical").or_insert_with(empty_tactical);
    outer.entry("strategy").or_insert_with(|| json!("NONE"));
    let season = root["season"].as_object_mut().expect("season object");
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

#[derive(Clone, Copy, Default)]
struct Unlocks {
    hard: bool,
    sweep: bool,
    hard_sweep: bool,
}

pub struct UnlockSnapshot(BTreeMap<Arc<str>, Unlocks>);

impl UnlockSnapshot {
    pub fn capture(state: &mut PlayerState) -> Self {
        let towers = state.object_rows(&["tower", "outer", "towers"]).into_iter().flatten();
        Self(towers.map(|(id, row)| {
            let flags = Unlocks {
                hard: row.get_bool("unlockHard") == Some(true),
                sweep: row.get_bool("canSweep") == Some(true),
                hard_sweep: row.get_bool("canSweepHard") == Some(true),
            };
            (Arc::clone(id), flags)
        }).collect())
    }

    pub fn after(self, state: &mut PlayerState) -> Vec<Value> {
        let mut messages = Vec::new();
        for (id, after) in Self::capture(state).0 {
            let before = self.0.get(&id).copied().unwrap_or_default();
            let id = id.as_ref();
            if after.hard && !before.hard {
                messages.push(json!({"path":"towerHardUnlock","payload":{"towerId":id}}));
            }
            for (gained, hard) in [
                (after.sweep && !before.sweep, false),
                (after.hard_sweep && !before.hard_sweep, true),
            ] {
                if gained {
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

fn store_tower(state: &mut PlayerState, mut root: Value) -> RuleResult<bool> {
    if let Some(reward) = root["current"].as_object_mut().and_then(|run| run.remove("reward")) {
        if !state.contains(&["dnExt", "tower", CURRENT_REWARD]) {
            ext_set(state, &["tower", CURRENT_REWARD], reward)?;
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

fn load_run(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    expected: &str,
) -> RuleResult<(Value, Option<Arc<SeasonInfo>>)> {
    let mut root = read_tower(state);
    let season = ensure_period(state, package, &mut root, now)?;
    let current = current_state(&root);
    if current != expected {
        return Err(RuleError::bad_request(format!(
            "保全派驻状态非法：当前 {current}，期望 {expected}"
        )));
    }
    Ok((root, season))
}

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

fn tower_unlocked(state: &mut PlayerState, package: &Package, detail: DetailConst<'_>) -> RuleResult<bool> {
    let stage = detail.text("UnlockLevelId")?;
    let cleared = stage.is_empty() || stage_cleared(state, stage);
    if !cleared {
        return Ok(false);
    }
    let modules = detail.natural("UnlockModuleNumRequirement")?;
    if modules == 0 {
        return Ok(true);
    }
    let chars = state.object_rows(&["troop", "chars"]).into_iter().flatten();
    let unlocked = chars.filter(|(_, char)| {
        let templates = char.member("tmpl").into_iter().flat_map(|row| row.entries().map(|(_, form)| form));
        std::iter::once(*char).chain(templates).any(|form| {
            form.member("equip").is_some_and(|equipment| equipment.entries().any(|(id, item)| {
                (item.get_i64("locked") == Some(0) || item.get_bool("locked") == Some(false))
                    && package.record(UNIEQUIP_TABLE, EQUIP_DICT, id)
                        .and_then(|record| record.i64("Type"))
                        .is_some_and(|kind| kind > 0)
            }))
        })
    });
    Ok(unlocked.take(modules).count() == modules)
}

fn training_completed(root: &Value, tower: &str) -> bool {
    root["outer"]["training"][tower].i64_or_zero() > 0
        || root["outer"]["training"][tower].as_bool() == Some(true)
}

pub(crate) fn seed_template(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let pkg = Some(package);
    let mut ids = some_or!(package.keys(TOWER_TABLE, TOWERS), return Ok(()));
    if !tower_unlocked(state, package, detail_const(pkg))? {
        return Ok(());
    }
    let mut root = read_tower(state);
    ids.sort_unstable();
    for id in ids {
        if is_training_tower(pkg, &id)
            && !tower_levels(pkg, &id, false).is_empty()
            && !training_completed(&root, &id)
        {
            root["outer"]["training"][&id] = json!(1);
        }
    }
    let seasons = package.cached_projection(|| season_infos(package));
    let mut released: Vec<_> = seasons.0.iter()
        .filter(|season| season.start <= now)
        .flat_map(|season| &season.towers)
        .collect();
    released.sort_unstable();
    released.dedup();
    for id in released {
        if tower_levels(pkg, id, false).is_empty() {
            continue;
        }
        root["outer"]["hasTowerPass"] = json!(1);
        if !tower_levels(pkg, id, true).is_empty() {
            root["outer"]["towers"][id]["unlockHard"] = json!(true);
        }
    }
    if current_state(&root) == STATE_NONE {
        if let Some(season) = current_season(pkg, now) {
            rewards::seed_template_milestones(state, pkg, &mut root, &season, now)?;
        }
    }
    store_tower(state, root)?;
    Ok(())
}

pub fn create_game(
    state: &mut PlayerState,
    package: Option<&Package>,
    tower: &str,
    is_hard: bool,
    now: i64,
) -> RuleResult<bool> {
    let pkg = some_or!(package, return Ok(false));
    let area = some_or!(tower_record(package, tower), return Ok(false));
    let levels = tower_levels(package, tower, is_hard);
    if levels.is_empty() || !tower_unlocked(state, pkg, detail_const(package))? {
        return Ok(false);
    }
    let mut root = read_tower(state);
    let training = is_training_tower(package, tower);
    if training {
        if area.nonempty_str("PreTowerId")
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
    RuleError::reject_if(current_state(&root) != STATE_NONE, "已有进行中的保全派驻对局，请先结算")?;
    let initial = if training { "STANDBY" } else { "INIT_GOD_CARD" };
    root["current"] = current_run(initial, tower, now, is_hard, &levels);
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
) -> RuleResult {
    let (mut root, season) = load_run(state, package, now, "INIT_GOD_CARD")?;
    let tower = at_str(&root["current"]["status"], "tower");
    let area_card = tower_record(package, tower).and_then(|area| area.str("CardId"));
    let in_season = season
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
) -> RuleResult {
    let (mut root, _) = load_run(state, package, now, "INIT_BUFF")?;
    RuleError::reject_if(!matches!(strategy, "NONE" | "OPTIMIZE"), "未知干员调配策略")?;
    let pkg = package.or_internal("缺少保全派驻内容包")?;
    let map = tactical.as_object().or_bad_request("tactical 必须是职业到战术 buff 的对象")?;
    let can_use_b = at_i64(&root["outer"], "hasTowerPass") > 0;
    let mut normalized = empty_tactical();
    for id in pkg.keys(TOWER_TABLE, TACTICAL_BUFFS).into_iter().flatten() {
        if let Some(key) = pkg.record(TOWER_TABLE, TACTICAL_BUFFS, &id)
            .filter(|buff| buff.bool("IsDefaultActive") == Some(true))
            .and_then(|buff| tactical_profession(pkg, buff))
        {
            normalized[key] = json!(id);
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
                tactical_profession(pkg, buff) == Some(key.as_str())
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

fn active_layer<'a>(current: &'a Value, error: &str) -> RuleResult<(usize, &'a [Value], &'a str)> {
    let coord = at_i64(&current["status"], "coord").max(0) as usize;
    let layers = current["layer"].as_array().or_bad_request(error)?;
    let entry = layers.get(coord).filter(|entry| !layer_passed(entry)).or_bad_request(error)?;
    Ok((coord, layers, at_str(entry, "id")))
}

pub fn battle_start(
    state: &mut PlayerState,
    package: Option<&Package>,
    stage_id: &str,
    battle_id: &str,
    now: i64,
) -> RuleResult {
    let (mut root, _) = load_run(state, package, now, "STANDBY")?;
    let current = &mut root["current"];
    let (coord, _, stage) = active_layer(current, "当前没有待作战的保全派驻层")?;
    let stage = stage.to_owned();
    RuleError::reject_if(!same_stage(package, &stage, stage_id), "只能开始当前保全派驻层")?;
    let tries = at_i64(&current["layer"][coord], "try");
    current["layer"][coord]["try"] = json!(tries.saturating_add(1));
    refresh_owned_cards(state, current);
    let login_time = login_time_of(state);
    if state.contains(&["dnExt", "tower", PENDING_BATTLE]) {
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

fn mark_failed_attempt(state: &mut PlayerState) -> RuleResult {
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
) -> RuleResult<BattleFinishOutcome> {
    let pending = ext_get(state, &["tower", PENDING_BATTLE])
        .filter(|pending| !at_str(pending, "battleId").is_empty()).or_bad_request("缺少保全派驻战斗凭证")?;
    let login_time = pending["loginTime"].as_i64().unwrap_or(login_time);
    let Ok(report) = decrypt_battle_data(data, login_time) else {
        return Ok(BattleFinishOutcome {
            decrypt_failed: true,
            ..Default::default()
        });
    };
    let (mut root, season) = load_run(state, package, now, "STANDBY")?;
    let (coord, layer, stage) = active_layer(&root["current"], "当前没有可结算的保全派驻层")?;
    let complete_state = report["completeState"].as_i64().or_bad_request("保全派驻战报缺少作战结果")?;
    if at_str(&pending, "stageId") != stage
        || at_str(&report, "battleId") != at_str(&pending, "battleId")
        || report["stageId"]
            .as_str()
            .is_some_and(|id| !same_stage(package, stage, id))
        || !(0..=3).contains(&complete_state)
    {
        return Err(RuleError::bad_request("保全派驻战报与当前作战不匹配"));
    }
    let passed = complete_state >= 2 && !at_bool(&report, "isCheat");
    let before = current_tally(state, &root);
    let mut outcome = BattleFinishOutcome {
        passed,
        reward: SweepReward::between(before, before),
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
            (outcome.drop, outcome.reward) = accumulate_level_drops(state, &root, package, stage, before)?;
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
            if level_sort(package, next_id)? == detail.positive("SubcardStageSort").or_internal("保全派驻缺少导能配件甄选层数")? {
                current["status"]["state"] = json!("SUB_GOD_CARD_RECRUIT");
                if detail.positive("SweepStartTime").is_some_and(|start| now < start) {
                    outcome.trap = parse_trap(&report);
                    current["trap"] = json!(outcome.trap);
                }
            } else {
                current["status"]["state"] = json!("RECRUIT");
                begin_halftime(state, package, current, seed)?;
            }
        }
        if !training {
            advance_battle_missions(season.as_deref(), &mut root, prev_cleared);
        }
    } else {
        mark_failed_attempt(state)?;
    }
    ext_remove(state, &["tower", PENDING_BATTLE])?;
    store_tower(state, root)?;
    Ok(outcome)
}

fn parse_trap(value: &Value) -> Vec<TrapInfo> {
    value["battleData"]["stats"]["extraBattleInfo"].object_entries()
        .filter(|(key, _)| key.starts_with("DETAILED") && key.ends_with("legion_gain_reward_trap"))
        .filter_map(|(key, _)| {
            let mut parts = key.split(',').skip(1);
            Some(TrapInfo { id: parts.next()?.into(), alias: parts.next()?.into() })
        })
        .collect()
}

pub fn choose_sub_god_card(
    state: &mut PlayerState,
    package: Option<&Package>,
    sub_god_card_id: &str,
    now: i64,
) -> RuleResult {
    let (mut root, _) = load_run(state, package, now, "SUB_GOD_CARD_RECRUIT")?;
    let god_card = at_str(&root["current"]["godCard"], "id").to_string();
    let sub_card = package.and_then(|pkg| pkg.record(TOWER_TABLE, SUB_CARDS, sub_god_card_id));
    let main_card = package.and_then(|pkg| pkg.record(TOWER_TABLE, MAIN_CARDS, &god_card));
    if sub_card.and_then(|card| card.str("MainCardId")) != Some(god_card.as_str())
        || !main_card.is_some_and(|card| {
            str_list(&card, "SubCardIds")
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
    rewards::push_unique(&mut root["outer"]["pickedGodCard"][&god_card], sub_god_card_id);
    store_tower(state, root)?;
    Ok(())
}
