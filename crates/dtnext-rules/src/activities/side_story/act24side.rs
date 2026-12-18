//! 怪物猎人联动的作战准备、炼金与狩猎图鉴。

mod battle;
mod content;
mod drops;
mod hunt;

use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Package;
use dtnext_rules_core::item::{current_ap, grant_ap};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::rewards::RewardGrants;
use crate::reset::game_day_key;
use crate::RuleError;

use content::{Activity, IDS, RERUN, TYPE};

pub use battle::{check_battle_start, prepare_battle, BattleRewards};
pub(crate) use battle::{
    finish_battle, record_replay, stage_available, stage_item_unlocked, stage_open,
    Battle as MissionBattle,
};
pub(crate) use hunt::record_encounters;

const EXT: &str = "act24side";
pub const MAIN_ENTRY: &str = "main_01-10";
pub const COLLAB_SEQUEL: &str = "act50side";

pub fn is_stage(stage_id: &str) -> bool {
    stage_id.starts_with("act24side_") || stage_id.starts_with("act50side_")
}

pub(crate) fn favor(id: &str) -> &'static [&'static str] {
    if id == COLLAB_SEQUEL {
        &["char_1048_orchd2", "char_1049_catap2", "char_4215_buddy"]
    } else {
        &["char_1029_yato2", "char_1030_noirc2", "char_4077_palico"]
    }
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    for id in IDS {
        if content::window(package, id)
            .is_some_and(|window| (window.start..=window.reward_end).contains(&now))
            && entered(state)
        {
            let activity = content::load(package, id)?;
            initialize(state, id, &activity, now)?;
            battle::refresh_replays(state, id)?;
            if id == COLLAB_SEQUEL {
                for (anchor, stage) in [
                    (MAIN_ENTRY, "act50side_st01"),
                    ("act50side_st02", "act50side_ex01"),
                ] {
                    let rank = stage_rank(state, anchor);
                    if rank >= 2
                        && !state.contains(&["dungeon", "stages", stage])
                        && stage_open(package, stage, now) == Some(true)
                    {
                        crate::activities::shared::stages::scan_unlock_chain(state, package, anchor, rank, now)?;
                    }
                }
            }
            crate::activities::missions::refresh_act24side_missions(state, package, id, now)?;
        }
    }
    Ok(())
}

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    stage_rank(state, MAIN_ENTRY) >= 2
}

fn stage_rank(state: &mut PlayerState, stage: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or_default()
}

fn initialize(
    state: &mut PlayerState,
    id: &str,
    activity: &Activity<'_>,
    now: i64,
) -> Result<(), RuleError> {
    for (field, value) in [
        (
            "meal",
            json!({"chance": activity.meal_day_limit, "id": "", "digested": true}),
        ),
        ("alchemy", json!({"price": 0, "item": {}, "gacha": {}})),
        ("tool", json!({})),
        ("favorList", json!(favor(id))),
        (
            "hunt",
            json!({"infoBook": {}, "enemyKillCntStats": {}, "collectRewards": 0}),
        ),
        ("unlockItemMap", json!({})),
        ("globalBan", json!(false)),
    ] {
        let path = ["activity", TYPE, id, field];
        state.set_if_missing_or_null(&path, || value)?;
    }
    for (&tool, data) in &activity.tools {
        let path = ["activity", TYPE, id, "tool", tool];
        let status = state.get_i64(&path);
        if status.unwrap_or_default() == 0 {
            let unlocked = data
                .stage_id
                .is_some_and(|stage| stage_rank(state, stage) >= 2);
            if unlocked || status.is_none() {
                state.set_i64(&path, i64::from(unlocked))?;
            }
        }
    }
    if activity.meal_day_limit == 0 {
        return Ok(());
    }
    let day = game_day_key(now);
    let day_path = ["dnExt", EXT, id, "mealDay"];
    match state.get_i64(&day_path) {
        Some(previous) if day > previous => {
            state.set_i64(
                &["activity", TYPE, id, "meal", "chance"],
                activity.meal_day_limit,
            )?;
            state.set_i64(&day_path, day)?;
        }
        None => {
            state.set_i64(&day_path, day)?;
        }
        _ => {}
    }
    Ok(())
}

