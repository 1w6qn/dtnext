//! 泰拉饭的活动进度、涂写本与市场代币。

use std::collections::BTreeSet;

use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;
use serde::Serialize;
use serde_json::{Value, json};

use crate::RuleError;
use crate::battle::{self, COMPLETE_STATE, StandardBattleStage};
use crate::grant::{RewardBundle, grant_rewards_with_chars};

pub(crate) const ID: &str = "act36side";
pub(crate) const SHOP: &str = "shop_act36side";
pub(crate) const COIN: &str = "act36side_token_recipe";
const TYPE: &str = "TYPE_ACT36SIDE";
pub(crate) const MAIN_ENTRY: &str = "main_01-10";
const FAVOR: [&str; 4] = [
    "char_4141_marcil",
    "char_4142_laios",
    "char_4144_chilc",
    "char_4143_sensi",
];
const UNFINISHED: i64 = 0;
const FINISHED: i64 = 1;
const CLAIMED: i64 = 2;

fn activity(package: &Package) -> Option<Record<'_>> {
    package.record("activity_table", "BasicInfo", ID)
}

fn in_window(package: &Package, now: i64, end: &str) -> bool {
    activity(package).is_some_and(|row| {
        row.i64("StartTime")
            .zip(row.i64(end))
            .is_some_and(|(start, end)| (start..=end).contains(&now))
    })
}

pub(crate) fn playing(package: &Package, now: i64) -> bool {
    in_window(package, now, "EndTime")
}

pub(crate) fn rewarding(package: &Package, now: i64) -> bool {
    in_window(package, now, "RewardEndTime")
}

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "stages", MAIN_ENTRY, "state"])
        .unwrap_or(0)
        >= 2
}

