mod battle;
mod rewards;
mod roster;
mod season;
mod tally;

use battle::layer_passed;
pub use battle::{battle_finish, battle_start};
use season::{
    current_season, cycles_since, PERIOD_CYCLE_LEN, period_end, period_start, season_infos,
    SeasonInfo,
};
pub(crate) use season::next_idle_check;
use tally::{settle_tally, sweep_tally};

use dtnext_rules_core::{character::OperatorProfession, str_list};
use rewards::{advance_battle_missions, advance_recruit_mission, ensure_period};
pub use rewards::{layer_reward, refresh_period, season_mission_award, settle_game, sweep_game};
use roster::{begin_halftime, refresh_owned_cards};
pub use roster::{init_card, recruit};

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::calendar::{civil_from_days, days_from_civil};
use dtnext_rules_core::reward::{merge_item, RewardDecodeError};
use dtnext_rules_core::tables::{TOWER_TABLE, UNIEQUIP_TABLE};
use dtnext_rules_core::item::grant;
use std::collections::BTreeMap;
use std::sync::Arc;
use dtnext_rules_core::report::{decrypt_battle_data, login_time_of};
use crate::ext::{ext_get, ext_remove, ext_set};
use super::progress::append_once;
use super::{json_i64 as at_i64, json_str as at_str};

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
    pub granted: Vec<RewardBundle>,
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
        .filter(|key| OperatorProfession::by_code(key).is_some())
}

fn char_power_ids(package: Option<&Package>, char_id: &str) -> Vec<String> {
    let power = package
        .and_then(|pkg| pkg.character(char_id))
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

// PRTS「保全派驻」每月 16 日 04:00 刷新额度，四期重置清理记录。layerReward 不占额度，cur 从 0 起算。

#[derive(Debug, Clone)]
struct MissionDef {
    template: String,
    param: Vec<String>,
    rewards: Result<Vec<RewardBundle>, RewardDecodeError>,
}

fn tower_rewards(package: &Package, row: Record<'_>) -> Result<Vec<RewardBundle>, RewardDecodeError> {
    let rewards = row.list("Rewards").ok_or(RewardDecodeError::InvalidRecord)?;
    RewardBundle::try_from_list(package, rewards)
}

fn empty_tactical() -> Value {
    OperatorProfession::ALL.into_iter().map(|role| (role.code.to_owned(), json!(""))).collect()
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

fn at_bool(value: &Value, key: &str) -> bool {
    value.field_bool(key).unwrap_or(false)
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
    crate::random::fnv1a(&[uid.as_bytes(), &seq.to_le_bytes(), &now.to_le_bytes(), tag.as_bytes()])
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
        let known = OperatorProfession::by_code(key).is_some();
        if known && (value.is_null() || value.as_str() == Some(""))
        {
            continue;
        }
        let buff = value
            .as_str()
            .and_then(|id| pkg.record(TOWER_TABLE, TACTICAL_BUFFS, id));
        if !known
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
    append_once(&mut root["outer"]["pickedGodCard"][&god_card], sub_god_card_id);
    store_tower(state, root)?;
    Ok(())
}