fn unlocked_activity<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    id: &str,
    now: i64,
    rewards_only: bool,
) -> Result<Activity<'a>, RuleError> {
    let activity = content::load(package, id)?;
    let end = if rewards_only {
        activity.window.reward_end
    } else {
        activity.window.end
    };
    if !(activity.window.start..=end).contains(&now)
        || !entered(state)
        || state
            .get(&["activity", TYPE, id, "globalBan"])
            .is_some_and(|value| value.as_bool() == Some(true))
    {
        return Err(RuleError::bad_request("狩猎活动当前不可用"));
    }
    initialize(state, id, &activity, now)?;
    if id == RERUN {
        battle::refresh_replays(state, id)?;
    }
    Ok(activity)
}

pub fn eat(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    now: i64,
    meal_id: &str,
) -> Result<i64, RuleError> {
    let activity = unlocked_activity(state, package, id, now, false)?;
    let meal = activity
        .meals
        .get(meal_id)
        .ok_or_else(|| RuleError::bad_request("未知的套餐"))?;
    let chance = state
        .get_i64(&["activity", TYPE, id, "meal", "chance"])
        .unwrap_or_default();
    let digested = meal_digested(state, id);
    if chance <= 0 || !digested {
        return Err(RuleError::bad_request("当前无法再次用餐"));
    }
    let gold = state.get_i64(&["status", "gold"]).unwrap_or_default();
    if gold < meal.cost {
        return Ok(1);
    }
    if current_ap(state, Some(package), now).saturating_add(meal.ap) > 999 {
        return Ok(2);
    }
    dtnext_rules_core::item::debit_gold(state, package, now, meal.cost)?;
    grant_ap(state, Some(package), now, meal.ap)?;
    state.set_value(
        &["activity", TYPE, id, "meal"],
        json!({
            "chance": chance - 1, "id": meal_id, "digested": false,
        }),
    )?;
    Ok(0)
}

fn meal_digested(state: &mut PlayerState, id: &str) -> bool {
    state
        .get(&["activity", TYPE, id, "meal", "digested"])
        .is_none_or(|value| value.as_bool().unwrap_or(value.as_i64() != Some(0)))
}

pub fn set_tools(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    now: i64,
    tools: &[String],
) -> Result<(), RuleError> {
    let activity = unlocked_activity(state, package, id, now, false)?;
    let selected: BTreeSet<_> = tools.iter().map(String::as_str).collect();
    if selected.len() != tools.len()
        || selected.len() > activity.tool_limit
        || selected.iter().any(|&tool| {
            !activity.tools.contains_key(tool)
                || state
                    .get_i64(&["activity", TYPE, id, "tool", tool])
                    .unwrap_or_default()
                    == 0
        })
    {
        return Err(RuleError::bad_request("作战道具未解锁或超出携带上限"));
    }
    for tool in activity.tools.keys() {
        let path = ["activity", TYPE, id, "tool", tool];
        if state.get_i64(&path).unwrap_or_default() != 0 {
            state.set_i64(&path, if selected.contains(tool) { 2 } else { 1 })?;
        }
    }
    Ok(())
}