pub fn is_stage(stage: &str) -> bool {
    stage.starts_with("act36side_")
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> bool {
    playing(package, now)
        && package
            .record(
                battle::STAGE_TABLE,
                battle::STAGE_VALID_INFO_CONTAINER,
                stage,
            )
            .and_then(|row| row.i64("StartTs").zip(row.i64("EndTs")))
            .is_some_and(|(start, end)| (start..=end).contains(&now))
}

pub(crate) fn favor_bonus(package: &Package, stage: &str, started_at: i64, char_id: &str) -> bool {
    FAVOR.contains(&char_id) && is_stage(stage) && stage_open(package, stage, started_at)
}

fn write_coin(state: &mut PlayerState, amount: i64) -> Result<(), RuleError> {
    if !state.contains(&["tshop", SHOP]) {
        state.set_value(&["tshop", SHOP], json!({"info": [], "progressInfo": {}}))?;
    }
    state.set_i64(&["tshop", SHOP, "coin"], amount)?;
    state.set_i64(&["activity", TYPE, ID, "coin"], amount)?;
    Ok(())
}

fn coin(state: &mut PlayerState) -> i64 {
    state
        .get_i64(&["tshop", SHOP, "coin"])
        .or_else(|| state.get_i64(&["activity", TYPE, ID, "coin"]))
        .unwrap_or_default()
}

pub(crate) fn sync_coin(state: &mut PlayerState) -> Result<(), RuleError> {
    let amount = coin(state);
    write_coin(state, amount)
}

pub(crate) fn grant_recipe(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    if reward.id != COIN {
        return Ok(false);
    }
    let amount = coin(state).saturating_add(reward.count);
    write_coin(state, amount)?;
    Ok(true)
}

fn initialize(state: &mut PlayerState) -> Result<(), RuleError> {
    sync_coin(state)?;
    state.set_value(&["activity", TYPE, ID, "favorList"], json!(FAVOR))?;
    for field in ["enemySlot", "food"] {
        let path = ["activity", TYPE, ID, "dexNav", field];
        if state.get(&path).is_none_or(|value| value.is_null()) {
            state.set_value(&path, json!({}))?;
        }
    }
    let path = ["activity", TYPE, ID, "dexNav", "rewardState"];
    if state.get(&path).is_none_or(|value| value.is_null()) {
        state.set_i64(&path, UNFINISHED)?;
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if !rewarding(package, now) || !entered(state) {
        return Ok(());
    }
    initialize(state)?;
    Handbook::load(package)?.update_reward_state(state)?;
    if playing(package, now) {
        for stage in ["act36side_01", "act36side_ex01"] {
            let path = ["dungeon", "stages", stage];
            if !state.contains(&path) && stage_open(package, stage, now) {
                if let Some(config) = battle::resolve_stage(package, stage) {
                    if battle::stage_conditions_satisfied(state, &config.unlock_conditions) {
                        state.set_value(&path, battle::default_stage_state(stage))?;
                    }
                }
            }
        }
    }
    crate::mission::refresh_act36side_missions(state, package, now)
}

struct Handbook<'a> {
    enemies: BTreeSet<&'a str>,
    foods: BTreeSet<&'a str>,
    needed: usize,
}

impl<'a> Handbook<'a> {
    fn load(package: &'a Package) -> Result<Self, RuleError> {
        let missing = || RuleError::internal("小刻的吃吃涂写本配置缺失");
        let details = package
            .root_record("activity_table", "clz_Torappu_ActivityTable")
            .and_then(|root| root.table("Activity"))
            .and_then(|root| root.list("TypeAct36SideData"))
            .ok_or_else(missing)?;
        let row = (0..details.len())
            .filter_map(|index| details.table(index))
            .find(|entry| entry.str("Key") == Some(ID))
            .and_then(|entry| entry.table("Value"))
            .ok_or_else(missing)?;
        let enemies = keys(row.list("EnemyHandbookData").ok_or_else(missing)?);
        let foods = keys(row.list("TokenHandbookData").ok_or_else(missing)?);
        let needed = row
            .table("ConstData")
            .and_then(|row| row.i64("RewardReceiveNumber"))
            .and_then(|count| usize::try_from(count).ok())
            .filter(|count| (1..=enemies.len() + foods.len()).contains(count))
            .ok_or_else(missing)?;
        Ok(Self {
            enemies,
            foods,
            needed,
        })
    }

    fn complete(&self, state: &mut PlayerState) -> bool {
        [("enemySlot", &self.enemies), ("food", &self.foods)]
            .into_iter()
            .flat_map(|(field, ids)| ids.iter().map(move |id| (field, *id)))
            .filter(|(field, id)| discovered(state, field, id))
            .count()
            >= self.needed
    }

    fn update_reward_state(&self, state: &mut PlayerState) -> Result<(), RuleError> {
        if state.get_i64(REWARD_STATE) == Some(UNFINISHED) && self.complete(state) {
            state.set_i64(REWARD_STATE, FINISHED)?;
        }
        Ok(())
    }
}

fn keys(list: List<'_>) -> BTreeSet<&str> {
    (0..list.len())
        .filter_map(|index| list.table(index))
        .filter_map(|row| row.str("Key"))
        .collect()
}

fn discovered(state: &mut PlayerState, field: &str, id: &str) -> bool {
    state
        .get(&["activity", TYPE, ID, "dexNav", field, id])
        .is_some_and(|value| value.as_i64() == Some(1) || value.as_bool() == Some(true))
}

const REWARD_STATE: &[&str] = &["activity", TYPE, ID, "dexNav", "rewardState"];

pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> Result<Vec<Value>, RuleError> {
    if activity_id != ID || !rewarding(package, now) || !entered(state) {
        return Err(RuleError::bad_request("泰拉饭领奖未开放"));
    }
    if state.get_i64(REWARD_STATE) == Some(CLAIMED) {
        return Ok(Vec::new());
    }
    let handbook = Handbook::load(package)?;
    if state.get_i64(REWARD_STATE) != Some(FINISHED) && !handbook.complete(state) {
        return Err(RuleError::bad_request("涂写本的记录数量不足"));
    }
    let reward = grant_rewards_with_chars(
        state,
        package,
        now,
        &[RewardBundle::new("4002", 1, "DIAMOND")],
    )?;
    state.set_i64(REWARD_STATE, CLAIMED)?;
    Ok(reward.reward_items)
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct HandbookUnlock {
    pub enemy: Vec<String>,
    pub food: Vec<String>,
}

impl HandbookUnlock {
    pub fn is_empty(&self) -> bool {
        self.enemy.is_empty() && self.food.is_empty()
    }
}

pub(crate) fn record_discoveries(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    started_at: i64,
    stats: &Value,
) -> Result<HandbookUnlock, RuleError> {
    if !stage_open(package, stage, started_at) {
        return Ok(HandbookUnlock::default());
    }
    initialize(state)?;
    let handbook = Handbook::load(package)?;
    let enemy_list = stats["enemyList"]
        .as_object()
        .into_iter()
        .flat_map(|list| list.keys().map(String::as_str));
    let encounters = stats["enemyStats"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            (row["Key"]["counterType"].as_str() == Some("ENCOUNTER")
                && row["Value"].as_i64().unwrap_or(0) > 0)
                .then(|| row["Key"]["enemyId"].as_str())
                .flatten()
        });
    let enemies = enemy_list
        .chain(encounters)
        .filter_map(|id| enemy_slot(&handbook.enemies, id))
        .collect();
    let foods = stats["extraBattleInfo"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, count)| count.as_i64().unwrap_or(0) > 0)
        .filter_map(|(key, _)| food_slot(&handbook.foods, key))
        .collect();
    let unlock = HandbookUnlock {
        enemy: unlock_entries(state, "enemySlot", enemies)?,
        food: unlock_entries(state, "food", foods)?,
    };
    handbook.update_reward_state(state)?;
    Ok(unlock)
}