pub fn alchemy(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    now: i64,
    gacha_box: &str,
    items: &BTreeMap<String, i32>,
    seed: &str,
) -> Result<Vec<Value>, RuleError> {
    let activity = unlocked_activity(state, package, id, now, true)?;
    let pool = activity
        .boxes
        .get(gacha_box)
        .ok_or_else(|| RuleError::bad_request("未知的炼金术"))?;
    let price_path = ["activity", TYPE, id, "alchemy", "price"];
    let carried = state.get_i64(&price_path).unwrap_or_default().max(0);
    let mut total = carried;
    let mut costs = Vec::with_capacity(items.len());
    for (item, &count) in items {
        let count = i64::from(count);
        let price = activity
            .melding_prices
            .get(item.as_str())
            .filter(|_| count > 0)
            .ok_or_else(|| RuleError::bad_request("无效的炼金素材或数量"))?;
        let held = state
            .get_i64(&["activity", TYPE, id, "alchemy", "item", item])
            .unwrap_or_default();
        if held < count {
            return Err(RuleError::bad_request("炼金素材不足"));
        }
        total = total.saturating_add(count.saturating_mul(*price));
        costs.push((item, held - count));
    }
    let cap = pool.cost.saturating_mul(pool.limit.saturating_add(1)) - 1;
    let draws = (total / pool.cost).min(pool.limit);
    if draws == 0 || total > cap.max(carried) {
        return Err(RuleError::bad_request("炼金值低于门槛或超过单次上限"));
    }

    let mut stock: Vec<_> = pool
        .goods
        .iter()
        .map(|good| {
            let count = state
                .get_i64(&["activity", TYPE, id, "alchemy", "gacha", gacha_box, good.id])
                .unwrap_or_default()
                .max(0);
            (good, count)
        })
        .collect();
    let mut rewards = Vec::new();
    let mut drawn = BTreeSet::new();
    for index in 0..draws as usize {
        let finite = stock
            .iter()
            .any(|(good, count)| good.limited && *count < good.total_count);
        let weights = stock.iter().map(|(good, count)| {
            if good.limited && finite {
                good.total_count
                    .saturating_sub(*count)
                    .max(0)
                    .saturating_mul(good.weight.max(1)) as u64
            } else if !good.limited && !finite {
                if id == COLLAB_SEQUEL && good.weight <= 0 {
                    // 国服无限炼金记录的各奖品次数。内容包该池权重均为零。
                    match good.reward.id.as_str() {
                        "4001" => 18,
                        "31043" => 28,
                        "31083" => 27,
                        "31093" => 39,
                        _ => 1,
                    }
                } else {
                    good.weight.max(1) as u64
                }
            } else {
                0
            }
        });
        let weight = weights.clone().fold(0u64, u64::saturating_add);
        if weight == 0 {
            break;
        }
        let roll = dtnext_rules_core::random::seeded_stage_drop(seed, gacha_box, index) % weight;
        let selected = weights
            .scan(0u64, |sum, weight| {
                *sum = sum.saturating_add(weight);
                Some(*sum)
            })
            .position(|upper| roll < upper)
            .ok_or_else(|| RuleError::internal("炼金奖池权重无效"))?;
        let (good, count) = &mut stock[selected];
        *count = count.saturating_add(1);
        drawn.insert(selected);
        rewards.push(convert_repeat(state, package, id, &good.reward)?);
    }
    if rewards.is_empty() {
        return Err(RuleError::bad_request("此炼金术的报酬已经领完"));
    }
    for (item, balance) in costs {
        state.set_i64(&["activity", TYPE, id, "alchemy", "item", item], balance)?;
    }
    state.set_i64(&price_path, total - pool.cost * rewards.len() as i64)?;
    for index in drawn {
        let (good, count) = stock[index];
        state.set_i64(
            &["activity", TYPE, id, "alchemy", "gacha", gacha_box, good.id],
            count,
        )?;
    }
    Ok(state.grant_rewards_with_chars(package, now, &rewards)?.reward_items)
}

pub fn collect_hunt_rewards(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let activity = unlocked_activity(state, package, id, now, true)?;
    let (Some(reward), false) = (activity.hunt_reward, activity.hunt_entries.is_empty()) else {
        return Ok(Vec::new());
    };
    let claimed = ["activity", TYPE, id, "hunt", "collectRewards"];
    if state.get_i64(&claimed).unwrap_or_default() != 0 {
        return Ok(Vec::new());
    }
    if !activity.hunt_entries.keys().all(|key| {
        state.contains(&["activity", TYPE, id, "hunt", "infoBook", key])
    }) {
        return Err(RuleError::bad_request("狩猎图鉴尚未收集完成"));
    }
    let rewards = state.grant_rewards_with_chars(package, now, &[reward])?.reward_items;
    state.set_i64(&claimed, 1)?;
    Ok(rewards)
}