fn enemy_slot<'a>(slots: &BTreeSet<&'a str>, unit: &str) -> Option<&'a str> {
    let (number, name) = unit.strip_prefix("enemy_")?.split_once('_')?;
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let name = if unit == "enemy_10003_trwlpl_2_b" {
        "trwlpl"
    } else {
        name
    };
    slots
        .get(format!("handbook_enemy_{name}").as_str())
        .copied()
        .or_else(|| {
            let (base, variant) = name.rsplit_once('_')?;
            if variant.is_empty() || !variant.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            slots
                .get(format!("handbook_enemy_{base}").as_str())
                .copied()
        })
}

fn food_slot<'a>(slots: &BTreeSet<&'a str>, key: &str) -> Option<&'a str> {
    let unit = key
        .strip_prefix("SIMPLE,")?
        .strip_suffix(",act36side_gain")?;
    let id = match unit {
        "trap_173_slfrut" => "handbook_token_slfrut",
        "trap_174_smfrut" => "handbook_token_smfrut",
        "trap_175_frfrut" => "handbook_token_frfrut",
        "trap_176_frutwn" => "handbook_token_frutwn",
        "trap_177_tentcl" => "handbook_token_tentcl",
        _ => return None,
    };
    slots.get(id).copied()
}

fn unlock_entries(
    state: &mut PlayerState,
    field: &str,
    ids: BTreeSet<&str>,
) -> Result<Vec<String>, RuleError> {
    let mut unlocked = Vec::new();
    for id in ids {
        if !discovered(state, field, id) {
            state.set_i64(&["activity", TYPE, ID, "dexNav", field, id], 1)?;
            unlocked.push(id.to_owned());
        }
    }
    Ok(unlocked)
}

pub(crate) fn adjust_drops(
    stage: &StandardBattleStage,
    rank: i64,
    battle_id: &str,
    first: &mut [RewardBundle],
    normal: &mut Vec<RewardBundle>,
) {
    let suffix = stage
        .stage_id
        .strip_prefix("act36side_")
        .unwrap_or_default();
    let count = match suffix {
        "01" | "02" | "ex01" | "ex02" => 50,
        "03" | "04" | "05" => 60,
        "06" | "07" | "08" | "ex03" | "ex04" | "ex05" | "ex06" => 70,
        "ex07" => 80,
        "ex08" => 100,
        _ => 0,
    };
    for reward in first.iter_mut().filter(|reward| reward.id == COIN) {
        reward.count = count;
    }
    normal.retain(|reward| reward.id != COIN);
    if rank != COMPLETE_STATE {
        return;
    }
    let rates: &[(&str, u64)] = match suffix {
        "01" => &[
            ("30011", 6219),
            ("30021", 4109),
            ("30031", 4137),
            ("30041", 3314),
            ("30051", 3309),
            ("30061", 2482),
        ],
        "02" => &[
            ("30011", 6245),
            ("30021", 4183),
            ("30031", 4137),
            ("30041", 3345),
            ("30051", 3310),
            ("30061", 2477),
        ],
        "03" => &[("30012", 8331), ("30032", 11109)],
        "04" => &[("30022", 5567), ("30042", 8898)],
        "05" => &[("30052", 8911), ("30062", 3308)],
        "06" => &[("30033", 9718)],
        "07" => &[("31023", 8333)],
        "08" => &[("31073", 6479)],
        _ => return,
    };
    for (index, (id, rate)) in rates.iter().enumerate() {
        normal.retain(|reward| reward.id != *id);
        if let Some(entry) = stage.drop_entries.iter().find(|entry| entry.item_id == *id) {
            let roll = battle::seeded_stage_drop(battle_id, &stage.stage_id, 100 + index) % 10_000;
            let count = rate / 10_000 + u64::from(roll < rate % 10_000);
            if count > 0 {
                normal.push(RewardBundle::new(*id, count as i64, &entry.item_type));
            }
        }
    }
    normal.push(RewardBundle::new(COIN, stage.ap_cost, "ACTIVITY_ITEM"));
}