pub(crate) fn grant_activity_item(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let id = if let Some(index) = reward.id.strip_prefix("act50side_melding_") {
        if !is_melding_index(index) {
            return Ok(false);
        }
        COLLAB_SEQUEL
    } else if let Some(suffix) = reward.id.strip_prefix("act24side_melding_") {
        let (id, index) = suffix
            .strip_suffix("_rep_1")
            .map_or((content::ORIGINAL, suffix), |index| (RERUN, index));
        if !is_melding_index(index) {
            return Ok(false);
        }
        id
    } else if reward.id.starts_with("act50side_monster_clue_")
        || reward.id == "act50side_special_level_unlock"
    {
        let package = package.ok_or_else(|| RuleError::internal("狩猎活动内容包缺失"))?;
        let activity = content::load(package, COLLAB_SEQUEL)?;
        if let Some((&enemy, _)) = activity.hunt_entries.iter().find(|(_, item)| **item == reward.id) {
            let path = ["activity", TYPE, COLLAB_SEQUEL, "hunt", "infoBook", enemy];
            if state.get_i64(&path).unwrap_or(0) == 0 {
                state.set_i64(&path, 1)?;
                crate::system_push::enqueue(state, "act24sideUnlockHuntInfoBook",
                    json!({"activityId":COLLAB_SEQUEL}))?;
            }
            return Ok(true);
        }
        if activity.stage_unlock_items.values().any(|&item| item == reward.id) {
            state.set_i64(&["activity", TYPE, COLLAB_SEQUEL, "unlockItemMap", &reward.id], 1)?;
            let rank = stage_rank(state, "act50side_08");
            if rank >= 2 {
                crate::activities::shared::stages::scan_unlock_chain(state, package, "act50side_08", rank, now)?;
            }
            return Ok(true);
        }
        return Ok(false);
    } else {
        return Ok(false);
    };
    let held = ["activity", TYPE, id, "alchemy", "item", reward.id.as_str()];
    let gained = ["dnExt", EXT, id, "gained", reward.id.as_str()];
    for path in [held.as_slice(), gained.as_slice()] {
        let current = state.get_i64(path).unwrap_or_default();
        state.set_i64(path, current.saturating_add(reward.count))?;
    }
    Ok(true)
}

fn is_melding_index(index: &str) -> bool {
    matches!(index, "1" | "2" | "3" | "4" | "5" | "6")
}

fn convert_repeat(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    reward: &RewardBundle,
) -> Result<RewardBundle, RuleError> {
    if id != RERUN || reward.item_type != "FURN" {
        return Ok(reward.clone());
    }
    let Some(entries) = package
        .record("replicate_table", "Replications", id)
        .and_then(|row| row.list("ReplicateList"))
    else {
        return Ok(reward.clone());
    };
    let Some((cap, mut token)) = (0..entries.len())
        .filter_map(|i| entries.table(i))
        .find_map(|row| {
            let item = row.table("Item")?;
            if item.str("Id") != Some(reward.id.as_str()) {
                return None;
            }
            Some((
                item.i64("Count")?,
                RewardBundle::from_record(package, row.table("ReplicateTokenItem")?),
            ))
        })
    else {
        return Ok(reward.clone());
    };
    let path = ["dnExt", EXT, id, "replicateOwned", reward.id.as_str()];
    let owned = match state.get_i64(&path) {
        Some(owned) => owned,
        None => {
            let owned = state
                .get_i64(&["building", "furniture", &reward.id, "count"])
                .unwrap_or_default();
            state.set_i64(&path, owned.min(cap))?;
            owned
        }
    };
    if owned <= 0 || token.count <= 0 || token.item_type != "REP_COIN" {
        return Ok(reward.clone());
    }
    state.set_i64(&path, owned.saturating_sub(reward.count))?;
    token.count = token.count.saturating_mul(reward.count);
    Ok(token)
}
